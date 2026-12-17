//! Rozmowy głosowe i wideo w sieci wtyczki (API 3, funkcja `calls`, od programu 0.9.4).
//! Wtyczka przenosi tylko sygnalizację – opis sesji (SDP) i kandydatów ICE – a okno rozmowy,
//! urządzenia i media prowadzi program, tak samo jak dla rozmów Jabbera (WebRTC okna rozmowy,
//! na Linuksie GStreamer).
//!
//! Program → wtyczka: `call-start` `{call, to, video}` (numer programu od 2³¹), `call-accept`,
//! `call-hangup` `{call, reject}`, `call-sdp` `{call, sdp}` (oferta po `call-proceed` albo
//! odpowiedź na ofertę rozmówcy), `call-candidate` `{call, mid, candidate}`, `call-servers`
//! `{call}` (prośba o serwery STUN/TURN – odpowiedź akcją `call-servers`; bez odpowiedzi
//! w [`SERVERS_WAIT`] program bierze pustą listę).
//! Wtyczka → program: `call-incoming` `{call, from, video}` (numer wtyczki poniżej 2³¹),
//! `call-proceed`, `call-sdp` `{call, sdp, offer}`, `call-candidate`, `call-servers`
//! `{call, servers}`, `call-ended` `{call, reason}`.
//!
//! Granica danych: akcje tylko dla rozmów tej sesji (do [`MAX_CALLS`] naraz), opis sesji do
//! [`MAX_SDP`] bajtów zaczynający się od `v=0`, bez znaków sterujących poza końcem wiersza,
//! kandydat do [`MAX_CANDIDATE`] (`candidate:…`), `mid` – krótki token, serwery – do
//! [`MAX_SERVERS`] z rodzajem, hostem i portem sprawdzonymi jak w XMPP.

use std::collections::HashMap;
use std::time::Duration;

use hejka_core::contact;
use hejka_xmpp::{Command, Event, IceServer};
use serde_json::{Value, json};
use tokio::time::Instant;

use super::{MAX_REASON, Session, str_id, u32_arg};

/// Numery rozmów nadawane przez program (wychodzące) – od 2³¹.
pub const OUT_BASE: u32 = 0x8000_0000;
/// Najwięcej rozmów sesji naraz.
pub const MAX_CALLS: usize = 4;
/// Największy opis sesji.
pub const MAX_SDP: usize = 64 * 1024;
/// Najdłuższy kandydat ICE.
pub const MAX_CANDIDATE: usize = 1024;
/// Najwięcej serwerów STUN/TURN.
pub const MAX_SERVERS: usize = 8;
/// Jak długo program czeka na serwery od wtyczki.
pub const SERVERS_WAIT: Duration = Duration::from_secs(3);

/// Rozmowa sesji: czy czeka na serwery (do kiedy).
#[derive(Default)]
pub(super) struct CallSlot {
    servers_until: Option<Instant>,
}

pub(super) type Calls = HashMap<u32, CallSlot>;

/// Opis sesji: `v=0…`, w limicie, tylko znaki drukowalne i końce wierszy.
fn sdp_ok(sdp: &str) -> bool {
    sdp.len() <= MAX_SDP
        && sdp.starts_with("v=0")
        && !sdp
            .chars()
            .any(|c| c.is_control() && c != '\r' && c != '\n')
}

/// `mid` treści: litery, cyfry i `- _ .`, do 64 znaków.
fn mid_ok(mid: &str) -> bool {
    (1..=64).contains(&mid.len())
        && mid
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
}

fn candidate_ok(c: &str) -> bool {
    c.len() <= MAX_CANDIDATE
        && (c.starts_with("candidate:") || c.starts_with("a=candidate:"))
        && !c.chars().any(char::is_control)
}

/// Serwer STUN/TURN z akcji wtyczki.
fn server_of(v: &Value) -> Option<IceServer> {
    let text = |k: &str, max: usize| -> Option<Option<String>> {
        match v.get(k) {
            None | Some(Value::Null) => Some(None),
            Some(Value::String(s)) if s.len() <= max && !s.chars().any(char::is_control) => {
                Some(Some(s.clone()))
            }
            Some(_) => None,
        }
    };
    let kind = v.get("kind").and_then(Value::as_str)?;
    if !matches!(kind, "stun" | "turn" | "turns") {
        return None;
    }
    let host = v
        .get("host")
        .and_then(Value::as_str)
        .filter(|h| {
            (1..=253).contains(&h.len())
                && h.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b':'))
        })?
        .to_ascii_lowercase();
    let port = match v.get("port") {
        None | Some(Value::Null) => None,
        Some(p) => Some(
            p.as_u64()
                .and_then(|p| u16::try_from(p).ok())
                .filter(|p| *p != 0)?,
        ),
    };
    let transport = text("transport", 3)?;
    if transport
        .as_deref()
        .is_some_and(|t| t != "udp" && t != "tcp")
    {
        return None;
    }
    Some(IceServer {
        kind: kind.to_owned(),
        host,
        port,
        transport,
        username: text("username", 256)?,
        password: text("password", 256)?,
    })
}

impl Session {
    pub(super) fn calls_on(&self) -> bool {
        self.v3() && self.has("calls")
    }

    /// Polecenia okna rozmowy dla rozmowy w sieci wtyczki → zdarzenia dla wtyczki.
    pub(super) fn call_command(&mut self, cmd: Command) -> Option<Value> {
        if !self.calls_on() {
            if let Command::CallStart { call, .. } = cmd {
                self.emit(Event::CallEnded {
                    call,
                    reason: format!("Sieć {} nie ma rozmów głosowych.", self.cfg.name),
                });
            }
            return None;
        }
        match cmd {
            Command::CallStart { call, to, video } => {
                let Some(id) = self.local(&to).map(str::to_owned) else {
                    self.emit(Event::CallEnded {
                        call,
                        reason: "Nieprawidłowy adres rozmówcy.".into(),
                    });
                    return None;
                };
                if call < OUT_BASE || self.calls.len() >= MAX_CALLS {
                    self.emit(Event::CallEnded {
                        call,
                        reason: "Za dużo rozmów naraz.".into(),
                    });
                    return None;
                }
                self.calls.insert(call, CallSlot::default());
                Some(self.event(
                    "call-start",
                    json!({ "call": call, "to": id, "video": video }),
                ))
            }
            Command::CallAccept { call } if self.calls.contains_key(&call) => {
                Some(self.event("call-accept", json!({ "call": call })))
            }
            Command::CallHangup { call, reject } if self.calls.remove(&call).is_some() => {
                Some(self.event("call-hangup", json!({ "call": call, "reject": reject })))
            }
            Command::CallSdp { call, sdp } if self.calls.contains_key(&call) && sdp_ok(&sdp) => {
                Some(self.event("call-sdp", json!({ "call": call, "sdp": sdp })))
            }
            Command::CallCandidate {
                call,
                mid,
                candidate,
            } if self.calls.contains_key(&call) => Some(self.event(
                "call-candidate",
                json!({ "call": call, "mid": mid, "candidate": candidate }),
            )),
            Command::CallServers { call } => {
                let slot = self.calls.get_mut(&call)?;
                slot.servers_until = Some(Instant::now() + SERVERS_WAIT);
                Some(self.event("call-servers", json!({ "call": call })))
            }
            _ => None,
        }
    }

    /// Najbliższa chwila, w której minie czekanie na serwery od wtyczki.
    pub(super) fn calls_due(&self) -> Option<Instant> {
        self.calls.values().filter_map(|c| c.servers_until).min()
    }

    /// Wtyczka nie podała serwerów – pusta lista (okno rozmowy na nią czeka).
    pub(super) fn calls_chores(&mut self, now: Instant) {
        let late: Vec<u32> = self
            .calls
            .iter()
            .filter(|(_, c)| c.servers_until.is_some_and(|t| t <= now))
            .map(|(id, _)| *id)
            .collect();
        for call in late {
            if let Some(c) = self.calls.get_mut(&call) {
                c.servers_until = None;
            }
            self.emit(Event::CallServers {
                call,
                servers: Vec::new(),
            });
        }
    }

    /// Rozmowa tej sesji z akcji (`call`).
    fn call_of(&self, args: &Value) -> Result<u32, String> {
        let call = u32_arg(args, "call").ok_or("brak „call”")?;
        if self.calls.contains_key(&call) {
            Ok(call)
        } else {
            Err(format!("nie ma rozmowy {call}"))
        }
    }

    /// Akcje `call-*` wtyczki.
    pub(super) fn call_action(&mut self, name: &str, args: &Value) -> Result<(), String> {
        if !self.calls_on() {
            return Err("sieć bez funkcji „calls” w protocol.features".into());
        }
        match name {
            "call-incoming" => {
                let call = u32_arg(args, "call").ok_or("brak „call”")?;
                if call >= OUT_BASE {
                    return Err(format!("numery rozmów od {OUT_BASE} nadaje program"));
                }
                if self.calls.contains_key(&call) {
                    return Err(format!("rozmowa {call} już trwa"));
                }
                if self.calls.len() >= MAX_CALLS {
                    return Err(format!("najwięcej {MAX_CALLS} rozmów naraz"));
                }
                let from = self.jid(str_id(args, "from")?);
                let video = args.get("video").and_then(Value::as_bool) == Some(true);
                self.calls.insert(call, CallSlot::default());
                self.emit(Event::CallIncoming { call, from, video });
            }
            "call-proceed" => {
                let call = self.call_of(args)?;
                self.emit(Event::CallProceed { call });
            }
            "call-sdp" => {
                let call = self.call_of(args)?;
                let sdp = args
                    .get("sdp")
                    .and_then(Value::as_str)
                    .filter(|s| sdp_ok(s))
                    .ok_or_else(|| format!("zły „sdp” (v=0…, do {MAX_SDP} B)"))?
                    .to_owned();
                let offer = args.get("offer").and_then(Value::as_bool) == Some(true);
                self.emit(Event::CallRemoteSdp { call, sdp, offer });
            }
            "call-candidate" => {
                let call = self.call_of(args)?;
                let mid = args
                    .get("mid")
                    .and_then(Value::as_str)
                    .filter(|m| mid_ok(m))
                    .ok_or("zły „mid”")?
                    .to_owned();
                let candidate = args
                    .get("candidate")
                    .and_then(Value::as_str)
                    .filter(|c| candidate_ok(c))
                    .ok_or("zły „candidate”")?
                    .to_owned();
                self.emit(Event::CallCandidate {
                    call,
                    mid,
                    candidate,
                });
            }
            "call-servers" => {
                let call = self.call_of(args)?;
                let list = args
                    .get("servers")
                    .and_then(Value::as_array)
                    .filter(|l| l.len() <= MAX_SERVERS)
                    .ok_or_else(|| format!("„servers”: lista do {MAX_SERVERS}"))?;
                let servers: Option<Vec<IceServer>> = list.iter().map(server_of).collect();
                let servers = servers.ok_or("zły serwer STUN/TURN")?;
                if let Some(c) = self.calls.get_mut(&call) {
                    c.servers_until = None;
                }
                self.emit(Event::CallServers { call, servers });
            }
            "call-ended" => {
                let call = self.call_of(args)?;
                self.calls.remove(&call);
                let reason = args
                    .get("reason")
                    .and_then(Value::as_str)
                    .map(|r| contact::clean_text(r, MAX_REASON))
                    .filter(|r| !r.is_empty())
                    .unwrap_or_else(|| "Rozmowa głosowa została zakończona.".into());
                self.emit(Event::CallEnded { call, reason });
            }
            other => return Err(format!("nieznana akcja „{other}”")),
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checks() {
        assert!(sdp_ok("v=0\r\no=- 1 1 IN IP4 0.0.0.0\r\n"));
        assert!(!sdp_ok("o=x"));
        assert!(!sdp_ok("v=0\0"));
        assert!(mid_ok("0") && mid_ok("audio") && !mid_ok("") && !mid_ok("a b"));
        assert!(candidate_ok(
            "candidate:1 1 udp 2122260223 192.168.1.2 54321 typ host"
        ));
        assert!(!candidate_ok("x"));
        let s = server_of(
            &json!({ "kind": "turn", "host": "Turn.Example.com", "port": 3478,
            "transport": "udp", "username": "u", "password": "p" }),
        )
        .unwrap();
        assert_eq!((s.host.as_str(), s.port), ("turn.example.com", Some(3478)));
        assert!(server_of(&json!({ "kind": "http", "host": "a" })).is_none());
        assert!(server_of(&json!({ "kind": "stun", "host": "a b" })).is_none());
        assert!(server_of(&json!({ "kind": "stun", "host": "a", "transport": "sctp" })).is_none());
    }
}
