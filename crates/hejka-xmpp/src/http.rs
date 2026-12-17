//! Mały klient HTTP/1.1 do plików: wysyłanie przez HTTP File Upload (XEP-0363, `PUT`) i pobieranie
//! plików i obrazków z odnośników w wiadomościach (`GET`). Własny, bez nowej zależności – TLS jak
//! w połączeniu XMPP (`tokio-rustls`, certyfikaty systemu), serwer pośredniczący konta.
//!
//! Adres i odpowiedź są obce: tylko `http`/`https`, bez danych logowania w adresie, nagłówki
//! odpowiedzi do 16 KiB, treść do limitu wywołującego, do 3 przekierowań (bez zejścia z `https` na
//! `http`), limity czasu na połączeniu i każdym odczycie. Adresy lokalne (pętla zwrotna, sieci
//! prywatne) są zablokowane, chyba że wywołujący wprost na nie pozwoli (serwer testowy) – odnośnik
//! od rozmówcy nie może posłużyć do odpytywania sieci domowej.

use std::net::{IpAddr, SocketAddr};
use std::path::Path;
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, BufReader};
use tokio::net::TcpStream;
use tokio_rustls::TlsConnector;
use tokio_xmpp::rustls::pki_types::ServerName;
use tokio_xmpp::rustls::{ClientConfig, RootCertStore};

use crate::transport::{Proxy, connect_via_proxy};

/// Najdłuższy adres, jaki przyjmujemy.
pub const MAX_URL: usize = 2048;
const MAX_HEAD: usize = 16 * 1024;
const MAX_HEADERS: usize = 100;
const MAX_REDIRECTS: usize = 3;
const CONNECT_TIMEOUT: Duration = Duration::from_secs(20);
const IO_TIMEOUT: Duration = Duration::from_secs(30);
const CHUNK: usize = 32 * 1024;

/// Adres `http(s)://host[:port]/ścieżka`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Url {
    pub https: bool,
    pub host: String,
    pub port: u16,
    /// Ścieżka z zapytaniem (zawsze od `/`), bez fragmentu `#…`.
    pub target: String,
}

impl Url {
    pub fn parse(s: &str) -> Result<Self, String> {
        let s = s.trim();
        if s.len() > MAX_URL {
            return Err("Adres jest za długi".into());
        }
        if s.chars().any(|c| c.is_control() || c.is_whitespace()) {
            return Err("Adres zawiera niedozwolone znaki".into());
        }
        let (https, rest) = if let Some(r) = strip_prefix_ci(s, "https://") {
            (true, r)
        } else if let Some(r) = strip_prefix_ci(s, "http://") {
            (false, r)
        } else {
            return Err("Obsługiwane są tylko adresy http i https".into());
        };
        let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
        let (authority, tail) = rest.split_at(end);
        if authority.contains('@') {
            return Err("Adres z danymi logowania nie jest obsługiwany".into());
        }
        let (host, port) = if let Some(v6) = authority.strip_prefix('[') {
            let (h, after) = v6.split_once(']').ok_or("Nieprawidłowy adres")?;
            h.parse::<std::net::Ipv6Addr>()
                .map_err(|_| "Nieprawidłowy adres IPv6")?;
            let port = match after {
                "" => None,
                p => Some(p.strip_prefix(':').ok_or("Nieprawidłowy port")?),
            };
            (h.to_owned(), port)
        } else {
            match authority.rsplit_once(':') {
                Some((h, p)) => (h.to_owned(), Some(p)),
                None => (authority.to_owned(), None),
            }
        };
        let port = match port {
            None => {
                if https {
                    443
                } else {
                    80
                }
            }
            Some(p) => p
                .parse::<u16>()
                .ok()
                .filter(|p| *p != 0)
                .ok_or("Nieprawidłowy port")?,
        };
        let host = host.to_ascii_lowercase();
        let host_ok = !host.is_empty()
            && host.len() <= 253
            && (host.parse::<IpAddr>().is_ok()
                || host
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'.'));
        if !host_ok {
            return Err("Nieprawidłowa nazwa serwera w adresie".into());
        }
        let tail = tail.split('#').next().unwrap_or_default();
        let target = if tail.starts_with('/') {
            tail.to_owned()
        } else {
            format!("/{tail}")
        };
        Ok(Self {
            https,
            host,
            port,
            target,
        })
    }

    fn host_header(&self) -> String {
        let host = if self.host.contains(':') {
            format!("[{}]", self.host)
        } else {
            self.host.clone()
        };
        let default = if self.https { 443 } else { 80 };
        if self.port == default {
            host
        } else {
            format!("{host}:{}", self.port)
        }
    }

    /// Ostatni człon ścieżki (bez zapytania), po odkodowaniu `%XX` – podpowiedź nazwy pliku.
    pub fn file_name(&self) -> String {
        let path = self.target.split('?').next().unwrap_or_default();
        let last = path.rsplit('/').next().unwrap_or_default();
        percent_decode(last)
    }
}

impl std::fmt::Display for Url {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let scheme = if self.https { "https" } else { "http" };
        write!(f, "{scheme}://{}{}", self.host_header(), self.target)
    }
}

fn strip_prefix_ci<'a>(s: &'a str, prefix: &str) -> Option<&'a str> {
    (s.len() >= prefix.len() && s[..prefix.len()].eq_ignore_ascii_case(prefix))
        .then(|| &s[prefix.len()..])
}

/// Odkodowanie `%XX` (niepełne sekwencje zostają jak są), wynik jako UTF-8 ze zamianą błędów.
pub fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%'
            && i + 2 < b.len()
            && let Ok(v) = u8::from_str_radix(&s[i + 1..i + 3], 16)
        {
            out.push(v);
            i += 3;
            continue;
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Ustawienia połączenia: serwer pośredniczący konta i zgoda na adresy lokalne.
#[derive(Clone, Debug, Default)]
pub struct Options {
    pub proxy: Option<Proxy>,
    /// Tylko serwer testowy i adresy wpisane przez użytkownika w ustawieniach.
    pub allow_local: bool,
    /// Przekierowanie kończy pobieranie błędem (wtyczki: host sprawdzony przed pobraniem nie może
    /// się zmienić po drodze).
    pub no_redirects: bool,
    /// Tylko testy (serwer testowy usług HTTP): połączenie zwykłym TCP pod ten adres zamiast do
    /// hosta z adresu (nagłówek `Host` bez zmian). Program – tylko w teście okna, zwykle `None`.
    pub connect_to: Option<SocketAddr>,
}

/// Przerwanie trwającego transferu (przycisk „Usuń” w oknie transferów, zamknięcie programu).
#[derive(Clone, Debug, Default)]
pub struct Cancel(Arc<AtomicBool>);

impl Cancel {
    pub fn cancel(&self) {
        self.0.store(true, Ordering::Relaxed);
    }
    pub fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::Relaxed)
    }
}

const CANCELLED: &str = "Przerwano";

/// Adres należy do sieci lokalnej albo specjalnej (nie do internetu).
pub fn is_local(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            let o = v4.octets();
            v4.is_loopback()
                || v4.is_private()
                || v4.is_link_local()
                || v4.is_unspecified()
                || v4.is_broadcast()
                || v4.is_multicast()
                || v4.is_documentation()
                || o[0] == 0
                || (o[0] == 100 && (64..128).contains(&o[1])) // CGNAT
                || o[0] >= 240
        }
        IpAddr::V6(v6) => {
            if let Some(v4) = v6.to_ipv4_mapped() {
                return is_local(IpAddr::V4(v4));
            }
            let s = v6.segments();
            v6.is_loopback()
                || v6.is_unspecified()
                || v6.is_multicast()
                || (s[0] & 0xfe00) == 0xfc00 // ULA
                || (s[0] & 0xffc0) == 0xfe80 // link-local
        }
    }
}

trait Stream: AsyncRead + AsyncWrite + Unpin + Send {}
impl<T: AsyncRead + AsyncWrite + Unpin + Send> Stream for T {}

async fn timed<T>(
    fut: impl std::future::Future<Output = std::io::Result<T>>,
    d: Duration,
) -> Result<T, String> {
    match tokio::time::timeout(d, fut).await {
        Ok(Ok(v)) => Ok(v),
        Ok(Err(e)) => Err(format!("Błąd połączenia: {e}")),
        Err(_) => Err("Serwer nie odpowiada (limit czasu)".into()),
    }
}

fn tls_config() -> Result<Arc<ClientConfig>, String> {
    let mut roots = RootCertStore::empty();
    roots.add_parsable_certificates(rustls_native_certs::load_native_certs().certs);
    if roots.is_empty() {
        return Err("Brak certyfikatów systemu".into());
    }
    let mut config = ClientConfig::builder()
        .with_root_certificates(roots)
        .with_no_client_auth();
    // ALPN: serwery dzielące port 443 między XMPP przez TLS i HTTPS (np. jix.im) rozpoznają HTTP po ALPN –
    // bez niego żądanie trafia do serwera XMPP, który zrywa połączenie.
    config.alpn_protocols = vec![b"http/1.1".to_vec()];
    Ok(Arc::new(config))
}

async fn open(url: &Url, opts: &Options) -> Result<Pin<Box<dyn Stream>>, String> {
    if let Some(addr) = opts.connect_to {
        return Ok(Box::pin(
            timed(TcpStream::connect(addr), CONNECT_TIMEOUT).await?,
        ));
    }
    let literal = url.host.parse::<IpAddr>().ok();
    let tcp = match &opts.proxy {
        Some(p) => {
            // Nazwę rozwiązuje pośrednik – sprawdzić można tylko adres podany wprost.
            if literal.is_some_and(is_local) && !opts.allow_local {
                return Err("Adresy sieci lokalnej są zablokowane".into());
            }
            timed(connect_via_proxy(p, &url.host, url.port), CONNECT_TIMEOUT).await?
        }
        None => {
            let addrs: Vec<SocketAddr> = timed(
                tokio::net::lookup_host((url.host.as_str(), url.port)),
                CONNECT_TIMEOUT,
            )
            .await?
            .collect();
            let allowed: Vec<SocketAddr> = addrs
                .into_iter()
                .filter(|a| opts.allow_local || !is_local(a.ip()))
                .collect();
            if allowed.is_empty() {
                return Err("Adresy sieci lokalnej są zablokowane albo serwer nie istnieje".into());
            }
            // Łączymy z adresem już sprawdzonym (nie drugi raz z nazwą – bez podmiany w DNS).
            let mut last = String::new();
            let mut tcp = None;
            for a in allowed.iter().take(4) {
                match timed(TcpStream::connect(a), CONNECT_TIMEOUT).await {
                    Ok(s) => {
                        tcp = Some(s);
                        break;
                    }
                    Err(e) => last = e,
                }
            }
            tcp.ok_or(last)?
        }
    };
    if !url.https {
        return Ok(Box::pin(tcp));
    }
    let name = ServerName::try_from(url.host.clone()).map_err(|_| "Nieprawidłowa nazwa serwera")?;
    let tls = timed(
        TlsConnector::from(tls_config()?).connect(name, tcp),
        CONNECT_TIMEOUT,
    )
    .await?;
    Ok(Box::pin(tls))
}

/// Nagłówek żądania od serwera (szczelina XEP-0363) – tylko dozwolone nazwy, bez znaków nowego wiersza.
pub fn header_allowed(name: &str, value: &str) -> bool {
    let name_ok =
        ["authorization", "cookie", "expires"].contains(&name.to_ascii_lowercase().as_str());
    name_ok && value.len() <= 4096 && !value.chars().any(|c| c.is_control())
}

struct Head {
    status: u16,
    headers: Vec<(String, String)>,
}

impl Head {
    fn get(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, v)| v.as_str())
    }
}

async fn read_head<R: AsyncBufReadExt + Unpin>(r: &mut R) -> Result<Head, String> {
    let mut total = 0;
    let mut lines = Vec::new();
    loop {
        let mut line = Vec::new();
        let n = timed(
            (&mut *r)
                .take((MAX_HEAD - total + 1) as u64)
                .read_until(b'\n', &mut line),
            IO_TIMEOUT,
        )
        .await?;
        if n == 0 {
            return Err("Serwer zamknął połączenie bez odpowiedzi".into());
        }
        total += n;
        if total > MAX_HEAD || lines.len() > MAX_HEADERS {
            return Err("Za długie nagłówki odpowiedzi".into());
        }
        let line = String::from_utf8_lossy(&line)
            .trim_end_matches(['\r', '\n'])
            .to_owned();
        if line.is_empty() {
            if lines.is_empty() {
                continue;
            }
            break;
        }
        lines.push(line);
    }
    let status_line = lines.remove(0);
    let mut parts = status_line.splitn(3, ' ');
    let version = parts.next().unwrap_or_default();
    let status = parts
        .next()
        .and_then(|c| c.parse::<u16>().ok())
        .filter(|_| version.starts_with("HTTP/1."))
        .ok_or("Nieprawidłowa odpowiedź serwera")?;
    let headers = lines
        .into_iter()
        .filter_map(|l| {
            let (n, v) = l.split_once(':')?;
            Some((n.trim().to_ascii_lowercase(), v.trim().to_owned()))
        })
        .collect();
    Ok(Head { status, headers })
}

/// Treść odpowiedzi kawałkami do `sink`; razem najwyżej `max` bajtów.
async fn read_body<R: AsyncBufReadExt + Unpin>(
    r: &mut R,
    head: &Head,
    max: u64,
    cancel: &Cancel,
    sink: &mut (dyn FnMut(&[u8]) -> Result<(), String> + Send),
) -> Result<u64, String> {
    let too_big = || format!("Plik jest większy niż limit ({} B)", max);
    let chunked = head
        .get("transfer-encoding")
        .is_some_and(|v| v.to_ascii_lowercase().contains("chunked"));
    let mut got: u64 = 0;
    let mut buf = vec![0u8; CHUNK];
    if chunked {
        loop {
            let mut line = Vec::new();
            timed(
                (&mut *r).take(1024).read_until(b'\n', &mut line),
                IO_TIMEOUT,
            )
            .await?;
            let text = String::from_utf8_lossy(&line);
            let size_hex = text.trim().split(';').next().unwrap_or_default();
            let mut left =
                u64::from_str_radix(size_hex, 16).map_err(|_| "Nieprawidłowa odpowiedź serwera")?;
            if left == 0 {
                break;
            }
            if got + left > max {
                return Err(too_big());
            }
            while left > 0 {
                if cancel.is_cancelled() {
                    return Err(CANCELLED.into());
                }
                let want = left.min(CHUNK as u64) as usize;
                let n = timed(r.read(&mut buf[..want]), IO_TIMEOUT).await?;
                if n == 0 {
                    return Err("Połączenie przerwane w trakcie pobierania".into());
                }
                sink(&buf[..n])?;
                got += n as u64;
                left -= n as u64;
            }
            let mut crlf = Vec::new();
            timed((&mut *r).take(2).read_until(b'\n', &mut crlf), IO_TIMEOUT).await?;
        }
        return Ok(got);
    }
    let length = match head.get("content-length") {
        Some(v) => Some(
            v.parse::<u64>()
                .map_err(|_| "Nieprawidłowa długość odpowiedzi")?,
        ),
        None => None,
    };
    if length.is_some_and(|l| l > max) {
        return Err(too_big());
    }
    loop {
        if cancel.is_cancelled() {
            return Err(CANCELLED.into());
        }
        if length.is_some_and(|l| got >= l) {
            break;
        }
        let n = timed(r.read(&mut buf), IO_TIMEOUT).await?;
        if n == 0 {
            if length.is_some_and(|l| got < l) {
                return Err("Połączenie przerwane w trakcie pobierania".into());
            }
            break;
        }
        let n = match length {
            Some(l) => n.min((l - got) as usize),
            None => n,
        };
        if got + n as u64 > max {
            return Err(too_big());
        }
        sink(&buf[..n])?;
        got += n as u64;
    }
    Ok(got)
}

fn status_error(status: u16) -> String {
    match status {
        401 | 403 => format!("Serwer odmówił dostępu (HTTP {status})"),
        404 | 410 => format!("Plik nie istnieje na serwerze (HTTP {status})"),
        413 => "Plik jest za duży dla serwera (HTTP 413)".into(),
        _ => format!("Błąd serwera (HTTP {status})"),
    }
}

/// Wysyła plik `path` (`size` bajtów) żądaniem `PUT` na adres szczeliny XEP-0363.
#[allow(clippy::too_many_arguments)]
pub async fn put_file(
    url: &str,
    headers: &[(String, String)],
    path: &Path,
    size: u64,
    content_type: &str,
    opts: &Options,
    cancel: &Cancel,
    progress: &(dyn Fn(u64) + Send + Sync),
) -> Result<(), String> {
    let url = Url::parse(url)?;
    if !url.https && !opts.allow_local {
        return Err("Serwer plików podał adres bez szyfrowania (http)".into());
    }
    let content_type = if content_type.chars().any(|c| c.is_control()) || content_type.len() > 255 {
        "application/octet-stream"
    } else {
        content_type
    };
    let mut file = tokio::fs::File::open(path)
        .await
        .map_err(|e| format!("Nie można otworzyć pliku: {e}"))?;
    let mut stream = open(&url, opts).await?;
    let mut req = format!(
        "PUT {} HTTP/1.1\r\nHost: {}\r\nUser-Agent: Hejka IM\r\nContent-Type: {content_type}\r\nContent-Length: {size}\r\nConnection: close\r\n",
        url.target,
        url.host_header()
    );
    for (n, v) in headers.iter().filter(|(n, v)| header_allowed(n, v)) {
        req.push_str(&format!("{n}: {v}\r\n"));
    }
    req.push_str("\r\n");
    timed(stream.write_all(req.as_bytes()), IO_TIMEOUT).await?;
    let mut sent: u64 = 0;
    let mut buf = vec![0u8; CHUNK];
    while sent < size {
        if cancel.is_cancelled() {
            return Err(CANCELLED.into());
        }
        let want = (size - sent).min(CHUNK as u64) as usize;
        let n = timed(file.read(&mut buf[..want]), IO_TIMEOUT).await?;
        if n == 0 {
            return Err("Plik zmienił się w trakcie wysyłania".into());
        }
        timed(stream.write_all(&buf[..n]), IO_TIMEOUT).await?;
        sent += n as u64;
        progress(sent);
    }
    timed(stream.flush(), IO_TIMEOUT).await?;
    let mut r = BufReader::new(stream);
    let head = read_head(&mut r).await?;
    if (200..300).contains(&head.status) {
        Ok(())
    } else {
        Err(status_error(head.status))
    }
}

/// Wynik pobrania.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fetched {
    pub size: u64,
    /// `Content-Type` z odpowiedzi (tylko podpowiedź – obrazki rozpoznaje się po treści).
    pub content_type: Option<String>,
    /// Adres po przekierowaniach.
    pub url: String,
}

async fn get_into(
    url: &str,
    max: u64,
    opts: &Options,
    cancel: &Cancel,
    sink: &mut (dyn FnMut(&[u8]) -> Result<(), String> + Send),
) -> Result<Fetched, String> {
    let mut url = Url::parse(url)?;
    for _ in 0..=MAX_REDIRECTS {
        let mut stream = open(&url, opts).await?;
        let req = format!(
            "GET {} HTTP/1.1\r\nHost: {}\r\nUser-Agent: Hejka IM\r\nAccept-Encoding: identity\r\nConnection: close\r\n\r\n",
            url.target,
            url.host_header()
        );
        timed(stream.write_all(req.as_bytes()), IO_TIMEOUT).await?;
        let mut r = BufReader::new(stream);
        let head = read_head(&mut r).await?;
        if matches!(head.status, 301 | 302 | 303 | 307 | 308) {
            if opts.no_redirects {
                return Err(format!(
                    "Serwer przekierowuje pod inny adres (HTTP {}) – niedozwolone",
                    head.status
                ));
            }
            let loc = head.get("location").ok_or("Przekierowanie bez adresu")?;
            let next = if loc.starts_with('/') {
                Url {
                    target: loc.to_owned(),
                    ..url.clone()
                }
            } else {
                Url::parse(loc)?
            };
            if url.https && !next.https {
                return Err("Przekierowanie z https na http – odrzucone".into());
            }
            url = next;
            continue;
        }
        if !(200..300).contains(&head.status) {
            return Err(status_error(head.status));
        }
        let size = read_body(&mut r, &head, max, cancel, sink).await?;
        return Ok(Fetched {
            size,
            content_type: head
                .get("content-type")
                .map(|v| v.chars().take(255).collect()),
            url: url.to_string(),
        });
    }
    Err("Za dużo przekierowań".into())
}

/// Pobiera do pamięci (podgląd obrazka) – najwyżej `max` bajtów.
pub async fn fetch(url: &str, max: usize, opts: &Options) -> Result<(Vec<u8>, Fetched), String> {
    let mut data = Vec::new();
    let mut sink = |b: &[u8]| {
        data.extend_from_slice(b);
        Ok(())
    };
    let f = get_into(url, max as u64, opts, &Cancel::default(), &mut sink).await?;
    Ok((data, f))
}

/// Typ treści żądania `POST`: `typ/podtyp` z dozwolonych znaków, opcjonalnie `; charset=…`;
/// bez znaków sterujących (nie da się nim dopisać nagłówka).
pub fn content_type_ok(t: &str) -> bool {
    let token = |s: &str| {
        !s.is_empty()
            && s.len() <= 64
            && s.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"!#$&-^_.+".contains(&b))
    };
    let (mime, param) = match t.split_once(';') {
        Some((m, p)) => (m.trim(), Some(p.trim())),
        None => (t.trim(), None),
    };
    let mime_ok = mime
        .split_once('/')
        .is_some_and(|(a, b)| token(a) && token(b));
    let param_ok = param.is_none_or(|p| {
        p.split_once('=')
            .is_some_and(|(k, v)| k.trim().eq_ignore_ascii_case("charset") && token(v.trim()))
    });
    t.len() <= 128 && mime_ok && param_ok
}

/// Wysyła `body` żądaniem `POST` (typ treści `content_type`, sprawdzany: [`content_type_ok`]) i
/// zwraca odpowiedź – najwyżej `max` bajtów. Bez przekierowań (treść nie idzie pod inny adres);
/// kod spoza 2xx – błąd.
pub async fn post(
    url: &str,
    body: &[u8],
    content_type: &str,
    max: usize,
    opts: &Options,
) -> Result<(Vec<u8>, Fetched), String> {
    let url = Url::parse(url)?;
    if !content_type_ok(content_type) {
        return Err("Nieprawidłowy typ treści".into());
    }
    let mut stream = open(&url, opts).await?;
    let req = format!(
        "POST {} HTTP/1.1\r\nHost: {}\r\nUser-Agent: Hejka IM\r\nAccept-Encoding: identity\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        url.target,
        url.host_header(),
        body.len()
    );
    timed(stream.write_all(req.as_bytes()), IO_TIMEOUT).await?;
    timed(stream.write_all(body), IO_TIMEOUT).await?;
    timed(stream.flush(), IO_TIMEOUT).await?;
    let mut r = BufReader::new(stream);
    let head = read_head(&mut r).await?;
    if matches!(head.status, 301 | 302 | 303 | 307 | 308) {
        return Err(format!(
            "Serwer przekierowuje pod inny adres (HTTP {}) – niedozwolone",
            head.status
        ));
    }
    if !(200..300).contains(&head.status) {
        return Err(status_error(head.status));
    }
    let mut data = Vec::new();
    let mut sink = |b: &[u8]| {
        data.extend_from_slice(b);
        Ok(())
    };
    let size = read_body(&mut r, &head, max as u64, &Cancel::default(), &mut sink).await?;
    Ok((
        data,
        Fetched {
            size,
            content_type: head
                .get("content-type")
                .map(|v| v.chars().take(255).collect()),
            url: url.to_string(),
        },
    ))
}

/// Metody żądania [`request`].
pub const METHODS: [&str; 5] = ["GET", "POST", "PUT", "PATCH", "DELETE"];

/// Nazwa nagłówka HTTP (token: litery, cyfry, `-`), do 64 znaków.
fn header_name_ok(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
}

/// Wartość nagłówka bez znaków sterujących (nie da się nią dopisać nagłówka), do 4096 bajtów.
pub fn header_value_ok(value: &str) -> bool {
    value.len() <= 4096 && !value.chars().any(|c| c.is_control())
}

/// Odpowiedź [`request`]: kod, nagłówki (nazwy małymi literami) i treść.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Response {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub data: Vec<u8>,
}

/// Żądanie `method` ([`METHODS`]) z nagłówkami `headers` (nazwy i wartości sprawdzane; `Host`,
/// `Content-Length`, `Connection`, `Transfer-Encoding` ustawia ta funkcja – podane są błędem)
/// i treścią `body` (dla `GET` – pusta). Odpowiedź z każdym kodem (także 3xx – bez przekierowań
/// i 4xx/5xx – wywołujący sam ocenia), treść do `max` bajtów. Błąd – tylko połączenie, limit
/// albo zła odpowiedź.
pub async fn request(
    method: &str,
    url: &str,
    headers: &[(String, String)],
    body: &[u8],
    max: usize,
    opts: &Options,
) -> Result<Response, String> {
    if !METHODS.contains(&method) {
        return Err("Nieobsługiwana metoda żądania".into());
    }
    let url = Url::parse(url)?;
    // Własny User-Agent wywołującego (wtyczka sieci – usługa, która sprawdza klienta, np. Dysk GG)
    // zastępuje domyślny; wartość sprawdza pętla niżej.
    let agent = headers
        .iter()
        .find(|(n, _)| n.eq_ignore_ascii_case("user-agent"))
        .map_or("Hejka IM", |(_, v)| v.as_str());
    let agent = if header_value_ok(agent) {
        agent
    } else {
        "Hejka IM"
    };
    let mut req = format!(
        "{method} {} HTTP/1.1\r\nHost: {}\r\nUser-Agent: {agent}\r\nAccept-Encoding: identity\r\nConnection: close\r\n",
        url.target,
        url.host_header()
    );
    for (n, v) in headers {
        let lower = n.to_ascii_lowercase();
        if lower == "user-agent" {
            if !header_value_ok(v) {
                return Err("Niedozwolony nagłówek żądania „User-Agent”".into());
            }
            continue;
        }
        if !header_name_ok(n)
            || !header_value_ok(v)
            || matches!(
                lower.as_str(),
                "host" | "content-length" | "connection" | "transfer-encoding" | "accept-encoding"
            )
        {
            return Err(format!(
                "Niedozwolony nagłówek żądania „{}”",
                n.chars().take(64).collect::<String>()
            ));
        }
        req.push_str(&format!("{n}: {v}\r\n"));
    }
    if method != "GET" || !body.is_empty() {
        req.push_str(&format!("Content-Length: {}\r\n", body.len()));
    }
    req.push_str("\r\n");
    let mut stream = open(&url, opts).await?;
    timed(stream.write_all(req.as_bytes()), IO_TIMEOUT).await?;
    for part in body.chunks(CHUNK) {
        timed(stream.write_all(part), IO_TIMEOUT).await?;
    }
    timed(stream.flush(), IO_TIMEOUT).await?;
    let mut r = BufReader::new(stream);
    let head = read_head(&mut r).await?;
    let mut data = Vec::new();
    // Bez treści: 1xx, 204, 304 (inaczej czekalibyśmy na zamknięcie połączenia).
    if !(head.status < 200 || head.status == 204 || head.status == 304) {
        let mut sink = |b: &[u8]| {
            data.extend_from_slice(b);
            Ok(())
        };
        read_body(&mut r, &head, max as u64, &Cancel::default(), &mut sink).await?;
    }
    Ok(Response {
        status: head.status,
        headers: head.headers,
        data,
    })
}

/// Pobiera do pliku `dest`: najpierw `dest.part`, po całości – zmiana nazwy (bez połówek plików).
pub async fn download(
    url: &str,
    dest: &Path,
    max: u64,
    opts: &Options,
    cancel: &Cancel,
    progress: &(dyn Fn(u64) + Send + Sync),
) -> Result<Fetched, String> {
    use std::io::Write;
    let part = dest.with_file_name(format!(
        "{}.part",
        dest.file_name().and_then(|n| n.to_str()).unwrap_or("plik")
    ));
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&part)
        .map_err(|e| format!("Nie można utworzyć pliku: {e}"))?;
    let mut got = 0u64;
    let result = {
        let mut sink = |b: &[u8]| {
            file.write_all(b).map_err(|e| format!("Błąd zapisu: {e}"))?;
            got += b.len() as u64;
            progress(got);
            Ok(())
        };
        get_into(url, max, opts, cancel, &mut sink).await
    };
    let result = result.and_then(|f| {
        file.sync_all().map_err(|e| format!("Błąd zapisu: {e}"))?;
        drop(file);
        if dest.exists() {
            return Err("Plik o tej nazwie już istnieje".into());
        }
        std::fs::rename(&part, dest).map_err(|e| format!("Błąd zapisu: {e}"))?;
        Ok(f)
    });
    if result.is_err() {
        let _ = std::fs::remove_file(&part);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::net::TcpListener;

    #[test]
    fn https_offers_alpn_http11() {
        // Bez certyfikatów systemu (rzadkie środowisko testowe) nie ma czego sprawdzać.
        if let Ok(c) = tls_config() {
            assert_eq!(c.alpn_protocols, vec![b"http/1.1".to_vec()]);
        }
    }

    #[test]
    fn urls_are_parsed_strictly() {
        let u = Url::parse("https://Upload.Example.org/a/b%20c.png?x=1#frag").unwrap();
        assert_eq!(
            u,
            Url {
                https: true,
                host: "upload.example.org".into(),
                port: 443,
                target: "/a/b%20c.png?x=1".into()
            }
        );
        assert_eq!(u.file_name(), "b c.png");
        assert_eq!(u.to_string(), "https://upload.example.org/a/b%20c.png?x=1");
        let u = Url::parse("http://[::1]:8080").unwrap();
        assert_eq!(
            (u.host.as_str(), u.port, u.target.as_str()),
            ("::1", 8080, "/")
        );
        assert_eq!(u.to_string(), "http://[::1]:8080/");
        for bad in [
            "ftp://example.org/",
            "file:///etc/passwd",
            "javascript:alert(1)",
            "https://user:pass@example.org/",
            "https://exa mple.org/",
            "https://example.org:0/",
            "https://example.org:99999/",
            "https://exa_mple.org/",
            "https:///x",
            "https://example.org/\r\nX: y",
        ] {
            assert!(Url::parse(bad).is_err(), "{bad}");
        }
        assert!(Url::parse(&format!("https://e.org/{}", "a".repeat(MAX_URL))).is_err());
        assert_eq!(percent_decode("%zz%4"), "%zz%4");
    }

    #[test]
    fn local_addresses_are_recognised() {
        for ip in [
            "127.0.0.1",
            "10.1.2.3",
            "192.168.0.1",
            "172.16.0.1",
            "169.254.1.1",
            "0.0.0.0",
            "100.64.0.1",
            "::1",
            "fd00::1",
            "fe80::1",
            "::ffff:127.0.0.1",
        ] {
            assert!(is_local(ip.parse().unwrap()), "{ip}");
        }
        for ip in ["93.184.216.34", "2a00:1450:4001:80b::200e"] {
            assert!(!is_local(ip.parse().unwrap()), "{ip}");
        }
    }

    #[test]
    fn only_slot_headers_pass() {
        assert!(header_allowed("Authorization", "Basic abc"));
        assert!(header_allowed("cookie", "a=b"));
        assert!(!header_allowed("Host", "evil"));
        assert!(!header_allowed("Authorization", "a\r\nX-Evil: 1"));
    }

    /// Serwer jednego żądania: zwraca otrzymane żądanie i odsyła `reply`.
    async fn server(reply: Vec<u8>) -> (String, tokio::task::JoinHandle<Vec<u8>>) {
        let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = l.local_addr().unwrap();
        let h = tokio::spawn(async move {
            let (mut s, _) = l.accept().await.unwrap();
            let mut req = Vec::new();
            let mut buf = [0u8; 4096];
            // Czytamy nagłówki i treść o długości z Content-Length.
            loop {
                let n = s.read(&mut buf).await.unwrap();
                req.extend_from_slice(&buf[..n]);
                if let Some(end) = req.windows(4).position(|w| w == b"\r\n\r\n") {
                    let head = String::from_utf8_lossy(&req[..end]).to_ascii_lowercase();
                    let len = head
                        .lines()
                        .find_map(|l| l.strip_prefix("content-length: "))
                        .and_then(|v| v.trim().parse::<usize>().ok())
                        .unwrap_or(0);
                    if req.len() >= end + 4 + len {
                        break;
                    }
                }
                if n == 0 {
                    break;
                }
            }
            s.write_all(&reply).await.unwrap();
            s.shutdown().await.ok();
            req
        });
        (format!("http://{addr}"), h)
    }

    fn local() -> Options {
        Options {
            proxy: None,
            allow_local: true,
            no_redirects: false,
            connect_to: None,
        }
    }

    #[tokio::test]
    async fn put_sends_file_and_slot_headers() {
        let dir = std::env::temp_dir().join(format!("hejka-http-put-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("a.txt");
        std::fs::write(&path, b"zawartosc").unwrap();
        let (base, h) = server(b"HTTP/1.1 201 Created\r\nContent-Length: 0\r\n\r\n".to_vec()).await;
        let seen = std::sync::Mutex::new(0u64);
        put_file(
            &format!("{base}/up/a.txt"),
            &[
                ("Authorization".into(), "Bearer x".into()),
                ("X-Evil".into(), "1".into()),
            ],
            &path,
            9,
            "text/plain",
            &local(),
            &Cancel::default(),
            &|n| *seen.lock().unwrap() = n,
        )
        .await
        .unwrap();
        let req = String::from_utf8(h.await.unwrap()).unwrap();
        assert!(req.starts_with("PUT /up/a.txt HTTP/1.1\r\n"));
        assert!(req.contains("Authorization: Bearer x\r\n"));
        assert!(!req.contains("X-Evil"));
        assert!(req.contains("Content-Length: 9\r\n"));
        assert!(req.ends_with("\r\n\r\nzawartosc"));
        assert_eq!(*seen.lock().unwrap(), 9);
        // Odmowa serwera to błąd z kodem.
        let (base, _h) = server(b"HTTP/1.1 413 Too Large\r\n\r\n".to_vec()).await;
        let e = put_file(
            &base,
            &[],
            &path,
            9,
            "text/plain",
            &local(),
            &Cancel::default(),
            &|_| {},
        )
        .await
        .unwrap_err();
        assert!(e.contains("413"));
        // Bez zgody na adresy lokalne – odmowa przed połączeniem.
        let e = put_file(
            &base,
            &[],
            &path,
            9,
            "",
            &Options::default(),
            &Cancel::default(),
            &|_| {},
        )
        .await
        .unwrap_err();
        assert!(e.contains("http") || e.contains("lokalnej"), "{e}");
    }

    #[tokio::test]
    async fn post_sends_body_and_refuses_redirects() {
        let (base, h) = server(
            b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 2\r\n\r\n{}"
                .to_vec(),
        )
        .await;
        let (data, f) = post(
            &format!("{base}/api?x=1"),
            b"a=1&b=2",
            "application/x-www-form-urlencoded; charset=utf-8",
            100,
            &local(),
        )
        .await
        .unwrap();
        assert_eq!(data, b"{}");
        assert_eq!(f.content_type.as_deref(), Some("application/json"));
        let req = String::from_utf8(h.await.unwrap()).unwrap();
        assert!(req.starts_with("POST /api?x=1 HTTP/1.1\r\n"), "{req}");
        assert!(req.contains("Content-Length: 7\r\n"));
        assert!(req.ends_with("\r\n\r\na=1&b=2"));
        let (base, _h) = server(b"HTTP/1.1 302 Found\r\nLocation: /x\r\n\r\n".to_vec()).await;
        let e = post(&base, b"", "text/plain", 100, &local())
            .await
            .unwrap_err();
        assert!(e.contains("przekierowuje"), "{e}");
        let (base, _h) = server(b"HTTP/1.1 500 Oops\r\n\r\n".to_vec()).await;
        assert!(
            post(&base, b"", "text/plain", 100, &local())
                .await
                .unwrap_err()
                .contains("500")
        );
        let e = post(&base, b"", "text/plain\r\nX-Evil: 1", 100, &local())
            .await
            .unwrap_err();
        assert!(e.contains("typ treści"));
    }

    #[tokio::test]
    async fn request_sends_method_headers_and_returns_any_status() {
        let (base, h) = server(
            b"HTTP/1.1 403 Forbidden\r\nX-Gged-Target-Path: /a\r\nContent-Length: 4\r\n\r\nnope"
                .to_vec(),
        )
        .await;
        let r = request(
            "PUT",
            &format!("{base}/me/x"),
            &[
                ("Authorization".into(), "IMToken t".into()),
                ("User-Agent".into(), "Klient/1.0 (Linux)".into()),
            ],
            b"abc",
            100,
            &local(),
        )
        .await
        .unwrap();
        assert_eq!(r.status, 403);
        assert_eq!(r.data, b"nope");
        assert!(
            r.headers
                .contains(&("x-gged-target-path".into(), "/a".into()))
        );
        let req = String::from_utf8(h.await.unwrap()).unwrap();
        assert!(req.starts_with("PUT /me/x HTTP/1.1\r\n"), "{req}");
        assert!(req.contains("Authorization: IMToken t\r\n"));
        // Własny User-Agent zastępuje domyślny (jeden nagłówek).
        assert!(req.contains("User-Agent: Klient/1.0 (Linux)\r\n"), "{req}");
        assert_eq!(req.matches("User-Agent:").count(), 1, "{req}");
        assert!(req.contains("Content-Length: 3\r\n"));
        assert!(req.ends_with("\r\n\r\nabc"));
        // Przekierowanie nie jest wykonywane – wywołujący dostaje kod.
        let (base, _h) = server(b"HTTP/1.1 302 Found\r\nLocation: /x\r\n\r\n".to_vec()).await;
        let r = request("DELETE", &base, &[], b"", 100, &local())
            .await
            .unwrap();
        assert_eq!(r.status, 302);
        for bad in [
            ("Host", "evil"),
            ("Content-Length", "1"),
            ("X-A", "1\r\nX-Evil: 1"),
            ("X A", "1"),
            ("User-Agent", "a\r\nX-Evil: 1"),
        ] {
            let e = request(
                "GET",
                &base,
                &[(bad.0.into(), bad.1.into())],
                b"",
                100,
                &local(),
            )
            .await
            .unwrap_err();
            assert!(e.contains("nagłówek"), "{e}");
        }
        assert!(
            request("PATCH", &base, &[], b"", 100, &local())
                .await
                .is_err()
        );
        // Adres testowy zamiast hosta z adresu: nagłówek Host bez zmian.
        let (base, h) = server(b"HTTP/1.1 204 No Content\r\n\r\n".to_vec()).await;
        let addr: SocketAddr = base.trim_start_matches("http://").parse().unwrap();
        let opts = Options {
            connect_to: Some(addr),
            ..Options::default()
        };
        let r = request("GET", "https://api.example.com/q", &[], b"", 100, &opts)
            .await
            .unwrap();
        assert_eq!(r.status, 204);
        let req = String::from_utf8(h.await.unwrap()).unwrap();
        assert!(req.contains("Host: api.example.com\r\n"), "{req}");
    }

    #[test]
    fn content_types() {
        assert!(content_type_ok("application/json"));
        assert!(content_type_ok("text/plain; charset=UTF-8"));
        assert!(content_type_ok("application/vnd.api+json"));
        assert!(!content_type_ok("text"));
        assert!(!content_type_ok("text/plain; boundary=x"));
        assert!(!content_type_ok("text/plain\r\nHost: x"));
        assert!(!content_type_ok("text /plain"));
        assert!(!content_type_ok(""));
    }

    #[tokio::test]
    async fn get_reads_length_chunked_and_limits() {
        let (base, _h) = server(
            b"HTTP/1.1 200 OK\r\nContent-Type: image/png\r\nContent-Length: 4\r\n\r\nabcdXYZ"
                .to_vec(),
        )
        .await;
        let (data, f) = fetch(&base, 100, &local()).await.unwrap();
        assert_eq!(data, b"abcd");
        assert_eq!(f.content_type.as_deref(), Some("image/png"));

        let (base, _h) = server(
            b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n3\r\nabc\r\n2;x\r\nde\r\n0\r\n\r\n".to_vec(),
        )
        .await;
        assert_eq!(fetch(&base, 100, &local()).await.unwrap().0, b"abcde");

        let (base, _h) = server(b"HTTP/1.1 200 OK\r\nContent-Length: 1000\r\n\r\n".to_vec()).await;
        assert!(
            fetch(&base, 100, &local())
                .await
                .unwrap_err()
                .contains("limit")
        );

        let (base, _h) = server(b"HTTP/1.1 200 OK\r\n\r\n0123456789".to_vec()).await;
        assert!(
            fetch(&base, 5, &local())
                .await
                .unwrap_err()
                .contains("limit")
        );

        let (base, _h) = server(b"HTTP/1.1 404 Not Found\r\n\r\n".to_vec()).await;
        assert!(fetch(&base, 5, &local()).await.unwrap_err().contains("404"));

        let (base, _h) = server(b"nie http\r\n\r\n".to_vec()).await;
        assert!(fetch(&base, 5, &local()).await.is_err());

        let (base, _h) = server(vec![b'a'; MAX_HEAD + 10]).await;
        assert!(fetch(&base, 5, &local()).await.is_err());
    }

    #[tokio::test]
    async fn redirects_are_followed_and_local_targets_blocked() {
        let (target, _h1) =
            server(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok".to_vec()).await;
        let (base, _h2) =
            server(format!("HTTP/1.1 302 Found\r\nLocation: {target}/x\r\n\r\n").into_bytes())
                .await;
        let (data, f) = fetch(&base, 10, &local()).await.unwrap();
        assert_eq!(data, b"ok");
        assert!(f.url.ends_with("/x"));
        // Wtyczka: przekierowanie to błąd (host sprawdzony przed pobraniem).
        let (base, _h3) =
            server(format!("HTTP/1.1 302 Found\r\nLocation: {target}/x\r\n\r\n").into_bytes())
                .await;
        let strict = Options {
            no_redirects: true,
            connect_to: None,
            ..local()
        };
        assert!(
            fetch(&base, 10, &strict)
                .await
                .unwrap_err()
                .contains("przekierowuje")
        );
        // Odnośnik od rozmówcy do sieci lokalnej – bez połączenia.
        assert!(
            fetch("http://127.0.0.1:1/", 10, &Options::default())
                .await
                .unwrap_err()
                .contains("lokalnej")
        );
    }

    #[tokio::test]
    async fn download_writes_whole_files_only() {
        let dir = std::env::temp_dir().join(format!("hejka-http-dl-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let dest = dir.join("plik.bin");
        let (base, _h) =
            server(b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\n\r\nhejka".to_vec()).await;
        let f = download(&base, &dest, 100, &local(), &Cancel::default(), &|_| {})
            .await
            .unwrap();
        assert_eq!(f.size, 5);
        assert_eq!(std::fs::read(&dest).unwrap(), b"hejka");
        // Przerwane w połowie – bez pliku docelowego i bez `.part`.
        let dest2 = dir.join("polowa.bin");
        let (base, _h) = server(b"HTTP/1.1 200 OK\r\nContent-Length: 50\r\n\r\nhej".to_vec()).await;
        assert!(
            download(&base, &dest2, 100, &local(), &Cancel::default(), &|_| {})
                .await
                .is_err()
        );
        assert!(!dest2.exists());
        assert!(!dir.join("polowa.bin.part").exists());
        // Przerwanie przez użytkownika.
        let c = Cancel::default();
        c.cancel();
        let (base, _h) =
            server(b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\n\r\nhejka".to_vec()).await;
        assert_eq!(
            download(&base, &dir.join("c.bin"), 100, &local(), &c, &|_| {})
                .await
                .unwrap_err(),
            CANCELLED
        );
    }
}
