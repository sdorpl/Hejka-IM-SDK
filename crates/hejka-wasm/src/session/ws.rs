//! WebSocket prowadzony przez program (API 3, od programu 0.9.4): akcje `ws-open`, `ws-send`,
//! `ws-close`, zdarzenia `ws-open`, `ws-message`, `ws-closed`. Powitanie, ramki, maski i ping/pong
//! robi program (`tokio-tungstenite`) – wtyczka dostaje całe wiadomości tekstowe albo binarne
//! i nie jest budzona na ping serwera (ważne na telefonie w tle).
//!
//! Granica danych: adres `wss://` (albo `ws://` – tylko do celu `plain` z `protocol.network`
//! i serwera na tym komputerze) do hosta i portu z `protocol.network` albo serwera konta –
//! te same zasady co `socket-open` ([`super::Config::check_target`]), wspólny limit
//! [`super::MAX_SOCKETS`]; nagłówki z listy `http-request` i `plugin.headers`, `Authorization`
//! tylko po `wss://`; podprotokoły – do [`MAX_PROTOCOLS`] tokenów. Wiadomość serwera do
//! [`MAX_MESSAGE`] bajtów (większa kończy połączenie), od wtyczki – tak samo. Ciasteczka
//! (`cookies: true`) – ze słoika sesji, wtyczka ich nie widzi.

use base64::Engine;
use futures_util::{SinkExt, StreamExt};
use hejka_core::contact;
use hejka_xmpp::stream::{self, OpenError};
use serde_json::{Value, json};
use tokio::sync::mpsc;
use tokio_tungstenite::tungstenite::{
    self, Message,
    client::IntoClientRequest,
    http::{HeaderName, HeaderValue},
    protocol::{CloseFrame, WebSocketConfig, frame::coding::CloseCode},
};

use super::{B64, MAX_REASON, MAX_SOCKETS, Session, SocketEvent, u32_arg};

/// Największa wiadomość WebSocket w jedną i drugą stronę (bajty) – mieści się w limicie
/// wiadomości dla modułu po zakodowaniu base64.
pub const MAX_MESSAGE: usize = 4 * 1024 * 1024;
/// Najwięcej podprotokołów w `ws-open`.
pub const MAX_PROTOCOLS: usize = 4;
/// Najwięcej nagłówków w `ws-open`.
const MAX_HEADERS: usize = 16;
/// Najdłuższy adres.
const MAX_URL: usize = 2048;
/// Czas na połączenie i powitanie.
const OPEN_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(30);

/// Wiadomość od wtyczki do gniazda.
pub(super) enum WsOut {
    Text(String),
    Binary(Vec<u8>),
    Close(u16, String),
}

/// Wiadomość serwera dla wtyczki.
pub(super) enum WsIn {
    Text(String),
    Binary(Vec<u8>),
}

/// Otwarte gniazdo WebSocket sesji.
pub(super) struct WsSocket {
    tx: mpsc::UnboundedSender<WsOut>,
    task: tokio::task::JoinHandle<()>,
}

impl WsSocket {
    /// Koniec sesji – zadanie przerwane bez czekania.
    pub(super) fn abort(&self) {
        self.task.abort();
    }
}

/// Cel z adresu `ws(s)://host[:port]/ścieżka`: (host, port, TLS).
fn target(url: &url::Url) -> Result<(String, u16, bool), String> {
    let tls = match url.scheme() {
        "wss" => true,
        "ws" => false,
        _ => return Err("tylko adresy wss:// (albo ws://)".into()),
    };
    if !url.username().is_empty() || url.password().is_some() || url.fragment().is_some() {
        return Err("zły adres (bez danych logowania i „#”)".into());
    }
    let host = match url.host() {
        Some(url::Host::Domain(d)) => d.trim_end_matches('.').to_ascii_lowercase(),
        Some(url::Host::Ipv4(ip)) => ip.to_string(),
        Some(url::Host::Ipv6(ip)) => ip.to_string(),
        None => return Err("brak hosta w adresie".into()),
    };
    let port = url.port_or_known_default().ok_or("zły port")?;
    Ok((host, port, tls))
}

/// Podprotokół: token (litery, cyfry, `. _ - +`), do 64 znaków.
fn protocol_ok(p: &str) -> bool {
    !p.is_empty()
        && p.len() <= 64
        && p.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-' | b'+'))
}

impl Session {
    /// Otwarte gniazda wtyczki (zwykłe bez przyjętych z sieci lokalnej i WebSocket) – wspólny limit.
    pub(super) fn open_count(&self) -> usize {
        self.sockets.len() - self.lan_accepted_count() + self.ws.len()
    }

    pub(super) fn ws_action(&mut self, name: &str, args: &Value) -> Result<(), String> {
        match name {
            "ws-open" => {
                if let Err(e) = self.ws_open(args) {
                    // Odmowa – wtyczka dostaje zamknięcie z powodem (nie czeka bez końca).
                    if let Some(id) = u32_arg(args, "socket").filter(|id| !self.ws.contains_key(id))
                    {
                        let ev = self.event(
                            "ws-closed",
                            json!({ "socket": id, "code": null, "reason": "", "error": contact::clean_text(&e, MAX_REASON) }),
                        );
                        self.queue.push_back(ev);
                    }
                    return Err(e);
                }
            }
            "ws-send" => {
                let id = u32_arg(args, "socket").ok_or("brak „socket”")?;
                let msg = match (args.get("text"), args.get("data")) {
                    (Some(Value::String(t)), None) if t.len() <= MAX_MESSAGE => {
                        WsOut::Text(t.clone())
                    }
                    (None, Some(Value::String(d))) => {
                        let d = (d.len() <= MAX_MESSAGE / 3 * 4 + 8)
                            .then(|| B64.decode(d).ok())
                            .flatten()
                            .filter(|d| d.len() <= MAX_MESSAGE)
                            .ok_or_else(|| format!("zły „data” (base64, do {MAX_MESSAGE} B)"))?;
                        WsOut::Binary(d)
                    }
                    _ => return Err(format!("„text” albo „data” (do {MAX_MESSAGE} B)")),
                };
                let ws = self.ws.get(&id).ok_or("gniazdo nie jest otwarte")?;
                let _ = ws.tx.send(msg);
            }
            _ => {
                let id = u32_arg(args, "socket").ok_or("brak „socket”")?;
                let code = args
                    .get("code")
                    .and_then(Value::as_u64)
                    .and_then(|c| u16::try_from(c).ok())
                    .filter(|c| *c == 1000 || (3000..=4999).contains(c))
                    .unwrap_or(1000);
                let reason = args
                    .get("reason")
                    .and_then(Value::as_str)
                    .map(|r| r.chars().take(100).collect::<String>())
                    .unwrap_or_default();
                // Bez zdarzenia `ws-closed` – jak `socket-close`.
                if let Some(ws) = self.ws.remove(&id) {
                    let _ = ws.tx.send(WsOut::Close(code, reason));
                }
            }
        }
        Ok(())
    }

    fn ws_open(&mut self, args: &Value) -> Result<(), String> {
        let id = u32_arg(args, "socket").ok_or("ws-open: brak „socket”")?;
        let raw = args
            .get("url")
            .and_then(Value::as_str)
            .filter(|u| u.len() <= MAX_URL)
            .ok_or("ws-open: zły „url”")?;
        let url = url::Url::parse(raw).map_err(|_| "ws-open: zły „url”")?;
        let (host, port, tls) = target(&url)?;
        if self.ws.contains_key(&id) || self.sockets.contains_key(&id) {
            return Err(format!("gniazdo {id} jest już otwarte"));
        }
        if self.open_count() >= MAX_SOCKETS {
            return Err(format!("najwięcej {MAX_SOCKETS} połączeń naraz"));
        }
        self.cfg.check_target(&host, port, tls)?;
        let mut req = url
            .as_str()
            .into_client_request()
            .map_err(|_| "ws-open: zły „url”")?;
        let headers = req.headers_mut();
        match args.get("headers") {
            None | Some(Value::Null) => {}
            Some(Value::Object(m)) => {
                if m.len() > MAX_HEADERS {
                    return Err(format!("„headers”: najwyżej {MAX_HEADERS}"));
                }
                for (name, value) in m {
                    let value = value.as_str().ok_or("„headers”: wartości – tekst")?;
                    let lower = name.to_ascii_lowercase();
                    if !self.header_allowed(&lower)
                        || lower == "range"
                        || !hejka_xmpp::http::header_value_ok(value)
                    {
                        return Err(format!(
                            "niedozwolony nagłówek „{}”",
                            contact::clean_text(name, 64)
                        ));
                    }
                    if lower == "authorization" && !tls {
                        return Err("nagłówek „Authorization” tylko po wss://".into());
                    }
                    let (Ok(n), Ok(v)) = (
                        HeaderName::from_bytes(lower.as_bytes()),
                        HeaderValue::from_str(value),
                    ) else {
                        return Err("zły nagłówek".into());
                    };
                    headers.insert(n, v);
                }
            }
            Some(_) => return Err("„headers”: obiekt { nazwa: wartość }".into()),
        }
        match args.get("protocols") {
            None | Some(Value::Null) => {}
            Some(Value::Array(list)) => {
                let list: Option<Vec<&str>> = list
                    .iter()
                    .map(|p| p.as_str().filter(|p| protocol_ok(p)))
                    .collect();
                let list = list
                    .filter(|l| !l.is_empty() && l.len() <= MAX_PROTOCOLS)
                    .ok_or_else(|| format!("„protocols”: 1–{MAX_PROTOCOLS} nazw"))?;
                let v = HeaderValue::from_str(&list.join(", ")).map_err(|e| e.to_string())?;
                headers.insert("sec-websocket-protocol", v);
            }
            Some(_) => return Err("„protocols”: lista nazw".into()),
        }
        let cookies = args.get("cookies").and_then(Value::as_bool) == Some(true);
        if cookies && let Some(c) = self.jar.header(url.as_str()) {
            let v = HeaderValue::from_str(&c).map_err(|e| e.to_string())?;
            headers.insert("cookie", v);
        }
        if !headers.contains_key("user-agent") {
            headers.insert("user-agent", HeaderValue::from_static("Hejka IM"));
        }
        let (tx, rx) = mpsc::unbounded_channel();
        let events = self.sock_tx.clone();
        let network = self.cfg.network.clone();
        let jar_url = cookies.then(|| url.as_str().to_owned());
        let task = tokio::spawn(async move {
            let stream = match stream::open(&host, port, tls, &network).await {
                Ok(s) => s,
                Err(OpenError::Untrusted(info)) => {
                    let _ = events.send(SocketEvent::Untrusted(id, info)).await;
                    return;
                }
                Err(OpenError::Failed(e)) => {
                    let _ = events
                        .send(SocketEvent::WsClosed(id, None, String::new(), Some(e)))
                        .await;
                    return;
                }
            };
            let config = WebSocketConfig::default()
                .max_message_size(Some(MAX_MESSAGE))
                .max_frame_size(Some(MAX_MESSAGE));
            let hs = tokio_tungstenite::client_async_with_config(req, stream, Some(config));
            let (ws, resp) = match tokio::time::timeout(OPEN_TIMEOUT, hs).await {
                Ok(Ok(x)) => x,
                Ok(Err(e)) => {
                    let e = match e {
                        tungstenite::Error::Http(r) => {
                            format!("serwer odpowiedział kodem {}", r.status())
                        }
                        e => e.to_string(),
                    };
                    let _ = events
                        .send(SocketEvent::WsClosed(id, None, String::new(), Some(e)))
                        .await;
                    return;
                }
                Err(_) => {
                    let e = "przekroczony czas powitania WebSocket".to_owned();
                    let _ = events
                        .send(SocketEvent::WsClosed(id, None, String::new(), Some(e)))
                        .await;
                    return;
                }
            };
            let protocol = resp
                .headers()
                .get("sec-websocket-protocol")
                .and_then(|v| v.to_str().ok())
                .filter(|p| protocol_ok(p))
                .map(str::to_owned);
            let set_cookies: Vec<String> = match jar_url {
                Some(_) => resp
                    .headers()
                    .get_all("set-cookie")
                    .iter()
                    .filter_map(|v| v.to_str().ok().map(str::to_owned))
                    .collect(),
                None => Vec::new(),
            };
            let open = SocketEvent::WsOpen(id, protocol, jar_url.map(|u| (u, set_cookies)));
            if events.send(open).await.is_err() {
                return;
            }
            pump(id, ws, rx, events).await;
        });
        self.ws.insert(id, WsSocket { tx, task });
        Ok(())
    }

    /// Zdarzenia gniazda WebSocket dla wtyczki.
    pub(super) fn ws_event(&mut self, ev: SocketEvent) -> Option<Value> {
        match ev {
            SocketEvent::WsOpen(id, protocol, cookies) => {
                if let Some((url, set)) = cookies {
                    self.jar
                        .store(&url, set.iter().map(|v| ("set-cookie", v.as_str())));
                }
                self.ws
                    .contains_key(&id)
                    .then(|| self.event("ws-open", json!({ "socket": id, "protocol": protocol })))
            }
            SocketEvent::WsMessage(id, msg) => {
                if !self.ws.contains_key(&id) {
                    return None;
                }
                Some(match msg {
                    WsIn::Text(t) => self.event("ws-message", json!({ "socket": id, "text": t })),
                    WsIn::Binary(d) => {
                        self.event("ws-message", json!({ "socket": id, "data": B64.encode(d) }))
                    }
                })
            }
            SocketEvent::WsClosed(id, code, reason, error) => {
                self.ws.remove(&id)?;
                Some(self.event(
                    "ws-closed",
                    json!({
                        "socket": id,
                        "code": code,
                        "reason": contact::clean_text(&reason, MAX_REASON),
                        "error": error.map(|e| contact::clean_text(&e, MAX_REASON)),
                    }),
                ))
            }
            _ => None,
        }
    }
}

/// Przekazywanie wiadomości otwartego gniazda w obie strony.
async fn pump<S>(
    id: u32,
    mut ws: tokio_tungstenite::WebSocketStream<S>,
    mut rx: mpsc::UnboundedReceiver<WsOut>,
    events: mpsc::Sender<SocketEvent>,
) where
    S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin,
{
    let (code, reason, error) = loop {
        tokio::select! {
            msg = ws.next() => match msg {
                Some(Ok(Message::Text(t))) => {
                    let ev = SocketEvent::WsMessage(id, WsIn::Text(t.as_str().to_owned()));
                    if events.send(ev).await.is_err() {
                        return;
                    }
                }
                Some(Ok(Message::Binary(b))) => {
                    if events.send(SocketEvent::WsMessage(id, WsIn::Binary(b.to_vec()))).await.is_err() {
                        return;
                    }
                }
                Some(Ok(Message::Close(frame))) => {
                    break match frame {
                        Some(f) => (Some(u16::from(f.code)), f.reason.as_str().to_owned(), None),
                        None => (None, String::new(), None),
                    };
                }
                // Ping i pong – odpowiada biblioteka.
                Some(Ok(_)) => {}
                Some(Err(e)) => break (None, String::new(), Some(e.to_string())),
                None => break (None, String::new(), None),
            },
            out = rx.recv() => {
                let res = match out {
                    Some(WsOut::Text(t)) => ws.send(Message::Text(t.into())).await,
                    Some(WsOut::Binary(d)) => ws.send(Message::Binary(d.into())).await,
                    Some(WsOut::Close(code, reason)) => {
                        let frame = CloseFrame { code: CloseCode::from(code), reason: reason.into() };
                        let _ = ws.close(Some(frame)).await;
                        return;
                    }
                    // Wtyczka zamknęła gniazdo (albo koniec sesji).
                    None => {
                        let _ = ws.close(None).await;
                        return;
                    }
                };
                if let Err(e) = res {
                    break (None, String::new(), Some(e.to_string()));
                }
            }
        }
    };
    let _ = events
        .send(SocketEvent::WsClosed(id, code, reason, error))
        .await;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn targets() {
        let t = |u: &str| target(&url::Url::parse(u).unwrap());
        assert_eq!(
            t("wss://gateway.example.com/?v=9").unwrap(),
            ("gateway.example.com".into(), 443, true)
        );
        assert_eq!(
            t("ws://a.example.com:8080/x").unwrap(),
            ("a.example.com".into(), 8080, false)
        );
        assert!(t("https://a.example.com/").is_err());
        assert!(t("wss://u:p@a.example.com/").is_err());
        assert!(protocol_ok("mqtt") && protocol_ok("v1.json+zlib"));
        assert!(!protocol_ok("a b") && !protocol_ok(""));
    }
}
