//! Starsze wiadomości z sieci przy przewijaniu rozmowy w górę (API 3, funkcja `history`, od
//! programu 0.9.6).
//!
//! Program prosi zdarzeniem `history-request` (`request`, `to` – kontakt albo `room` –
//! konferencja, `before` – najstarszy pokazany wiersz: `id` i `time`, `limit`), wtyczka odpowiada
//! jedną akcją `history-page` (`request`, `items` od najstarszej, `more`) albo z `error`.
//! Wiadomości trafiają wprost do okna rozmowy, nad pokazane wiersze. Archiwum programu zostaje
//! zapisem tego, co program odebrał: własne wiadomości mają w nim identyfikator programu, więc
//! strona z sieci by je powtórzyła.
//!
//! Granica danych: tylko odpowiedź na trwającą prośbę (do [`MAX_PENDING`] naraz), do
//! [`MAX_ITEMS`] wiadomości, każda jak w `message`/`room-message` (treść, identyfikator, czas).
//! Jedna zła pozycja nie gubi strony – jest pomijana.

use std::collections::BTreeMap;

use hejka_core::contact::clean_message;
use hejka_xmpp::{Event, HistoryBefore, HistoryLine, MessageIds};
use serde_json::{Value, json};

use super::rooms::nick_arg;
use super::{Session, reason, sent_time, str_id, u32_arg};

/// Ile wiadomości program prosi naraz.
pub const PAGE: usize = 50;
/// Najwięcej wiadomości w `history-page`.
pub const MAX_ITEMS: usize = 100;
/// Najwięcej próśb bez odpowiedzi (najstarsza przepada).
pub const MAX_PENDING: usize = 16;

/// Prośby w toku: numer → konferencja (`None` – rozmowa z kontaktem).
pub(super) type Pending = BTreeMap<u32, Option<String>>;

impl Session {
    /// Zdarzenie `history-request`; błąd – powód dla okna rozmowy.
    pub(super) fn history_request(
        &mut self,
        request: u32,
        jid: &str,
        before: Option<HistoryBefore>,
    ) -> Result<Value, String> {
        if !self.v3() || !self.has("history") {
            return Err(format!(
                "Sieć {} nie ma historii na serwerze",
                self.cfg.name
            ));
        }
        let (key, id) = self
            .send_target(jid)
            .ok_or("Nie jesteś w tej konferencji")?;
        let before = before.map(|b| {
            let id = hejka_xmpp::valid_message_id(&b.id).then_some(b.id);
            json!({ "time": b.time, "id": id })
        });
        let mut data = json!({ "request": request, "before": before, "limit": PAGE });
        data[key] = json!(id);
        while self.history.len() >= MAX_PENDING {
            self.history.pop_first();
        }
        self.history.insert(request, (key == "room").then_some(id));
        Ok(self.event("history-request", data))
    }

    /// Akcja `history-page`.
    pub(super) fn history_page(&mut self, args: &Value) -> Result<(), String> {
        self.need("history")?;
        let request = u32_arg(args, "request").ok_or("brak „request”")?;
        let room = self
            .history
            .remove(&request)
            .ok_or("odpowiedź na nieznaną prośbę o historię")?;
        let result = if args.get("error").is_some_and(|e| !e.is_null()) {
            let text = reason(args, "error");
            Err(if text.is_empty() {
                "Sieć nie podała starszych wiadomości".to_owned()
            } else {
                text
            })
        } else {
            match args.get("items").and_then(Value::as_array) {
                Some(items) if items.len() <= MAX_ITEMS => {
                    let mut lines: Vec<HistoryLine> = items
                        .iter()
                        .filter_map(|v| self.history_line(room.as_deref(), v).ok())
                        .collect();
                    lines.sort_by_key(|l| l.time);
                    let more = args.get("more").and_then(Value::as_bool).unwrap_or(false);
                    Ok((lines, more))
                }
                // Okno czeka na odpowiedź – dostaje błąd także przy złej stronie.
                _ => Err(format!(
                    "Błędna odpowiedź dodatku („items” – do {MAX_ITEMS} wiadomości)"
                )),
            }
        };
        self.emit(Event::HistoryPage { request, result });
        Ok(())
    }

    /// Pozycja strony: `from` albo `sent: true`, `body`, `time`, `id`; w konferencji `nick`.
    fn history_line(&self, room: Option<&str>, v: &Value) -> Result<HistoryLine, String> {
        let incoming = v.get("sent").and_then(Value::as_bool) != Some(true);
        let nick = match room {
            None => String::new(),
            Some(room) if !incoming => self.nick_of(room, &self.cfg.login),
            Some(room) => {
                let from = str_id(v, "from")?;
                nick_arg(v).unwrap_or_else(|| self.nick_of(room, from))
            }
        };
        let body = v.get("body").and_then(Value::as_str).ok_or("brak „body”")?;
        let (body, _) = clean_message(body);
        // Obrazki jak w `message`; wpisany przez rozmówcę znacznik obrazka staje się tekstem.
        let body = self.with_images(v, &body)?;
        if body.trim().is_empty() {
            return Err("pusta wiadomość".into());
        }
        let time = sent_time(v)?.ok_or("zły albo brak „time”")?;
        let ids: MessageIds = self.message_ids(v)?;
        Ok(HistoryLine {
            incoming,
            nick,
            body,
            time,
            ids,
        })
    }
}
