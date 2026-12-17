//! Strony i okna programu na prośbę wtyczki protokołowej (API 3): akcje `open-url` (strona
//! `https://` w przeglądarce – np. zalogowana strona konta sieci) i `open` (okno rozmowy,
//! wizytówki albo „Dodaj kontakt” dla kontaktu tej sieci – np. osoba wylosowana w sieci).
//!
//! Wtyczka nie otworzy niczego sama z siebie: tylko do [`GRANT`] po poleceniu użytkownika albo
//! jego odpowiedzi w oknie wtyczki (wtyczka może najpierw zapytać sieć o adres) i raz na takie
//! działanie. Adres i identyfikator kontaktu są sprawdzane tutaj.

use std::time::Duration;

use serde_json::Value;

use super::{Session, str_id};

/// Czas po działaniu użytkownika, w którym wtyczka może otworzyć stronę albo okno.
pub const GRANT: Duration = Duration::from_secs(60);

/// Co otworzyć (sprawdzone).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Open {
    /// Strona `https://` w przeglądarce systemu.
    Url(String),
    /// Rozmowa z kontaktem sieci (adres `id@domena`), także spoza listy.
    Chat(String),
    /// Wizytówka kontaktu.
    VCard(String),
    /// Okno „Dodaj kontakt” z wpisanym adresem – użytkownik zatwierdza sam.
    AddContact(String),
}

impl Session {
    pub(super) fn open_action(&mut self, name: &str, args: &Value) -> Result<(), String> {
        let host = self.cfg.host.clone().ok_or("okna programu niedostępne")?;
        let target = if name == "open-url" {
            let url = args
                .get("url")
                .and_then(Value::as_str)
                .ok_or("brak „url”")?;
            let ok = hejka_xmpp::http::Url::parse(url).is_ok_and(|u| u.https)
                && !url.chars().any(char::is_whitespace);
            if !ok {
                return Err("„url”: tylko adres https:// (do 2048 znaków, bez odstępów)".into());
            }
            Open::Url(url.to_owned())
        } else {
            let jid = self.jid(str_id(args, "id")?);
            match args.get("window").and_then(Value::as_str) {
                Some("chat") => Open::Chat(jid),
                Some("vcard") => Open::VCard(jid),
                Some("add-contact") => Open::AddContact(jid),
                _ => return Err("„window”: chat, vcard albo add-contact".into()),
            }
        };
        if !self.gesture.take().is_some_and(|t| t.elapsed() < GRANT) {
            return Err(
                "stronę albo okno – tylko po poleceniu użytkownika albo odpowiedzi w oknie wtyczki"
                    .into(),
            );
        }
        host.open(&target)
    }
}
