//! Sieć lokalna wtyczki – API 3, `protocol.lan` (porty w opisie wtyczki, od programu 0.9.2).
//!
//! Dla sieci bez serwera (np. czat w sieci domowej – dodatek EmLan): gniazdo UDP z rozgłaszaniem
//! (`udp-bind`, `udp-send`, zdarzenie `udp-data`), nasłuch TCP (`tcp-listen`, zdarzenie
//! `socket-accepted`, dalej jak zwykłe gniazdo) i `socket-open` bez szyfrowania do adresu IPv4
//! sieci lokalnej. Tylko porty z opisu wtyczki; tylko adresy prywatne, łącza lokalnego,
//! pętli zwrotnej i rozgłoszeniowy – pakiety i połączenia z innych adresów program odrzuca, więc
//! wtyczka nie wyjdzie tą drogą do Internetu ani nie przyjmie z niego połączeń.

use std::collections::HashMap;
use std::net::{Ipv4Addr, SocketAddr};
use std::sync::Arc;
use std::time::Duration;

use base64::Engine;
use serde_json::{Value, json};
use tokio::net::{TcpListener, TcpStream, UdpSocket};
use tokio::sync::mpsc;
use tokio::task::JoinHandle;

use super::{B64, Session, Socket, SocketEvent, pump};

/// Numery gniazd połączeń przychodzących nadaje program od tej wartości (wtyczka – poniżej).
pub const ACCEPT_BASE: u32 = 0x8000_0000;
/// Najwięcej przyjętych połączeń naraz (poza [`super::MAX_SOCKETS`] wychodzących).
pub const MAX_ACCEPTED: usize = 8;
/// Największy pakiet UDP (IPv4).
pub const MAX_DATAGRAM: usize = 65_507;
/// Czas na połączenie z adresem w sieci lokalnej.
pub const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);

/// Adres, z którym wtyczka może rozmawiać: sieć prywatna (RFC 1918), łącze lokalne albo ten
/// komputer (dwie kopie programu na jednym komputerze, testy).
pub fn lan_addr(ip: Ipv4Addr) -> bool {
    ip.is_private() || ip.is_link_local() || ip.is_loopback()
}

/// Gniazda sieci lokalnej sesji; koniec sesji (upuszczenie) zamyka je wszystkie.
#[derive(Default)]
pub(super) struct Lan {
    udp: HashMap<u16, (Arc<UdpSocket>, JoinHandle<()>)>,
    listen: HashMap<u16, JoinHandle<()>>,
    next_accept: u32,
}

impl Lan {
    /// Gniazdo przestało działać (błąd odbioru) – można je otworzyć ponownie.
    pub(super) fn forget(&mut self, port: u16, kind: &str) {
        match kind {
            "udp" => {
                self.udp.remove(&port);
            }
            _ => {
                self.listen.remove(&port);
            }
        }
    }
}

impl Drop for Lan {
    fn drop(&mut self) {
        for (_, (_, task)) in self.udp.drain() {
            task.abort();
        }
        for (_, task) in self.listen.drain() {
            task.abort();
        }
    }
}

fn port_arg(args: &Value, key: &str) -> Result<u16, String> {
    args.get(key)
        .and_then(Value::as_u64)
        .and_then(|p| u16::try_from(p).ok())
        .filter(|p| *p != 0)
        .ok_or_else(|| format!("zły „{key}”"))
}

impl Session {
    pub(super) fn lan_enabled(&self) -> bool {
        self.v3() && !self.cfg.lan.is_empty()
    }

    /// Adres `host:port` w sieci lokalnej, z którym wtyczka może się połączyć bez szyfrowania.
    pub(super) fn lan_target(&self, host: &str, port: u16) -> Option<Ipv4Addr> {
        let ip: Ipv4Addr = host.parse().ok()?;
        (self.lan_enabled() && self.cfg.lan.contains(&port) && lan_addr(ip)).then_some(ip)
    }

    pub(super) fn lan_accepted_count(&self) -> usize {
        self.sockets.keys().filter(|id| **id >= ACCEPT_BASE).count()
    }

    fn lan_port(&self, args: &Value, key: &str) -> Result<u16, String> {
        if !self.lan_enabled() {
            return Err("wtyczka bez sieci lokalnej („protocol.lan”)".into());
        }
        let port = port_arg(args, key)?;
        if !self.cfg.lan.contains(&port) {
            return Err(format!("port {port} spoza „protocol.lan” wtyczki"));
        }
        Ok(port)
    }

    pub(super) fn lan_action(&mut self, name: &str, args: &Value) -> Result<(), String> {
        match name {
            "udp-bind" => self.udp_bind(args),
            "udp-send" => self.udp_send(args),
            _ => self.tcp_listen(args),
        }
    }

    /// `udp-bind` (`port`): gniazdo UDP na wszystkich adresach komputera, z rozgłaszaniem.
    fn udp_bind(&mut self, args: &Value) -> Result<(), String> {
        let port = self.lan_port(args, "port")?;
        if self.lan.udp.contains_key(&port) {
            return Ok(());
        }
        let bound = std::net::UdpSocket::bind((Ipv4Addr::UNSPECIFIED, port))
            .and_then(|s| {
                s.set_broadcast(true)?;
                s.set_nonblocking(true)?;
                UdpSocket::from_std(s)
            })
            .map_err(|e| e.to_string());
        let sock = match bound {
            Ok(s) => Arc::new(s),
            Err(e) => {
                // Port zajęty (np. inny program sieci lokalnej) – wtyczka dowiaduje się od razu.
                let ev = self.event(
                    "lan-error",
                    json!({ "port": port, "kind": "udp", "error": e }),
                );
                self.queue.push_back(ev);
                return Ok(());
            }
        };
        let events = self.sock_tx.clone();
        let rx = sock.clone();
        let task = tokio::spawn(async move {
            let mut buf = vec![0u8; MAX_DATAGRAM + 1];
            loop {
                match rx.recv_from(&mut buf).await {
                    Ok((n, SocketAddr::V4(from))) if lan_addr(*from.ip()) && n <= MAX_DATAGRAM => {
                        let ev = SocketEvent::Udp(port, *from.ip(), buf[..n].to_vec());
                        if events.send(ev).await.is_err() {
                            return;
                        }
                    }
                    // Spoza sieci lokalnej, IPv6 albo za duży – pomijany.
                    Ok(_) => {}
                    // Windows zgłasza ICMP „port nieosiągalny” po wysłaniu jako błąd odbioru.
                    Err(e) if e.kind() == std::io::ErrorKind::ConnectionReset => {}
                    Err(e) => {
                        let _ = events
                            .send(SocketEvent::LanFailed(port, "udp", e.to_string()))
                            .await;
                        return;
                    }
                }
            }
        });
        self.lan.udp.insert(port, (sock, task));
        Ok(())
    }

    /// `udp-send` (`port` – własne gniazdo z `udp-bind`, `to` – adres IPv4 w sieci lokalnej albo
    /// rozgłoszeniowy, `to_port` – port z `protocol.lan`, `data` – base64).
    fn udp_send(&mut self, args: &Value) -> Result<(), String> {
        let port = self.lan_port(args, "port")?;
        let to_port = self.lan_port(args, "to_port")?;
        let to: Ipv4Addr = args
            .get("to")
            .and_then(Value::as_str)
            .and_then(|t| t.parse().ok())
            .ok_or("zły „to” (adres IPv4)")?;
        if !(lan_addr(to) || to.is_broadcast()) {
            return Err(format!("{to} – adres spoza sieci lokalnej"));
        }
        let data = args
            .get("data")
            .and_then(Value::as_str)
            .and_then(|d| B64.decode(d).ok())
            .ok_or("zły „data”")?;
        if data.is_empty() || data.len() > MAX_DATAGRAM {
            return Err(format!("pakiet UDP – od 1 do {MAX_DATAGRAM} bajtów"));
        }
        let (sock, _) = self
            .lan
            .udp
            .get(&port)
            .ok_or("gniazdo UDP nie jest otwarte („udp-bind”)")?;
        // UDP nie gwarantuje doręczenia – pełny bufor systemu = pakiet utracony.
        match sock.try_send_to(&data, SocketAddr::from((to, to_port))) {
            Ok(_) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => Ok(()),
            Err(e) => Err(e.to_string()),
        }
    }

    /// `tcp-listen` (`port`): przyjmowanie połączeń z sieci lokalnej – każde jako zdarzenie
    /// `socket-accepted` z numerem gniazda nadanym przez program.
    fn tcp_listen(&mut self, args: &Value) -> Result<(), String> {
        let port = self.lan_port(args, "port")?;
        if self.lan.listen.contains_key(&port) {
            return Ok(());
        }
        let bound = std::net::TcpListener::bind((Ipv4Addr::UNSPECIFIED, port))
            .and_then(|l| {
                l.set_nonblocking(true)?;
                TcpListener::from_std(l)
            })
            .map_err(|e| e.to_string());
        let listener = match bound {
            Ok(l) => l,
            Err(e) => {
                let ev = self.event(
                    "lan-error",
                    json!({ "port": port, "kind": "tcp", "error": e }),
                );
                self.queue.push_back(ev);
                return Ok(());
            }
        };
        let events = self.sock_tx.clone();
        let task = tokio::spawn(async move {
            loop {
                match listener.accept().await {
                    Ok((stream, SocketAddr::V4(from))) if lan_addr(*from.ip()) => {
                        if events
                            .send(SocketEvent::Accepted(port, *from.ip(), stream))
                            .await
                            .is_err()
                        {
                            return;
                        }
                    }
                    // Spoza sieci lokalnej – zamykane od razu (upuszczenie).
                    Ok(_) => {}
                    // Chwilowe błędy (brak deskryptorów, zerwane przed przyjęciem) – dalej.
                    Err(_) => tokio::time::sleep(Duration::from_millis(100)).await,
                }
            }
        });
        self.lan.listen.insert(port, task);
        Ok(())
    }

    /// Przyjęte połączenie: numer gniazda i zdarzenie `socket-accepted`; ponad limit – zamykane.
    pub(super) fn lan_accepted(
        &mut self,
        port: u16,
        from: Ipv4Addr,
        stream: TcpStream,
    ) -> Option<Value> {
        if self.lan_accepted_count() >= MAX_ACCEPTED {
            return None;
        }
        let id = loop {
            let id = ACCEPT_BASE | (self.lan.next_accept & !ACCEPT_BASE);
            self.lan.next_accept = self.lan.next_accept.wrapping_add(1);
            if !self.sockets.contains_key(&id) {
                break id;
            }
        };
        let (tx, rx) = mpsc::unbounded_channel::<Vec<u8>>();
        let events = self.sock_tx.clone();
        let task = tokio::spawn(pump(id, stream, rx, events));
        self.sockets.insert(id, Socket { tx, task });
        Some(self.event(
            "socket-accepted",
            json!({ "socket": id, "from": from.to_string(), "port": port }),
        ))
    }
}
