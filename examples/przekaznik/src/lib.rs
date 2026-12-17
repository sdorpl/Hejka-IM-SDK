//! Przykładowa wtyczka protokołowa Hejka IM („Przekaźnik”): najmniejsza sieć, jaką da się
//! zbudować na API wtyczek protokołowych – wzór dla autorów (SDK, `examples/przekaznik`) i moduł testów
//! hosta w programie (`crates/hejka-net-demo`; kopię w SDK odświeża `tools/sync-sdk.py` programu).
//!
//! Sieć mówi wierszami JSON przez jedno gniazdo TCP. Każde zdarzenie programu (poza gniazdami
//! i zegarami) idzie do serwera jako `{"event": nazwa, "data": dane}`, a każdy wiersz serwera
//! `{"action": nazwa, "args": argumenty}` – do programu jako akcja wtyczki. Dzięki temu serwer
//! testowy steruje wszystkimi akcjami API, a test widzi wszystkie zdarzenia.
//!
//! Wtyczka odpowiada w wersji API z wiadomości `start` (ten sam moduł działa jako API 1 i 2).
//! Serwer: z konta (`connect.server`), inaczej z ustawień `host` / `port`.

use base64::Engine;
use base64::engine::general_purpose::STANDARD as B64;
use serde_json::{Value, json};

/// Gniazdo jedynego połączenia.
const SOCKET: u32 = 1;
/// Najdłuższy wiersz serwera (dłuższy – zerwanie połączenia).
const MAX_LINE: usize = 1024 * 1024;

/// Stan wtyczki (jedno konto na instancję modułu).
#[derive(Default)]
pub struct Relay {
    api: u64,
    settings: Value,
    open: bool,
    buf: Vec<u8>,
    /// Wiersze czekające na otwarcie gniazda.
    pending: Vec<String>,
}

impl Relay {
    fn action(&self, name: &str, args: Value) -> Value {
        json!({ "api": self.api, "type": "action", "name": name, "args": args })
    }

    fn forward(&mut self, line: Value, out: &mut Vec<Value>) {
        let mut text = line.to_string();
        text.push('\n');
        if self.open {
            out.push(self.action(
                "socket-send",
                json!({ "socket": SOCKET, "data": B64.encode(text) }),
            ));
        } else {
            self.pending.push(text);
        }
    }

    /// Wiadomość programu → akcje wtyczki.
    pub fn handle(&mut self, msg: &Value) -> Vec<Value> {
        let mut out = Vec::new();
        match msg.get("type").and_then(Value::as_str) {
            Some("start") => {
                self.api = msg.get("api").and_then(Value::as_u64).unwrap_or(1);
                self.settings = msg.get("settings").cloned().unwrap_or(Value::Null);
                return out;
            }
            Some("event") => {}
            _ => return out,
        }
        let name = msg.get("name").and_then(Value::as_str).unwrap_or("");
        let data = msg.get("data").cloned().unwrap_or(Value::Null);
        match name {
            "connect" => {
                let server = data.get("server").filter(|s| !s.is_null());
                let host = server
                    .and_then(|s| s.get("host"))
                    .or_else(|| self.settings.get("host"))
                    .and_then(Value::as_str)
                    .unwrap_or("demo.example.net")
                    .to_owned();
                let port = server
                    .and_then(|s| s.get("port"))
                    .or_else(|| self.settings.get("port"))
                    .and_then(Value::as_u64)
                    .unwrap_or(7000);
                let local = host == "localhost" || host.starts_with("127.");
                out.push(self.action("connection", json!({ "state": "connecting" })));
                out.push(self.action(
                    "socket-open",
                    json!({ "socket": SOCKET, "host": host, "port": port, "tls": !local }),
                ));
                self.forward(json!({ "event": "connect", "data": data }), &mut out);
            }
            "socket-open" => {
                self.open = true;
                for text in std::mem::take(&mut self.pending) {
                    out.push(self.action(
                        "socket-send",
                        json!({ "socket": SOCKET, "data": B64.encode(text) }),
                    ));
                }
            }
            "socket-data" => {
                let bytes = data
                    .get("data")
                    .and_then(Value::as_str)
                    .and_then(|d| B64.decode(d).ok())
                    .unwrap_or_default();
                self.buf.extend_from_slice(&bytes);
                while let Some(nl) = self.buf.iter().position(|b| *b == b'\n') {
                    let line: Vec<u8> = self.buf.drain(..=nl).collect();
                    let Ok(v) = serde_json::from_slice::<Value>(&line) else {
                        continue;
                    };
                    let Some(name) = v.get("action").and_then(Value::as_str) else {
                        continue;
                    };
                    // Gniazdami i zegarami zarządza wtyczka, nie serwer.
                    if name.starts_with("socket-") || name.starts_with("timer-") {
                        continue;
                    }
                    out.push(self.action(name, v.get("args").cloned().unwrap_or(Value::Null)));
                }
                if self.buf.len() > MAX_LINE {
                    self.buf.clear();
                    out.push(self.action("socket-close", json!({ "socket": SOCKET })));
                    out.push(self.action("connection", json!({ "state": "closed" })));
                }
            }
            "socket-closed" => {
                self.open = false;
                let reason = data
                    .get("error")
                    .and_then(Value::as_str)
                    .unwrap_or("serwer zamknął połączenie");
                out.push(self.action(
                    "connection",
                    json!({ "state": "retrying", "reason": reason, "retry_in": 3600 }),
                ));
            }
            "timer" => {}
            "disconnect" => {
                self.forward(json!({ "event": "disconnect", "data": data }), &mut out);
                out.push(self.action("socket-close", json!({ "socket": SOCKET })));
                out.push(self.action("connection", json!({ "state": "closed" })));
                self.open = false;
            }
            // API 3 (od 0.9.4): czas programu przy zdarzeniu – serwer testowy go widzi.
            other => {
                let mut line = json!({ "event": other, "data": data });
                if let Some(t) = msg.get("time") {
                    line["time"] = t.clone();
                }
                self.forward(line, &mut out)
            }
        }
        out
    }
}

#[cfg(target_arch = "wasm32")]
mod wasm {
    //! Złącze z wykonawcą wtyczek: eksporty `hejka_alloc` i `hejka_message`, import `hejka.send`.
    use std::cell::RefCell;

    use super::Relay;

    #[link(wasm_import_module = "hejka")]
    unsafe extern "C" {
        fn send(ptr: *const u8, len: usize);
    }

    thread_local! {
        static RELAY: RefCell<Relay> = RefCell::new(Relay::default());
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn hejka_alloc(len: usize) -> *mut u8 {
        let mut buf = Vec::<u8>::with_capacity(len.max(1));
        let ptr = buf.as_mut_ptr();
        std::mem::forget(buf);
        ptr
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn hejka_message(ptr: *mut u8, len: usize) {
        // SAFETY: bufor z `hejka_alloc` o pojemności co najmniej `len`, wypełniony przez program.
        let bytes = unsafe { Vec::from_raw_parts(ptr, len, len.max(1)) };
        let Ok(msg) = serde_json::from_slice(&bytes) else {
            return;
        };
        let out = RELAY.with(|r| r.borrow_mut().handle(&msg));
        for a in out {
            let text = a.to_string();
            // SAFETY: wskaźnik i długość opisują żywy bufor; program tylko czyta.
            unsafe { send(text.as_ptr(), text.len()) };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ev(name: &str, data: Value) -> Value {
        json!({ "api": 2, "type": "event", "name": name, "data": data })
    }

    #[test]
    fn relays_lines_both_ways() {
        let mut r = Relay::default();
        r.handle(&json!({ "api": 2, "type": "start", "settings": {} }));
        let out = r.handle(&ev(
            "connect",
            json!({ "login": "a", "server": { "host": "127.0.0.1", "port": 9 } }),
        ));
        assert_eq!(out[1]["args"]["tls"], false);
        // Przed otwarciem gniazda wiersz czeka.
        assert_eq!(out.len(), 2);
        let out = r.handle(&ev("socket-open", json!({ "socket": 1 })));
        assert_eq!(out[0]["name"], "socket-send");
        let line = B64.encode(
            "{\"action\":\"log\",\"args\":{\"text\":\"x\"}}\n{\"action\":\"socket-open\"}\n{\"act",
        );
        let out = r.handle(&ev("socket-data", json!({ "socket": 1, "data": line })));
        assert_eq!(out.len(), 1);
        assert_eq!(
            (out[0]["name"].as_str(), out[0]["api"].as_u64()),
            (Some("log"), Some(2))
        );
        let out = r.handle(&ev("contact-add", json!({ "id": "5" })));
        let sent = B64
            .decode(out[0]["args"]["data"].as_str().unwrap())
            .unwrap();
        assert!(String::from_utf8(sent).unwrap().contains("contact-add"));
    }
}
