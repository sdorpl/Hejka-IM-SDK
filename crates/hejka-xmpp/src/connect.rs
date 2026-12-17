//! Nawiązywanie połączenia i ponawianie z informacją o przyczynie.
//!
//! `StanzaStream` z `tokio-xmpp` przy każdej utracie połączenia woła „łącznik”. Domyślny łącznik
//! ponawia w nieskończoność i tylko zapisuje błąd w logu. Ten zgłasza każdą próbę do sesji
//! ([`Status`]), czeka coraz dłużej (1 s … 60 s), ogranicza czas jednej próby, a po odrzuceniu
//! hasła przestaje próbować – porzucenie kanału `slot` kończy strumień.

use std::borrow::Cow;
use std::time::Duration;

use futures::FutureExt;
use futures::future::BoxFuture;
use sasl::common::Credentials;
use std::collections::HashSet;
use std::sync::{Arc, Mutex};
use tokio::sync::{mpsc, oneshot};

use tokio_xmpp::connect::{DnsConfig, ServerConnector};
use tokio_xmpp::error::Error as XError;
use tokio_xmpp::jid::{BareJid, Jid};
use tokio_xmpp::parsers::ns;
use tokio_xmpp::stanzastream::{Connection, StanzaStream};
use tokio_xmpp::xmlstream::{StreamHeader, Timeouts};

use crate::tap::TapShared;
use crate::transport::{CertInfo, PlainServerConnector, TlsServerConnector};
use crate::{Config, ConfigError, Security, Server};

/// Najdłuższa jedna próba (DNS, TCP, TLS, logowanie).
pub(crate) const ATTEMPT_TIMEOUT: Duration = Duration::from_secs(30);
const FIRST_DELAY: Duration = Duration::from_secs(1);
const MAX_DELAY: Duration = Duration::from_secs(60);
/// Długość kolejek strumienia (stanzy przychodzące i wychodzące).
const QUEUE_DEPTH: usize = 64;
/// Cisza na łączu, po której `tokio-xmpp` sprawdza połączenie: prośbą o potwierdzenie
/// (Stream Management, XEP-0198) albo pingiem (XEP-0199). Domyślne 5 min biblioteki to za długo
/// – zerwane łącze telefonu wychodziło na jaw po 10 min.
pub(crate) const KEEPALIVE: Duration = Duration::from_secs(90);
/// Czas na odpowiedź na to sprawdzenie; po nim połączenie uznajemy za zerwane i łączymy od nowa.
pub(crate) const KEEPALIVE_ANSWER: Duration = Duration::from_secs(30);

/// Wynik próby połączenia – dla sesji.
#[derive(Debug)]
pub(crate) enum Status {
    Connecting,
    Retrying {
        reason: String,
        retry_in: Duration,
    },
    AuthFailed(String),
    Untrusted(Box<CertInfo>),
    /// Serwer zakończył połączenie, bo inne połączenie konta użyło tego samego zasobu; tekst
    /// serwera z błędu (może być pusty).
    Conflict(String),
}

/// Strumień połączenia i kanał stanu prób.
pub(crate) struct Link {
    pub stream: StanzaStream,
    pub status: mpsc::UnboundedReceiver<Status>,
    /// Podsłuch strumienia: CSI (XEP-0352) i konflikt zasobów.
    pub tap: Arc<TapShared>,
}

/// Instaluje dostawcę kryptografii rustls (ring). Wielokrotne wywołanie jest nieszkodliwe.
/// Jawnie, bo samoczynny wybór w rustls kończy się paniką, gdy w drzewie zależności pojawi się
/// drugi dostawca. `ring` nie ma algorytmów postkwantowych (stąd ostrzeżenie), ale nie wymaga
/// cmake/nasm jak `aws-lc-rs` – ważne przy budowie na Windows i Androida.
#[allow(deprecated)]
pub(crate) fn install_crypto_provider() {
    let _ = tokio_xmpp::rustls::crypto::ring::default_provider().install_default();
}

/// Tworzy strumień stanz z własnym łącznikiem dla danej konfiguracji (po walidacji).
pub(crate) fn stanza_stream(cfg: &Config) -> Result<Link, ConfigError> {
    let bare: BareJid = cfg
        .jid
        .parse()
        .map_err(|e| ConfigError(format!("Nieprawidłowy identyfikator: {e}")))?;
    let full = bare
        .with_resource_str(&cfg.resource)
        .map_err(|e| ConfigError(format!("Nieprawidłowy zasób: {e}")))?;
    let keepalive = cfg.network.keepalive.unwrap_or(KEEPALIVE);
    let timeouts = Timeouts {
        read_timeout: keepalive,
        response_timeout: KEEPALIVE_ANSWER.min(keepalive),
    };
    let tap = Arc::new(TapShared::default());
    let password = cfg.password.expose().to_owned();
    let (tx, rx) = mpsc::unbounded_channel();
    let jid = Jid::from(full);
    let untrusted: Arc<Mutex<Option<CertInfo>>> = Arc::default();
    let tls = |direct: bool| tls_connector(cfg, direct, &untrusted, &tap);
    let stream = match cfg.security {
        Security::StartTls => StanzaStream::new(
            reconnector(
                tls(false),
                jid,
                password,
                timeouts,
                tx,
                untrusted.clone(),
                tap.clone(),
            ),
            QUEUE_DEPTH,
        ),
        Security::DirectTls => StanzaStream::new(
            reconnector(
                tls(true),
                jid,
                password,
                timeouts,
                tx,
                untrusted.clone(),
                tap.clone(),
            ),
            QUEUE_DEPTH,
        ),
        // Tylko serwer na tym komputerze – bez pośrednika; `localhost` jako adres – bez resolvera (na Androidzie może być jeszcze niedostępny).
        Security::PlainLocal => {
            let c = plain_connector(cfg, &tap);
            StanzaStream::new(
                reconnector(
                    c,
                    jid,
                    password,
                    timeouts,
                    tx,
                    untrusted.clone(),
                    tap.clone(),
                ),
                QUEUE_DEPTH,
            )
        }
    };
    Ok(Link {
        stream,
        status: rx,
        tap,
    })
}

fn dns_of(cfg: &Config, srv_xmpps: bool) -> DnsConfig {
    let domain = cfg.jid.rsplit('@').next().unwrap_or_default();
    match &cfg.server {
        Server::Auto if srv_xmpps => DnsConfig::srv_xmpps(domain),
        Server::Auto => DnsConfig::srv_default_client(domain),
        Server::Host { host, port } => DnsConfig::no_srv(host, *port),
    }
}

/// Łącznik TLS konfiguracji `cfg` (po walidacji): STARTTLS albo od razu TLS (`direct`).
fn tls_connector(
    cfg: &Config,
    direct: bool,
    untrusted: &Arc<Mutex<Option<CertInfo>>>,
    tap: &Arc<TapShared>,
) -> TlsServerConnector {
    let domain = cfg.jid.rsplit('@').next().unwrap_or_default().to_owned();
    let target = match &cfg.server {
        Server::Host { host, port } => (host.clone(), *port),
        Server::Auto => (domain, if direct { 5223 } else { crate::DEFAULT_PORT }),
    };
    TlsServerConnector {
        dns: dns_of(cfg, direct),
        target,
        direct,
        proxy: cfg.network.proxy.clone(),
        trusted: Arc::new(
            cfg.network
                .trusted_certs
                .iter()
                .cloned()
                .collect::<HashSet<_>>(),
        ),
        untrusted: untrusted.clone(),
        tap: tap.clone(),
    }
}

/// Łącznik bez szyfrowania (tylko serwer na tym komputerze); `localhost` jako adres – bez
/// resolvera (na Androidzie może być jeszcze niedostępny).
fn plain_connector(cfg: &Config, tap: &Arc<TapShared>) -> PlainServerConnector {
    PlainServerConnector {
        dns: match &cfg.server {
            Server::Host { host, port } if host == "localhost" => {
                DnsConfig::addr(&format!("127.0.0.1:{port}"))
            }
            _ => dns_of(cfg, false),
        },
        tap: tap.clone(),
    }
}

/// Strumień bez logowania (rejestracja konta): elementy jako drzewa XML.
pub(crate) type RawStream = tokio_xmpp::xmlstream::XmlStream<
    Box<dyn tokio_xmpp::connect::AsyncReadAndWrite + Send + 'static>,
    tokio_xmpp::minidom::Element,
>;

async fn open_with<C: ServerConnector>(
    c: C,
    jid: &Jid,
    timeouts: Timeouts,
) -> Result<
    (
        tokio_xmpp::parsers::stream_features::StreamFeatures,
        RawStream,
    ),
    XError,
> {
    let (stream, _) = c.connect(jid, ns::JABBER_CLIENT, timeouts).await?;
    let (features, stream) = stream.recv_features().await?;
    Ok((features, stream.box_stream()))
}

/// Otwiera szyfrowany strumień do serwera konfiguracji `cfg` (po walidacji) bez logowania –
/// do rejestracji nowego konta. Błąd – tekst dla użytkownika.
pub(crate) async fn open_unauthenticated(
    cfg: &Config,
    timeouts: Timeouts,
) -> Result<
    (
        tokio_xmpp::parsers::stream_features::StreamFeatures,
        RawStream,
    ),
    String,
> {
    let jid: Jid = cfg
        .jid
        .parse::<BareJid>()
        .map_err(|e| format!("Nieprawidłowy serwer: {e}"))?
        .into();
    let untrusted: Arc<Mutex<Option<CertInfo>>> = Arc::default();
    let tap = Arc::new(TapShared::default());
    let attempt = async {
        match cfg.security {
            Security::StartTls => {
                open_with(tls_connector(cfg, false, &untrusted, &tap), &jid, timeouts).await
            }
            Security::DirectTls => {
                open_with(tls_connector(cfg, true, &untrusted, &tap), &jid, timeouts).await
            }
            Security::PlainLocal => open_with(plain_connector(cfg, &tap), &jid, timeouts).await,
        }
    };
    match tokio::time::timeout(ATTEMPT_TIMEOUT, attempt).await {
        Ok(Ok(x)) => Ok(x),
        Ok(Err(e)) => {
            let cert = untrusted.lock().unwrap_or_else(|p| p.into_inner()).take();
            Err(match cert {
                Some(c) => format!(
                    "Certyfikat serwera nie jest zaufany ({}). Odcisk SHA-256: {}",
                    c.reason, c.sha256
                ),
                None => format!("Nie udało się połączyć z serwerem: {}", describe(&e)),
            })
        }
        Err(_) => Err("Nie udało się połączyć z serwerem: brak odpowiedzi".into()),
    }
}

type Reconnector = Box<dyn FnMut(Option<String>, oneshot::Sender<Connection>) + Send + 'static>;

fn reconnector<C: ServerConnector>(
    connector: C,
    jid: Jid,
    password: String,
    timeouts: Timeouts,
    status: mpsc::UnboundedSender<Status>,
    untrusted: Arc<Mutex<Option<CertInfo>>>,
    tap: Arc<TapShared>,
) -> Reconnector {
    Box::new(move |_location, slot| {
        let (connector, jid, password, status, untrusted) = (
            connector.clone(),
            jid.clone(),
            password.clone(),
            status.clone(),
            untrusted.clone(),
        );
        // Konflikt zasobów: ponowne połączenie wyrzuciłoby tamto połączenie, a ono nas – bez
        // końca. Jak AQQ: konto rozłączone, koniec prób (`slot` porzucony kończy strumień).
        if let Some(text) = tap.take_conflict() {
            let _ = status.send(Status::Conflict(text));
            return;
        }
        tokio::spawn(async move {
            let mut delay = FIRST_DELAY;
            loop {
                if status.send(Status::Connecting).is_err() {
                    return; // sesja zakończona
                }
                let attempt = guarded(login(
                    connector.clone(),
                    jid.clone(),
                    password.clone(),
                    timeouts,
                ));
                let reason = match tokio::time::timeout(ATTEMPT_TIMEOUT, attempt).await {
                    Err(_) => "Serwer nie odpowiedział w wyznaczonym czasie".to_owned(),
                    Ok(Err(panic)) => panic,
                    Ok(Ok(Ok(conn))) => {
                        let _ = slot.send(conn);
                        return;
                    }
                    Ok(Ok(Err(XError::Auth(e)))) => {
                        let _ = status.send(Status::AuthFailed(describe_auth(&e)));
                        return; // `slot` porzucony – strumień się kończy
                    }
                    Ok(Ok(Err(e))) => {
                        let cert = untrusted.lock().unwrap_or_else(|p| p.into_inner()).take();
                        if let Some(info) = cert {
                            let _ = status.send(Status::Untrusted(Box::new(info)));
                            return; // decyzja użytkownika – bez ponawiania
                        }
                        with_dns_hint(describe(&e), crate::dns::mode())
                    }
                };
                if slot.is_closed() {
                    return; // strumień zamknięty w czasie próby
                }
                let retry_in = delay;
                if status.send(Status::Retrying { reason, retry_in }).is_err() {
                    return;
                }
                tokio::time::sleep(delay).await;
                delay = (delay * 2).min(MAX_DELAY);
            }
        });
    })
}

/// Próba połączenia odporna na panikę w bibliotekach (DNS, TLS): panika staje się przyczyną
/// ponowienia zamiast końca zadania – porzucony `slot` zabiłby cały strumień `tokio-xmpp`
/// („Backend was unable to handle reconnect request”) bez słowa dla użytkownika.
async fn guarded<T>(attempt: BoxFuture<'static, T>) -> Result<T, String> {
    std::panic::AssertUnwindSafe(attempt)
        .catch_unwind()
        .await
        .map_err(|panic| {
            let what = panic
                .downcast_ref::<&str>()
                .map(|s| (*s).to_owned())
                .or_else(|| panic.downcast_ref::<String>().cloned())
                .unwrap_or_else(|| "nieznany".to_owned());
            format!("Błąd wewnętrzny połączenia: {what}")
        })
}

/// Połączenie, TLS i logowanie SASL – bez wiązania zasobu (robi je `StanzaStream`).
/// Odpowiednik prywatnego `client_auth` z `tokio-xmpp`.
fn login<C: ServerConnector>(
    connector: C,
    jid: Jid,
    password: String,
    timeouts: Timeouts,
) -> BoxFuture<'static, Result<Connection, XError>> {
    Box::pin(async move {
        let username = jid
            .node()
            .map(|n| n.as_str().to_owned())
            .unwrap_or_default();
        let (stream, binding) = connector.connect(&jid, ns::JABBER_CLIENT, timeouts).await?;
        let (features, stream) = stream.recv_features().await?;
        let stream = crate::sasl_login::authenticate(
            stream,
            &features.sasl_mechanisms,
            features.sasl_cb.as_ref(),
            Credentials::default()
                .with_username(username)
                .with_password(password),
            binding,
        )
        .await?;
        let header = StreamHeader {
            to: Some(Cow::Owned(jid.domain().as_str().to_owned())),
            from: None,
            id: None,
        };
        let stream = stream.send_header(header).await?;
        let (features, stream) = stream.recv_features().await?;
        Ok(Connection {
            stream: stream.box_stream(),
            features,
            identity: jid,
        })
    })
}

fn describe_auth(e: &tokio_xmpp::error::AuthError) -> String {
    use tokio_xmpp::error::AuthError;
    match e {
        AuthError::Fail(_) => "Nieprawidłowy identyfikator lub hasło".to_owned(),
        AuthError::NoMechanism => "Serwer nie oferuje obsługiwanej metody logowania".to_owned(),
        other => format!("Logowanie nie powiodło się: {other}"),
    }
}

/// Przy drodze zapasowej DNS (bez SRV) przyczyna mówi, skąd wziął się adres i co można zrobić.
fn with_dns_hint(reason: String, mode: crate::dns::Mode) -> String {
    if mode == crate::dns::Mode::System || reason.contains("SRV") {
        return reason;
    }
    format!(
        "{reason} (DNS systemu niedostępny – połączenie bez rekordów SRV; \
         adres serwera można podać w ustawieniach konta)"
    )
}

fn describe(e: &XError) -> String {
    match e {
        XError::Io(io) => match io.kind() {
            std::io::ErrorKind::ConnectionRefused => "Serwer odrzucił połączenie".to_owned(),
            std::io::ErrorKind::TimedOut => "Serwer nie odpowiada".to_owned(),
            _ => format!("Błąd połączenia: {io}"),
        },
        XError::Disconnected => "Serwer zamknął połączenie".to_owned(),
        other => format!("Błąd połączenia: {other}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fallback_reason_says_srv_was_skipped() {
        use crate::dns::Mode;
        let r = with_dns_hint("Serwer odrzucił połączenie".into(), Mode::Fallback);
        assert!(r.starts_with("Serwer odrzucił połączenie (DNS"), "{r}");
        assert_eq!(with_dns_hint("x".into(), Mode::System), "x");
        let srv = "nie znaleziono adresu a.b (bez odczytu SRV)".to_owned();
        assert_eq!(with_dns_hint(srv.clone(), Mode::Fallback), srv);
    }

    #[tokio::test]
    async fn panic_in_attempt_becomes_retry_reason() {
        let ok: BoxFuture<'static, u8> = Box::pin(async { 7 });
        assert_eq!(guarded(ok).await, Ok(7));
        let boom: BoxFuture<'static, u8> =
            Box::pin(async { panic!("android context was not initialized") });
        let reason = guarded(boom).await.unwrap_err();
        assert!(
            reason.contains("android context was not initialized"),
            "{reason}"
        );
        let owned: BoxFuture<'static, u8> = Box::pin(async { panic!("{}", String::from("x")) });
        assert!(guarded(owned).await.unwrap_err().ends_with(": x"));
    }
}
