//! Pliki użytkownika dla wtyczki protokołowej (API 3): akcje `save-file` (zapis tekstu w miejscu
//! wybranym przez użytkownika, np. eksport listy kontaktów) i `open-file` (wybór pliku przez
//! użytkownika, np. import), odpowiedzi – zdarzenia `save-file-reply` i `open-file-reply`.
//!
//! Wtyczka nie dostaje ścieżek ani dostępu do plików: okno wyboru otwiera program, a prośba jest
//! dozwolona tylko po poleceniu użytkownika (zdarzenie `command`, do [`GRANT`] po nim – wtyczka
//! może najpierw pobrać dane z sieci) – jedna na polecenie i jedna naraz. Treść pliku i odpowiedź okna to dane z zewnątrz – sprawdzane tutaj.

use std::time::Duration;

use base64::Engine;
use base64::engine::general_purpose::STANDARD as B64;
use hejka_core::{contact, media};
use serde_json::{Value, json};

use super::{MAX_NOTIFY_TITLE, MAX_REASON, Session, u32_arg};

/// Czas po poleceniu użytkownika, w którym wtyczka może poprosić o okno pliku.
pub const GRANT: Duration = Duration::from_secs(60);
/// Największy plik użytkownika (zapisywany i wczytywany), bajty.
pub const MAX_USER_FILE: usize = 4 * 1024 * 1024;
/// Najdłuższa nazwa proponowanego pliku (znaki).
const MAX_NAME: usize = 128;

/// Prośba o plik czekająca na okno programu.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum UserFile {
    Save(u32),
    Open(u32),
}

impl Session {
    /// `save-file` i `open-file`: tylko podczas obsługi polecenia użytkownika, jedna naraz.
    pub(super) fn user_file_action(&mut self, name: &str, args: &Value) -> Result<(), String> {
        let host = self
            .cfg
            .host
            .clone()
            .ok_or("pliki użytkownika niedostępne")?;
        if !self.file_grant.is_some_and(|t| t.elapsed() < GRANT) {
            return Err("okno pliku tylko po poleceniu użytkownika (zdarzenie „command”)".into());
        }
        if self.user_file.is_some() {
            return Err("okno pliku już jest otwarte".into());
        }
        let request = u32_arg(args, "request").ok_or("brak „request”")?;
        if name == "save-file" {
            let file = args
                .get("name")
                .and_then(Value::as_str)
                .map(|n| media::safe_file_name(&n.chars().take(MAX_NAME).collect::<String>()))
                .filter(|n| !n.is_empty())
                .ok_or("brak „name”")?;
            let text = args
                .get("text")
                .and_then(Value::as_str)
                .ok_or("brak „text”")?;
            if text.len() > MAX_USER_FILE {
                return Err(format!(
                    "„text”: najwyżej {} MiB",
                    MAX_USER_FILE / 1024 / 1024
                ));
            }
            host.save_file(request, &file, text)?;
            self.user_file = Some(UserFile::Save(request));
        } else {
            let title = args
                .get("title")
                .and_then(Value::as_str)
                .map(|t| contact::clean_text(t, MAX_NOTIFY_TITLE))
                .unwrap_or_default();
            host.open_file(request, &title)?;
            self.user_file = Some(UserFile::Open(request));
        }
        self.file_grant = None;
        Ok(())
    }

    /// Odpowiedź okna programu (`save-file-reply`, `open-file-reply`) → zdarzenie dla wtyczki;
    /// `None` – odpowiedź na nieznaną prośbę albo zła.
    pub(super) fn user_file_reply(&mut self, name: &str, data: &Value) -> Option<Value> {
        let request = u32_arg(data, "request")?;
        let error = data
            .get("error")
            .and_then(Value::as_str)
            .map(|e| contact::clean_text(e, MAX_REASON));
        match (name, self.user_file?) {
            ("save-file-reply", UserFile::Save(r)) if r == request => {
                self.user_file = None;
                let saved = data.get("saved").and_then(Value::as_bool).unwrap_or(false);
                Some(match error {
                    Some(e) => self.event(
                        "save-file-reply",
                        json!({ "request": request, "saved": false, "error": e }),
                    ),
                    None => self.event(
                        "save-file-reply",
                        json!({ "request": request, "saved": saved }),
                    ),
                })
            }
            ("open-file-reply", UserFile::Open(r)) if r == request => {
                self.user_file = None;
                let reply = match (error, data.get("data").and_then(Value::as_str)) {
                    (Some(e), _) => json!({ "request": request, "error": e }),
                    (None, None) => json!({ "request": request }),
                    (None, Some(b64)) => self.opened(request, data, b64),
                };
                Some(self.event("open-file-reply", reply))
            }
            _ => None,
        }
    }

    /// Treść wybranego pliku: `text` (UTF-8) albo `data` (base64 – inne kodowanie), w limicie
    /// pliku i wiadomości dla wtyczki.
    fn opened(&self, request: u32, data: &Value, b64: &str) -> Value {
        let too_big = || {
            json!({ "request": request,
                    "error": format!("plik jest za duży (najwięcej {} MiB)", MAX_USER_FILE / 1024 / 1024) })
        };
        if b64.len() > MAX_USER_FILE / 3 * 4 + 8 {
            return too_big();
        }
        let Ok(bytes) = B64.decode(b64) else {
            return json!({ "request": request, "error": "nieczytelny plik" });
        };
        if bytes.len() > MAX_USER_FILE {
            return too_big();
        }
        let name = data
            .get("name")
            .and_then(Value::as_str)
            .map(|n| media::safe_file_name(&n.chars().take(MAX_NAME).collect::<String>()))
            .unwrap_or_default();
        let reply = match String::from_utf8(bytes) {
            Ok(text) => json!({ "request": request, "name": name,
                                "text": text.trim_start_matches('\u{feff}') }),
            Err(e) => {
                json!({ "request": request, "name": name, "data": B64.encode(e.into_bytes()) })
            }
        };
        // Zapas na kopertę wiadomości; za duża wiadomość zakończyłaby sesję.
        if reply.to_string().len() + 256 > self.cfg.limits.message_size {
            return too_big();
        }
        reply
    }
}
