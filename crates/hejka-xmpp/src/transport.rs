//! Warstwa transportu połączenia: serwer pośredniczący (HTTP CONNECT, SOCKS5, SOCKS4a)
//! i TLS z własną weryfikacją certyfikatu. Gdy certyfikat nie przechodzi weryfikacji
//! systemowej, a jego odcisk SHA-256 nie jest na liście zaufanych, dane certyfikatu trafiają
//! do sesji – użytkownik decyduje w oknie certyfikatu (wzór `frmSSLCert`).
//!
//! Na podstawie AQQ-RS (`crates/aqq-xmpp/src/tls_proxy.rs`), MIT.

use std::borrow::Cow;
use std::collections::HashSet;
use std::io;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use base64::Engine;
use futures::{SinkExt, StreamExt};
use hejka_core::account::Secret;
use sasl::common::ChannelBinding;
use tokio::io::{AsyncReadExt, AsyncWriteExt, BufStream};
use tokio::net::TcpStream;
use tokio_rustls::TlsConnector;
use tokio_rustls::client::TlsStream;
use tokio_xmpp::connect::{DnsConfig, ServerConnector};

use crate::tap::{Tap, TapShared};
use tokio_xmpp::error::{Error, ProtocolError};
use tokio_xmpp::jid::Jid;
use tokio_xmpp::parsers::starttls::{self, Request};
use tokio_xmpp::rustls::client::WebPkiServerVerifier;
use tokio_xmpp::rustls::client::danger::{
    HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier,
};
use tokio_xmpp::rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use tokio_xmpp::rustls::{
    ClientConfig, DigitallySignedStruct, Error as RustlsError, RootCertStore, SignatureScheme,
};
use tokio_xmpp::xmlstream::{
    PendingFeaturesRecv, ReadError, StreamHeader, Timeouts, XmppStreamElement, initiate_stream,
};

/// Najdłuższe nawiązanie tunelu przez serwer pośredniczący.
const PROXY_TIMEOUT: Duration = Duration::from_secs(20);

/// Rodzaj serwera pośredniczącego.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProxyKind {
    Http,
    Socks5,
    Socks4,
}

/// Serwer pośredniczący (ustawienia „Proxy”).
#[derive(Debug, Clone)]
pub struct Proxy {
    pub kind: ProxyKind,
    pub host: String,
    pub port: u16,
    /// Login (pusty – bez uwierzytelniania; SOCKS4 – identyfikator użytkownika).
    pub login: String,
    pub password: Secret,
}

/// Dane certyfikatu, który nie przeszedł weryfikacji – dla okna certyfikatu.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CertInfo {
    pub host: String,
    pub subject: String,
    pub issuer: String,
    pub serial: String,
    pub valid_from: String,
    pub valid_to: String,
    /// Odcisk SHA-256 (`AA:BB:…`) – klucz listy zaufanych.
    pub sha256: String,
    pub reason: String,
}

/// Łącznik TLS (STARTTLS albo TLS bezpośrednio), opcjonalnie przez serwer pośredniczący.
#[derive(Clone)]
pub(crate) struct TlsServerConnector {
    pub dns: DnsConfig,
    /// Cel bez DNS SRV: dla serwera pośredniczącego (nazwę rozwiązuje pośrednik) i dla drogi
    /// zapasowej, gdy DNS systemu jest niedostępny (`dns.rs`).
    pub target: (String, u16),
    pub direct: bool,
    pub proxy: Option<Proxy>,
    pub trusted: Arc<HashSet<String>>,
    /// Ostatni odrzucony certyfikat (ustawia weryfikator, odbiera łącznik ponawiający).
    pub untrusted: Arc<Mutex<Option<CertInfo>>>,
    /// Podsłuch strumienia (CSI, konflikt zasobów).
    pub tap: Arc<TapShared>,
}

impl std::fmt::Debug for TlsServerConnector {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TlsServerConnector")
            .field("target", &self.target)
            .field("direct", &self.direct)
            .finish_non_exhaustive()
    }
}

impl TlsServerConnector {
    async fn tcp(&self) -> Result<TcpStream, Error> {
        match &self.proxy {
            Some(p) => tokio::time::timeout(
                PROXY_TIMEOUT,
                connect_via_proxy(p, &self.target.0, self.target.1),
            )
            .await
            .map_err(|_| {
                Error::Io(io::Error::new(
                    io::ErrorKind::TimedOut,
                    "serwer pośredniczący nie odpowiada",
                ))
            })?
            .map_err(Error::Io),
            None => match crate::dns::settled(crate::dns::PENDING_WAIT).await {
                crate::dns::Mode::System => self.dns.resolve().await,
                _ => crate::dns::connect_without_srv(&self.target.0, self.target.1)
                    .await
                    .map_err(Error::Io),
            },
        }
    }

    async fn tls(
        &self,
        domain: &str,
        tcp: TcpStream,
    ) -> Result<(TlsStream<TcpStream>, ChannelBinding), Error> {
        let server_name = ServerName::try_from(domain.to_owned())
            .map_err(|e| Error::Io(io::Error::new(io::ErrorKind::InvalidInput, e)))?;
        let verifier = Arc::new(CertVerifier::new(
            domain.to_owned(),
            self.trusted.clone(),
            self.untrusted.clone(),
        )?);
        let mut config = ClientConfig::builder()
            .dangerous()
            .with_custom_certificate_verifier(verifier)
            .with_no_client_auth();
        if self.direct {
            config.alpn_protocols = vec![b"xmpp-client".to_vec()];
        }
        let tls = TlsConnector::from(Arc::new(config))
            .connect(server_name, tcp)
            .await
            .map_err(Error::Io)?;
        let (_, conn) = tls.get_ref();
        let binding = match conn.protocol_version() {
            Some(tokio_xmpp::rustls::ProtocolVersion::TLSv1_3) => {
                let data = conn
                    .export_keying_material(vec![0u8; 32], b"EXPORTER-Channel-Binding", None)
                    .map_err(|e| Error::Io(io::Error::other(e)))?;
                ChannelBinding::TlsExporter(data)
            }
            _ => ChannelBinding::None,
        };
        Ok((tls, binding))
    }
}

impl ServerConnector for TlsServerConnector {
    type Stream = BufStream<Tap<TlsStream<TcpStream>>>;

    async fn connect(
        &self,
        jid: &Jid,
        ns: &'static str,
        timeouts: Timeouts,
    ) -> Result<(PendingFeaturesRecv<Self::Stream>, ChannelBinding), Error> {
        let domain = jid.domain().as_str();
        let header = || StreamHeader {
            to: Some(Cow::Owned(domain.to_owned())),
            from: None,
            id: None,
        };
        let mut tcp = self.tcp().await?;
        if !self.direct {
            // STARTTLS: strumień otwarty jawnie, przejście na TLS po <proceed/>.
            let stream = initiate_stream(BufStream::new(tcp), ns, header(), timeouts).await?;
            let (features, mut stream) = stream.recv_features().await?;
            if !features.can_starttls() {
                return Err(Error::Protocol(ProtocolError::NoTls));
            }
            stream
                .send(&XmppStreamElement::Starttls(starttls::Nonza::Request(
                    Request,
                )))
                .await?;
            loop {
                let next: Option<Result<tokio_xmpp::xmlstream::FallibleStreamElement, ReadError>> =
                    stream.next().await;
                match next.map(|v| v.and_then(|el| el.into_read_error())) {
                    Some(Ok(XmppStreamElement::Starttls(starttls::Nonza::Proceed(_)))) => break,
                    Some(Ok(_)) | Some(Err(ReadError::SoftTimeout)) => (),
                    Some(Err(ReadError::HardError(e))) => return Err(e.into()),
                    Some(Err(ReadError::ParseError(e))) => {
                        return Err(io::Error::new(io::ErrorKind::InvalidData, e).into());
                    }
                    None | Some(Err(ReadError::StreamFooterReceived)) => {
                        return Err(Error::Disconnected);
                    }
                }
            }
            tcp = stream.into_inner().into_inner();
        }
        let (tls, binding) = self.tls(domain, tcp).await?;
        let tls = Tap::new(tls, self.tap.clone());
        Ok((
            initiate_stream(BufStream::new(tls), ns, header(), timeouts).await?,
            binding,
        ))
    }
}

/// Łącznik bez szyfrowania – tylko z serwerem na tym komputerze (testy); z podsłuchem jak TLS.
#[derive(Clone, Debug)]
pub(crate) struct PlainServerConnector {
    pub dns: DnsConfig,
    pub tap: Arc<TapShared>,
}

impl ServerConnector for PlainServerConnector {
    type Stream = BufStream<Tap<TcpStream>>;

    async fn connect(
        &self,
        jid: &Jid,
        ns: &'static str,
        timeouts: Timeouts,
    ) -> Result<(PendingFeaturesRecv<Self::Stream>, ChannelBinding), Error> {
        let tcp = self.dns.resolve().await?;
        let header = StreamHeader {
            to: Some(Cow::Owned(jid.domain().as_str().to_owned())),
            from: None,
            id: None,
        };
        let io = BufStream::new(Tap::new(tcp, self.tap.clone()));
        Ok((
            initiate_stream(io, ns, header, timeouts).await?,
            ChannelBinding::None,
        ))
    }
}

/// Weryfikator: najpierw weryfikacja z certyfikatami systemu, przy błędzie – lista zaufanych
/// odcisków; certyfikat spoza listy jest zapamiętywany dla okna certyfikatu.
#[derive(Debug)]
pub(crate) struct CertVerifier {
    host: String,
    inner: Arc<WebPkiServerVerifier>,
    trusted: Arc<HashSet<String>>,
    untrusted: Arc<Mutex<Option<CertInfo>>>,
}

impl CertVerifier {
    pub(crate) fn new(
        host: String,
        trusted: Arc<HashSet<String>>,
        untrusted: Arc<Mutex<Option<CertInfo>>>,
    ) -> Result<Self, Error> {
        let mut roots = RootCertStore::empty();
        roots.add_parsable_certificates(rustls_native_certs::load_native_certs().certs);
        let inner = WebPkiServerVerifier::builder(Arc::new(roots))
            .build()
            .map_err(|e| Error::Io(io::Error::other(format!("certyfikaty systemu: {e}"))))?;
        Ok(Self {
            host,
            inner,
            trusted,
            untrusted,
        })
    }
}

impl ServerCertVerifier for CertVerifier {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        intermediates: &[CertificateDer<'_>],
        server_name: &ServerName<'_>,
        ocsp: &[u8],
        now: UnixTime,
    ) -> Result<ServerCertVerified, RustlsError> {
        match self
            .inner
            .verify_server_cert(end_entity, intermediates, server_name, ocsp, now)
        {
            Ok(ok) => Ok(ok),
            Err(err) => {
                let fp = sha256_hex(end_entity.as_ref());
                if self.trusted.contains(&fp) {
                    return Ok(ServerCertVerified::assertion());
                }
                let info = cert_info(end_entity.as_ref(), &self.host, &describe_cert_error(&err));
                *self.untrusted.lock().unwrap_or_else(|p| p.into_inner()) = Some(info);
                Err(err)
            }
        }
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, RustlsError> {
        self.inner.verify_tls12_signature(message, cert, dss)
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, RustlsError> {
        self.inner.verify_tls13_signature(message, cert, dss)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.inner.supported_verify_schemes()
    }
}

/// Powód odrzucenia certyfikatu po polsku.
fn describe_cert_error(e: &RustlsError) -> String {
    use tokio_xmpp::rustls::CertificateError as C;
    match e {
        RustlsError::InvalidCertificate(c) => match c {
            C::UnknownIssuer => "nieznany wystawca (np. certyfikat podpisany samodzielnie)".into(),
            C::Expired | C::ExpiredContext { .. } => "certyfikat wygasł".into(),
            C::NotValidYet | C::NotValidYetContext { .. } => {
                "certyfikat nie jest jeszcze ważny".into()
            }
            C::NotValidForName | C::NotValidForNameContext { .. } => {
                "certyfikat wystawiono dla innego serwera".into()
            }
            C::Revoked => "certyfikat unieważniony".into(),
            C::BadSignature => "nieprawidłowy podpis certyfikatu".into(),
            other => format!("nieprawidłowy certyfikat ({other:?})"),
        },
        other => other.to_string(),
    }
}

// ---------------------------------------------------------------- tunel przez pośrednika

/// Połączenie TCP z `host:port` przez serwer pośredniczący.
pub(crate) async fn connect_via_proxy(p: &Proxy, host: &str, port: u16) -> io::Result<TcpStream> {
    let bad = |m: &str| io::Error::new(io::ErrorKind::InvalidData, m.to_owned());
    if host.len() > 255 || p.login.len() > 255 || p.password.expose().len() > 255 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "za długa nazwa serwera, login albo hasło pośrednika",
        ));
    }
    let mut s = TcpStream::connect((p.host.as_str(), p.port)).await?;
    match p.kind {
        ProxyKind::Http => {
            let mut req = format!("CONNECT {host}:{port} HTTP/1.1\r\nHost: {host}:{port}\r\n");
            if !p.login.is_empty() {
                let creds = format!("{}:{}", p.login, p.password.expose());
                let b64 = base64::engine::general_purpose::STANDARD.encode(creds);
                req.push_str(&format!("Proxy-Authorization: Basic {b64}\r\n"));
            }
            req.push_str("\r\n");
            s.write_all(req.as_bytes()).await?;
            let mut head = Vec::with_capacity(256);
            let mut byte = [0u8; 1];
            while !head.ends_with(b"\r\n\r\n") {
                if head.len() >= 8192 {
                    return Err(bad("za długa odpowiedź serwera pośredniczącego"));
                }
                if s.read(&mut byte).await? == 0 {
                    return Err(io::Error::new(
                        io::ErrorKind::UnexpectedEof,
                        "serwer pośredniczący zamknął połączenie",
                    ));
                }
                head.push(byte[0]);
            }
            let text = String::from_utf8_lossy(&head);
            let status = text.lines().next().unwrap_or("");
            let code = status.split_whitespace().nth(1).unwrap_or("");
            if !code.starts_with('2') {
                return Err(io::Error::other(format!(
                    "serwer pośredniczący HTTP odmówił: {}",
                    status.chars().take(120).collect::<String>()
                )));
            }
        }
        ProxyKind::Socks5 => {
            let auth = !p.login.is_empty();
            s.write_all(if auth {
                &[0x05, 0x02, 0x00, 0x02]
            } else {
                &[0x05, 0x01, 0x00]
            })
            .await?;
            let mut r = [0u8; 2];
            s.read_exact(&mut r).await?;
            if r[0] != 0x05 {
                return Err(bad("nieprawidłowa odpowiedź SOCKS5"));
            }
            match r[1] {
                0x00 => {}
                0x02 if auth => {
                    let (u, pw) = (p.login.as_bytes(), p.password.expose().as_bytes());
                    let mut req = vec![0x01, u.len() as u8];
                    req.extend_from_slice(u);
                    req.push(pw.len() as u8);
                    req.extend_from_slice(pw);
                    s.write_all(&req).await?;
                    let mut a = [0u8; 2];
                    s.read_exact(&mut a).await?;
                    if a[1] != 0x00 {
                        return Err(io::Error::new(
                            io::ErrorKind::PermissionDenied,
                            "serwer SOCKS5 odrzucił login lub hasło",
                        ));
                    }
                }
                _ => {
                    return Err(io::Error::new(
                        io::ErrorKind::PermissionDenied,
                        "serwer SOCKS5 wymaga innego sposobu uwierzytelniania",
                    ));
                }
            }
            let mut req = vec![0x05, 0x01, 0x00, 0x03, host.len() as u8];
            req.extend_from_slice(host.as_bytes());
            req.extend_from_slice(&port.to_be_bytes());
            s.write_all(&req).await?;
            let mut h = [0u8; 4];
            s.read_exact(&mut h).await?;
            if h[1] != 0x00 {
                return Err(io::Error::other(format!(
                    "serwer SOCKS5 nie połączył (kod {})",
                    h[1]
                )));
            }
            let rest = match h[3] {
                0x01 => 4 + 2,
                0x04 => 16 + 2,
                0x03 => {
                    let mut l = [0u8; 1];
                    s.read_exact(&mut l).await?;
                    usize::from(l[0]) + 2
                }
                _ => return Err(bad("nieznany typ adresu w odpowiedzi SOCKS5")),
            };
            let mut skip = vec![0u8; rest];
            s.read_exact(&mut skip).await?;
        }
        ProxyKind::Socks4 => {
            // SOCKS4a: adres 0.0.0.1 i nazwa serwera na końcu.
            let mut req = vec![0x04, 0x01];
            req.extend_from_slice(&port.to_be_bytes());
            req.extend_from_slice(&[0, 0, 0, 1]);
            req.extend_from_slice(p.login.as_bytes());
            req.push(0);
            req.extend_from_slice(host.as_bytes());
            req.push(0);
            s.write_all(&req).await?;
            let mut r = [0u8; 8];
            s.read_exact(&mut r).await?;
            if r[1] != 0x5A {
                return Err(io::Error::other(format!(
                    "serwer SOCKS4 nie połączył (kod {})",
                    r[1]
                )));
            }
        }
    }
    Ok(s)
}

// ---------------------------------------------------------------- odcisk i pola X.509

pub(crate) fn sha256_hex(der: &[u8]) -> String {
    ring::digest::digest(&ring::digest::SHA256, der)
        .as_ref()
        .iter()
        .map(|b| format!("{b:02X}"))
        .collect::<Vec<_>>()
        .join(":")
}

/// Czy tekst wygląda na odcisk SHA-256 (`AA:BB:…`, 32 bajty).
pub fn is_fingerprint(s: &str) -> bool {
    s.len() == 95
        && s.split(':').count() == 32
        && s.split(':').all(|b| {
            b.len() == 2
                && b.bytes()
                    .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_lowercase())
        })
}

fn cert_info(der: &[u8], host: &str, reason: &str) -> CertInfo {
    let t = parse_tbs(der).unwrap_or_default();
    let dash = |s: String| if s.is_empty() { "–".to_owned() } else { s };
    CertInfo {
        host: host.to_owned(),
        subject: dash(t.subject),
        issuer: dash(t.issuer),
        serial: dash(t.serial),
        valid_from: dash(t.valid_from),
        valid_to: dash(t.valid_to),
        sha256: sha256_hex(der),
        reason: reason.to_owned(),
    }
}

#[derive(Default)]
struct Tbs {
    serial: String,
    issuer: String,
    valid_from: String,
    valid_to: String,
    subject: String,
}

/// Element DER: (znacznik, zawartość, reszta).
fn tlv(buf: &[u8]) -> Option<(u8, &[u8], &[u8])> {
    let &tag = buf.first()?;
    let &len = buf.get(1)?;
    let (len, hdr) = if len < 0x80 {
        (usize::from(len), 2)
    } else {
        let n = usize::from(len & 0x7f);
        if n == 0 || n > 4 {
            return None;
        }
        let l = buf
            .get(2..2 + n)?
            .iter()
            .fold(0usize, |a, &b| (a << 8) | usize::from(b));
        (l, 2 + n)
    };
    let end = hdr.checked_add(len)?;
    Some((tag, buf.get(hdr..end)?, &buf[end..]))
}

fn parse_tbs(der: &[u8]) -> Option<Tbs> {
    let (0x30, cert, _) = tlv(der)? else {
        return None;
    };
    let (0x30, mut tbs, _) = tlv(cert)? else {
        return None;
    };
    if tbs.first() == Some(&0xA0) {
        tbs = tlv(tbs)?.2;
    }
    let (0x02, serial, rest) = tlv(tbs)? else {
        return None;
    };
    let rest = tlv(rest)?.2; // algorytm podpisu
    let (0x30, issuer, rest) = tlv(rest)? else {
        return None;
    };
    let (0x30, validity, rest) = tlv(rest)? else {
        return None;
    };
    let (from, to) = match tlv(validity) {
        Some((t1, v1, r)) => (
            asn1_time(t1, v1),
            tlv(r).map(|(t, v, _)| asn1_time(t, v)).unwrap_or_default(),
        ),
        None => Default::default(),
    };
    let subject = match tlv(rest) {
        Some((0x30, s, _)) => name(s),
        _ => String::new(),
    };
    Some(Tbs {
        serial: serial
            .iter()
            .map(|b| format!("{b:02X}"))
            .collect::<Vec<_>>()
            .join(":"),
        issuer: name(issuer),
        valid_from: from,
        valid_to: to,
        subject,
    })
}

fn asn1_time(tag: u8, bytes: &[u8]) -> String {
    let s = std::str::from_utf8(bytes).unwrap_or("");
    if !s.is_ascii() {
        return String::new();
    }
    match tag {
        0x17 if s.len() >= 12 => {
            let yy: u16 = s[0..2].parse().unwrap_or(0);
            let year = if yy >= 50 { 1900 + yy } else { 2000 + yy };
            format!(
                "{year}-{}-{} {}:{}:{} UTC",
                &s[2..4],
                &s[4..6],
                &s[6..8],
                &s[8..10],
                &s[10..12]
            )
        }
        0x18 if s.len() >= 14 => format!(
            "{}-{}-{} {}:{}:{} UTC",
            &s[0..4],
            &s[4..6],
            &s[6..8],
            &s[8..10],
            &s[10..12],
            &s[12..14]
        ),
        _ => String::new(),
    }
}

fn name(mut buf: &[u8]) -> String {
    let mut parts = Vec::new();
    while let Some((0x31, mut rdn, rest)) = tlv(buf) {
        buf = rest;
        while let Some((0x30, atv, r)) = tlv(rdn) {
            rdn = r;
            if let Some((0x06, oid, v)) = tlv(atv)
                && let Some((_, val, _)) = tlv(v)
            {
                let label = match oid {
                    [0x55, 0x04, 0x03] => "CN=",
                    [0x55, 0x04, 0x06] => "C=",
                    [0x55, 0x04, 0x0A] => "O=",
                    [0x55, 0x04, 0x0B] => "OU=",
                    _ => "",
                };
                let text: String = String::from_utf8_lossy(val)
                    .chars()
                    .filter(|c| !c.is_control())
                    .take(200)
                    .collect();
                parts.push(format!("{label}{text}"));
            }
            if parts.len() >= 16 {
                break;
            }
        }
    }
    parts.join(", ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::net::TcpListener;

    fn der(tag: u8, body: &[u8]) -> Vec<u8> {
        let mut v = vec![tag];
        if body.len() < 0x80 {
            v.push(body.len() as u8);
        } else {
            v.push(0x82);
            v.extend_from_slice(&(body.len() as u16).to_be_bytes());
        }
        v.extend_from_slice(body);
        v
    }

    fn cn(text: &str) -> Vec<u8> {
        let atv = [der(0x06, &[0x55, 0x04, 0x03]), der(0x0C, text.as_bytes())].concat();
        der(0x30, &der(0x31, &der(0x30, &atv)))
    }

    #[test]
    fn parses_certificate_fields() {
        let validity = [der(0x17, b"250101120000Z"), der(0x18, b"20300101120000Z")].concat();
        let tbs = [
            der(0xA0, &der(0x02, &[2])),
            der(0x02, &[0x01, 0xAB]),
            der(0x30, &der(0x06, &[1])),
            cn("Wystawca"),
            der(0x30, &validity),
            cn("serwer.pl"),
        ]
        .concat();
        let cert = der(0x30, &[der(0x30, &tbs), der(0x30, &[])].concat());
        let i = cert_info(&cert, "serwer.pl", "test");
        assert_eq!(i.serial, "01:AB");
        assert_eq!(i.issuer, "CN=Wystawca");
        assert_eq!(i.subject, "CN=serwer.pl");
        assert_eq!(i.valid_from, "2025-01-01 12:00:00 UTC");
        assert_eq!(i.valid_to, "2030-01-01 12:00:00 UTC");
        assert!(is_fingerprint(&i.sha256));
        // Śmieci – bez paniki, puste pola.
        let junk = cert_info(&[0x30, 0x84, 0xff, 0xff, 0xff, 0xff], "x", "y");
        assert_eq!(junk.subject, "–");
        assert!(tlv(&[0x30, 0x05, 1]).is_none());
    }

    #[test]
    fn fingerprints() {
        let fp = sha256_hex(b"abc");
        assert!(is_fingerprint(&fp));
        assert!(!is_fingerprint(&fp.to_lowercase()));
        assert!(!is_fingerprint("AA:BB"));
    }

    fn proxy(kind: ProxyKind, port: u16, login: &str) -> Proxy {
        Proxy {
            kind,
            host: "127.0.0.1".into(),
            port,
            login: login.into(),
            password: Secret::new("tajne".into()).unwrap(),
        }
    }

    #[tokio::test]
    async fn http_connect() {
        let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = l.local_addr().unwrap().port();
        let server = tokio::spawn(async move {
            let (mut s, _) = l.accept().await.unwrap();
            let mut buf = vec![0u8; 1024];
            let n = s.read(&mut buf).await.unwrap();
            let req = String::from_utf8_lossy(&buf[..n]).into_owned();
            s.write_all(b"HTTP/1.1 200 Connection established\r\n\r\n")
                .await
                .unwrap();
            req
        });
        connect_via_proxy(&proxy(ProxyKind::Http, port, "jan"), "xmpp.pl", 5222)
            .await
            .unwrap();
        let req = server.await.unwrap();
        assert!(req.starts_with("CONNECT xmpp.pl:5222 HTTP/1.1\r\n"));
        assert!(req.contains("Proxy-Authorization: Basic amFuOnRham5l\r\n"));
    }

    #[tokio::test]
    async fn http_refused() {
        let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = l.local_addr().unwrap().port();
        tokio::spawn(async move {
            let (mut s, _) = l.accept().await.unwrap();
            let mut buf = [0u8; 512];
            let _ = s.read(&mut buf).await;
            let _ = s
                .write_all(b"HTTP/1.1 407 Proxy Authentication Required\r\n\r\n")
                .await;
        });
        let e = connect_via_proxy(&proxy(ProxyKind::Http, port, ""), "xmpp.pl", 5222)
            .await
            .unwrap_err();
        assert!(e.to_string().contains("407"));
    }

    #[tokio::test]
    async fn socks5_with_login() {
        let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = l.local_addr().unwrap().port();
        let server = tokio::spawn(async move {
            let (mut s, _) = l.accept().await.unwrap();
            let mut hello = [0u8; 4];
            s.read_exact(&mut hello).await.unwrap();
            assert_eq!(hello, [5, 2, 0, 2]);
            s.write_all(&[5, 2]).await.unwrap();
            let mut auth = [0u8; 2 + 3 + 1 + 5];
            s.read_exact(&mut auth).await.unwrap();
            assert_eq!(&auth[2..5], b"jan");
            s.write_all(&[1, 0]).await.unwrap();
            let mut req = [0u8; 5 + 7 + 2];
            s.read_exact(&mut req).await.unwrap();
            assert_eq!(&req[5..12], b"xmpp.pl");
            s.write_all(&[5, 0, 0, 1, 127, 0, 0, 1, 0, 80])
                .await
                .unwrap();
        });
        connect_via_proxy(&proxy(ProxyKind::Socks5, port, "jan"), "xmpp.pl", 5222)
            .await
            .unwrap();
        server.await.unwrap();
    }

    #[tokio::test]
    async fn socks4a() {
        let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = l.local_addr().unwrap().port();
        tokio::spawn(async move {
            let (mut s, _) = l.accept().await.unwrap();
            let mut req = [0u8; 8 + 1 + 8];
            s.read_exact(&mut req).await.unwrap();
            assert_eq!(&req[..4], &[4, 1, 0x14, 0x66]);
            s.write_all(&[0, 0x5B, 0, 0, 0, 0, 0, 0]).await.unwrap();
        });
        let e = connect_via_proxy(&proxy(ProxyKind::Socks4, port, ""), "xmpp.pl", 5222)
            .await
            .unwrap_err();
        assert!(e.to_string().contains("SOCKS4"));
    }
}
