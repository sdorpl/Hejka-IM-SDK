//! Odczyt DNS: rekordy SRV przez resolver `tokio-xmpp` (`hickory-resolver`) albo – gdy ten nie może
//! odczytać konfiguracji DNS systemu – droga zapasowa bez SRV.
//!
//! `hickory-resolver` na Androidzie pyta system o serwery DNS przez kontekst Androida
//! (`ndk-context`); bez niego biblioteka panikuje. Program ustawia ten kontekst przy starcie
//! (`app/src/platform.rs`) i zgłasza wynik tutaj ([`set_mode`]). Do tego czasu połączenie chwilę
//! czeka ([`Mode::Pending`]), a gdy ustawienie się nie uda ([`Mode::Fallback`]) – łączy się
//! z domeną konta (albo podanym serwerem) na porcie domyślnym, a nazwę zamienia na adres funkcja
//! systemu (`getaddrinfo`, w tokio `lookup_host`). Na komputerach zawsze [`Mode::System`].

use std::io;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicU8, Ordering};
use std::time::Duration;

use tokio::net::TcpStream;

/// Sposób zamiany nazw serwerów na adresy.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// Resolver `tokio-xmpp` z konfiguracją systemu – rekordy SRV (domyślnie).
    System,
    /// Konfiguracja systemu jeszcze nieustalona (Android przy starcie) – połączenie czeka
    /// do [`PENDING_WAIT`], potem idzie drogą zapasową.
    Pending,
    /// Bez SRV: nazwa → adres przez funkcję systemu, port domyślny albo podany.
    Fallback,
}

static MODE: AtomicU8 = AtomicU8::new(0);

/// Najdłuższe czekanie próby połączenia na ustalenie konfiguracji DNS.
pub const PENDING_WAIT: Duration = Duration::from_secs(5);
/// Najwięcej adresów jednej nazwy sprawdzanych w drodze zapasowej.
const MAX_ADDRS: usize = 8;
/// Najdłuższe łączenie z jednym adresem w drodze zapasowej.
const ADDR_TIMEOUT: Duration = Duration::from_secs(10);

/// Ustawia sposób odczytu DNS dla wszystkich połączeń (także trwających ponowień).
pub fn set_mode(mode: Mode) {
    let v = match mode {
        Mode::System => 0,
        Mode::Pending => 1,
        Mode::Fallback => 2,
    };
    MODE.store(v, Ordering::SeqCst);
}

/// Bieżący sposób odczytu DNS.
pub fn mode() -> Mode {
    match MODE.load(Ordering::SeqCst) {
        0 => Mode::System,
        1 => Mode::Pending,
        _ => Mode::Fallback,
    }
}

/// Sposób dla próby połączenia: przy [`Mode::Pending`] czeka (najwyżej `wait`) na rozstrzygnięcie;
/// nierozstrzygnięty – droga zapasowa.
pub(crate) async fn settled(wait: Duration) -> Mode {
    let step = Duration::from_millis(100);
    let mut waited = Duration::ZERO;
    loop {
        match mode() {
            Mode::Pending if waited < wait => {
                tokio::time::sleep(step).await;
                waited += step;
            }
            Mode::Pending => return Mode::Fallback,
            m => return m,
        }
    }
}

/// Droga zapasowa: `host:port` przez funkcję systemu, kolejno po adresach (najwyżej [`MAX_ADDRS`]).
pub(crate) async fn connect_without_srv(host: &str, port: u16) -> io::Result<TcpStream> {
    let host = host.trim_end_matches('.');
    if host.is_empty() || host.len() > 253 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "nieprawidłowa nazwa serwera",
        ));
    }
    let addrs: Vec<SocketAddr> = tokio::net::lookup_host((host, port))
        .await
        .map_err(|e| {
            io::Error::new(
                e.kind(),
                format!("nie znaleziono adresu {host} (bez odczytu SRV): {e}"),
            )
        })?
        .take(MAX_ADDRS)
        .collect();
    let mut last = io::Error::new(
        io::ErrorKind::NotFound,
        format!("brak adresów dla {host} (bez odczytu SRV)"),
    );
    for addr in addrs {
        match tokio::time::timeout(ADDR_TIMEOUT, TcpStream::connect(addr)).await {
            Ok(Ok(s)) => return Ok(s),
            Ok(Err(e)) => last = e,
            Err(_) => last = io::Error::new(io::ErrorKind::TimedOut, format!("{addr}")),
        }
    }
    Err(last)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn fallback_connects_by_name_and_rejects_bad_names() {
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = l.local_addr().unwrap().port();
        let s = connect_without_srv("127.0.0.1", port).await.unwrap();
        assert_eq!(s.peer_addr().unwrap().port(), port);
        assert!(connect_without_srv("localhost.", port).await.is_ok());
        assert_eq!(
            connect_without_srv("", port).await.unwrap_err().kind(),
            io::ErrorKind::InvalidInput
        );
        let long = "a".repeat(254);
        assert!(connect_without_srv(&long, port).await.is_err());
    }

    #[tokio::test]
    async fn pending_mode_falls_back_after_waiting() {
        // Jedyny test, który zmienia tryb globalny; inne testy łączą się z adresami IP
        // (droga zapasowa i resolver dają dla nich ten sam wynik).
        set_mode(Mode::Pending);
        assert_eq!(settled(Duration::from_millis(250)).await, Mode::Fallback);
        set_mode(Mode::Fallback);
        assert_eq!(settled(Duration::ZERO).await, Mode::Fallback);
        set_mode(Mode::System);
        assert_eq!(settled(PENDING_WAIT).await, Mode::System);
    }
}
