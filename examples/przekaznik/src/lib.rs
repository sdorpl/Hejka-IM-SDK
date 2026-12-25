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
//! Okna konta (API 3, sekcja `account` opisu, od programu 0.9.30) pokazuje sama wtyczka – [`Relay::account_window`];
//! z ustawieniem `account_relay` steruje nimi serwer testowy.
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
    /// Własne okno konta: rodzaj i dane konta z `account-window`; `None` – okna nie ma.
    account: Option<(String, Value)>,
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

    /// Połączenie z serwerem: z konta, inaczej z ustawień.
    fn dial(&self, server: Option<&Value>) -> Value {
        let server = server.filter(|s| !s.is_null());
        let host = server
            .and_then(|s| s.get("host"))
            .or_else(|| self.settings.get("host"))
            .and_then(Value::as_str)
            .unwrap_or("demo.example.net");
        let port = server
            .and_then(|s| s.get("port"))
            .or_else(|| self.settings.get("port"))
            .and_then(Value::as_u64)
            .unwrap_or(7000);
        let local = host == "localhost" || host.starts_with("127.");
        self.action(
            "socket-open",
            json!({ "socket": SOCKET, "host": host, "port": port, "tls": !local }),
        )
    }

    /// Własne okno konta: zwykły widok `account` z polami, jakich potrzebuje sieć; `error` – uwaga nad polami.
    fn account_window(&self, error: Option<&str>) -> Option<Value> {
        let (window, account) = self.account.as_ref()?;
        let text = |key: &str| account.get(key).and_then(Value::as_str).unwrap_or("");
        let server = |key: &str| match &account["server"][key] {
            Value::String(s) => s.clone(),
            Value::Number(n) => n.to_string(),
            _ => String::new(),
        };
        let login = json!({ "name": "login", "label": "Login", "value": text("login"), "max": 32, "required": true });
        let secret = |name: &str, label: &str| json!({ "name": name, "label": label, "password": true, "max": 200 });
        let (title, fields, button) = match window.as_str() {
            "remove" => ("Usuń konto Przekaźnika", vec![], "Usuń konto…"),
            "password" => (
                "Zmień hasło Przekaźnika",
                vec![
                    secret("password", "Nowe hasło"),
                    secret("again", "Powtórz hasło"),
                ],
                "Zmień hasło",
            ),
            _ => (
                "Konto Przekaźnika",
                vec![
                    login,
                    secret("password", "Hasło"),
                    json!({ "name": "host", "label": "Serwer", "value": server("host"), "max": 253,
                        "placeholder": "domyślny" }),
                    json!({ "name": "port", "label": "Port", "value": server("port"), "max": 5 }),
                ],
                "Zapisz konto",
            ),
        };
        let mut blocks = Vec::new();
        if let Some(e) = error {
            blocks.push(json!({ "kind": "notice", "tone": "error", "text": e }));
        }
        if fields.is_empty() {
            blocks.push(json!({ "kind": "text",
                "text": format!("Konto {} zniknie z programu.", text("login")) }));
        } else {
            blocks.push(json!({ "kind": "fields", "fields": fields }));
        }
        blocks.push(
            json!({ "kind": "buttons", "buttons": [{ "id": "go", "label": button, "primary": true,
            "danger": window == "remove" }] }),
        );
        Some(self.action(
            "view-open",
            json!({ "view": "account", "title": title, "layout": "form", "blocks": blocks }),
        ))
    }

    /// Przycisk okna konta: zapis albo usunięcie. Program sprawdza dane jeszcze raz i odpowiada `account-saved`.
    fn account_button(&mut self, values: &Value) -> Option<Value> {
        let value = |key: &str| values.get(key).and_then(Value::as_str).unwrap_or("").trim();
        // Hasła nie przycinamy – spacja może być jego częścią.
        let password = values.get("password").and_then(Value::as_str).unwrap_or("");
        let (window, account) = self.account.as_mut()?;
        let mut save = json!({});
        match window.as_str() {
            "remove" => return Some(self.action("account-delete", json!({}))),
            "password" if password.is_empty() || values["again"] != password => {
                return self.account_window(Some("Wpisz dwa razy to samo hasło."));
            }
            "password" => {}
            _ => {
                let server = match (value("host"), value("port").parse::<u16>()) {
                    ("", _) => Value::Null,
                    (host, port) => json!({ "host": host, "port": port.unwrap_or(7000) }),
                };
                // Po błędzie okno pokazuje to, co wpisał użytkownik.
                *account = json!({ "login": value("login"), "server": server });
                save = account.clone();
            }
        }
        if !password.is_empty() {
            save["password"] = json!(password);
        }
        Some(self.action("account-save", save))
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
                out.push(self.action("connection", json!({ "state": "connecting" })));
                out.push(self.dial(data.get("server")));
                self.forward(json!({ "event": "connect", "data": data }), &mut out);
            }
            // Bez połączenia (nowe albo rozłączone konto) oknem steruje serwer testowy z ustawień.
            "account-window" if self.settings["account_relay"] == true => {
                if !self.open {
                    out.push(self.dial(data["account"].get("server")));
                }
                self.forward(json!({ "event": name, "data": data }), &mut out);
            }
            "account-window" => {
                let window = data["window"].as_str().unwrap_or("add").to_owned();
                self.account = Some((window, data["account"].clone()));
                out.extend(self.account_window(None));
            }
            "view-event" if self.account.is_some() && data["view"] == "account" => {
                if data["action"] == "go" {
                    out.extend(self.account_button(&data["values"]));
                }
            }
            "view-closed" if self.account.is_some() && data["view"] == "account" => {
                self.account = None;
            }
            "account-saved" | "account-deleted" if self.account.is_some() => {
                if data["ok"] == true {
                    self.account = None;
                    out.push(self.action("view-close", json!({ "view": "account" })));
                } else if data["refused"] != true {
                    out.extend(self.account_window(data["error"].as_str()));
                }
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
    fn own_account_window() {
        let mut r = Relay::default();
        r.handle(&json!({ "api": 3, "type": "start", "settings": {} }));
        let out = r.handle(&ev(
            "account-window",
            json!({ "window": "add", "account": null }),
        ));
        assert_eq!(
            (&out[0]["name"], &out[0]["args"]["view"]),
            (&json!("view-open"), &json!("account"))
        );
        let click = |values: Value| {
            ev(
                "view-event",
                json!({ "view": "account", "action": "go", "values": values }),
            )
        };
        let out = r.handle(&click(
            json!({ "login": " ola ", "password": " x ", "host": "", "port": "" }),
        ));
        assert_eq!(out[0]["name"], "account-save");
        assert_eq!(
            out[0]["args"],
            json!({ "login": "ola", "password": " x ", "server": null })
        );
        // Błąd programu – okno z uwagą i wpisanym loginem.
        let out = r.handle(&ev(
            "account-saved",
            json!({ "ok": false, "error": "zajęte" }),
        ));
        assert_eq!(out[0]["args"]["blocks"][0]["text"], "zajęte");
        assert_eq!(out[0]["args"]["blocks"][1]["fields"][0]["value"], "ola");
        let out = r.handle(&ev("account-saved", json!({ "ok": true })));
        assert_eq!(out[0]["name"], "view-close");
        // Zmiana hasła: różne hasła – bez zapisu.
        r.handle(&ev(
            "account-window",
            json!({ "window": "password", "account": { "login": "ola" } }),
        ));
        let out = r.handle(&click(json!({ "password": "a", "again": "b" })));
        assert_eq!(out[0]["name"], "view-open");
        let out = r.handle(&click(json!({ "password": "a", "again": "a" })));
        assert_eq!(out[0]["args"], json!({ "password": "a" }));
        r.handle(&ev(
            "account-window",
            json!({ "window": "remove", "account": { "login": "ola" } }),
        ));
        assert_eq!(r.handle(&click(json!({})))[0]["name"], "account-delete");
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
