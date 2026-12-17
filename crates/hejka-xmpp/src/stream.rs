//! Zwykłe połączenie TCP albo TLS do podanego hosta – dla wtyczek protokołowych (gniazda
//! otwierane przez rdzeń w imieniu wtyczki, np. Gadu-Gadu). Te same ustawienia sieci co dla
//! XMPP: serwer pośredniczący, DNS (także droga zapasowa na Androidzie), weryfikacja
//! certyfikatu z certyfikatami systemu i listą zaufanych odcisków; certyfikat odrzucony trafia
//! do okna certyfikatu jak przy koncie XMPP.
//!
//! Lista dozwolonych hostów i portów jest sprawdzana wyżej (wykonawca wtyczek) – ta funkcja
//! łączy się tam, gdzie każe wołający.

use std::collections::HashSet;
use std::io;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tokio::io::{AsyncRead, AsyncWrite};
use tokio::net::TcpStream;
use tokio_rustls::TlsConnector;
use tokio_xmpp::rustls::ClientConfig;
use tokio_xmpp::rustls::pki_types::ServerName;

use crate::transport::{CertInfo, CertVerifier, connect_via_proxy};
use crate::{Network, dns};

/// Najdłuższe nawiązanie połączenia (TCP, pośrednik i TLS razem).
pub const OPEN_TIMEOUT: Duration = Duration::from_secs(30);

/// Strumień bajtów (TCP albo TLS).
pub trait Stream: AsyncRead + AsyncWrite + Unpin + Send {}
impl<T: AsyncRead + AsyncWrite + Unpin + Send> Stream for T {}

/// Błąd otwarcia połączenia.
#[derive(Debug)]
pub enum OpenError {
    /// Tekst dla użytkownika (np. „Połączenie odrzucone”).
    Failed(String),
    /// Certyfikat nie przeszedł weryfikacji i nie jest na liście zaufanych.
    Untrusted(Box<CertInfo>),
}

impl std::fmt::Display for OpenError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            OpenError::Failed(e) => f.write_str(e),
            OpenError::Untrusted(c) => write!(f, "certyfikat serwera {}: {}", c.host, c.reason),
        }
    }
}

fn failed(e: impl std::fmt::Display) -> OpenError {
    OpenError::Failed(e.to_string())
}

async fn tcp(host: &str, port: u16, network: &Network) -> io::Result<TcpStream> {
    match &network.proxy {
        Some(p) => connect_via_proxy(p, host, port).await,
        None => {
            dns::settled(dns::PENDING_WAIT).await;
            dns::connect_without_srv(host, port).await
        }
    }
}

/// Otwiera połączenie z `host:port`; `tls` – szyfrowane, z weryfikacją certyfikatu dla `host`.
pub async fn open(
    host: &str,
    port: u16,
    tls: bool,
    network: &Network,
) -> Result<Box<dyn Stream>, OpenError> {
    let work = async {
        let tcp = tcp(host, port, network).await.map_err(failed)?;
        if !tls {
            return Ok(Box::new(tcp) as Box<dyn Stream>);
        }
        crate::connect::install_crypto_provider();
        let server_name = ServerName::try_from(host.to_owned()).map_err(failed)?;
        let untrusted = Arc::new(Mutex::new(None));
        let trusted: Arc<HashSet<String>> =
            Arc::new(network.trusted_certs.iter().cloned().collect());
        let verifier = Arc::new(
            CertVerifier::new(host.to_owned(), trusted, untrusted.clone()).map_err(failed)?,
        );
        let config = ClientConfig::builder()
            .dangerous()
            .with_custom_certificate_verifier(verifier)
            .with_no_client_auth();
        match TlsConnector::from(Arc::new(config))
            .connect(server_name, tcp)
            .await
        {
            Ok(s) => Ok(Box::new(s) as Box<dyn Stream>),
            Err(e) => match untrusted.lock().unwrap_or_else(|p| p.into_inner()).take() {
                Some(info) => Err(OpenError::Untrusted(Box::new(info))),
                None => Err(failed(e)),
            },
        }
    };
    tokio::time::timeout(OPEN_TIMEOUT, work)
        .await
        .unwrap_or_else(|_| Err(OpenError::Failed("serwer nie odpowiada".into())))
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    #[tokio::test]
    async fn plain_connection_and_refusal() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(async move {
            let (mut s, _) = listener.accept().await.unwrap();
            s.write_all(b"hej").await.unwrap();
        });
        let mut s = open("127.0.0.1", port, false, &Network::default())
            .await
            .unwrap();
        let mut buf = [0u8; 3];
        s.read_exact(&mut buf).await.unwrap();
        assert_eq!(&buf, b"hej");
        // Port bez serwera – błąd z opisem, bez paniki.
        let closed = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let dead = closed.local_addr().unwrap().port();
        drop(closed);
        assert!(matches!(
            open("127.0.0.1", dead, false, &Network::default()).await,
            Err(OpenError::Failed(_))
        ));
    }

    #[tokio::test]
    async fn tls_to_plain_server_fails_cleanly() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(async move {
            let (mut s, _) = listener.accept().await.unwrap();
            let _ = s.write_all(b"not tls at all\r\n").await;
        });
        assert!(
            open("localhost", port, true, &Network::default())
                .await
                .is_err()
        );
    }
}
