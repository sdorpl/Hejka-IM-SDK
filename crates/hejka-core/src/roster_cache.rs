//! Zapamiętana lista kontaktów konta z wersją nadaną przez serwer (XEP-0237): przy następnym
//! połączeniu serwer odsyła tylko zmiany (albo nic), a nie całą listę.
//!
//! Plik to obce dane (mógł go zmienić ktoś inny): przy odczycie sprawdzamy konto, wersję, liczbę
//! wpisów, adresy i porządkujemy nazwy i grupy jak dane z sieci. Uszkodzony plik – jakby go
//! nie było (serwer przyśle całą listę), nadpisywany dopiero nową, pełną listą.

use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::contact::{Contact, MAX_CONTACTS};
use crate::store::{self, StoreError};

/// Najdłuższa wersja listy (bajty).
pub const MAX_VER: usize = 1024;

/// Lista kontaktów i jej wersja.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct RosterCache {
    /// Konto (adres bez zasobu), którego to lista.
    pub account: String,
    /// Wersja od serwera.
    pub ver: String,
    pub contacts: Vec<Contact>,
}

/// Wersja: niepusta, bez znaków sterujących, do [`MAX_VER`] bajtów.
pub fn valid_ver(ver: &str) -> bool {
    !ver.is_empty() && ver.len() <= MAX_VER && !ver.chars().any(char::is_control)
}

impl RosterCache {
    /// Lista z pliku dla konta `account`; `None` – brak, uszkodzona albo cudza.
    pub fn load(path: &Path, account: &str) -> Option<Self> {
        let c: Self = store::load_json(path).ok()??;
        if c.account != account || !valid_ver(&c.ver) || c.contacts.len() > MAX_CONTACTS {
            return None;
        }
        let mut contacts: Vec<Contact> = Vec::with_capacity(c.contacts.len());
        for x in c.contacts {
            let Ok(jid) = crate::jid::normalize_bare(&x.jid).map(|j| j.to_lowercase()) else {
                return None;
            };
            if contacts.iter().any(|y| y.jid == jid) {
                continue;
            }
            contacts.push(Contact::new(
                jid,
                x.name.as_deref(),
                x.groups,
                x.subscription,
                x.pending_out,
            ));
        }
        Some(Self {
            account: c.account,
            ver: c.ver,
            contacts,
        })
    }

    /// Zapis atomowy (plik prywatny – lista kontaktów).
    pub fn save(&self, path: &Path) -> Result<(), StoreError> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(|e| StoreError::Io {
                path: dir.to_path_buf(),
                source: e,
            })?;
        }
        store::save_json_private(path, self)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::contact::Subscription;

    #[test]
    fn cache_round_trip_and_checks() {
        let dir = std::env::temp_dir().join(format!("hejka-roster-cache-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("roster/1.json");
        let c = RosterCache {
            account: "jan@x".into(),
            ver: "v7".into(),
            contacts: vec![Contact::new(
                "ola@x".into(),
                Some("Ola"),
                ["Znajomi".to_owned()],
                Subscription::Both,
                false,
            )],
        };
        c.save(&path).unwrap();
        assert_eq!(RosterCache::load(&path, "jan@x"), Some(c.clone()));
        // Cudze konto – nie ta lista.
        assert_eq!(RosterCache::load(&path, "ola@x"), None);
        // Zły adres albo pusta wersja – plik pomijany; powtórzony kontakt – raz; nazwa porządkowana.
        let raw = r#"{"account":"jan@x","ver":"v1","contacts":[
            {"jid":"Ola@X","name":"  O\u0007la ","groups":[],"subscription":"both","pending_out":false},
            {"jid":"ola@x","name":null,"groups":[],"subscription":"none","pending_out":false}]}"#;
        std::fs::write(&path, raw).unwrap();
        let got = RosterCache::load(&path, "jan@x").unwrap();
        assert_eq!(got.contacts.len(), 1);
        assert_eq!(got.contacts[0].jid, "ola@x");
        assert_eq!(got.contacts[0].name.as_deref(), Some("O la"));
        std::fs::write(&path, raw.replace("\"v1\"", "\"\"")).unwrap();
        assert_eq!(RosterCache::load(&path, "jan@x"), None);
        std::fs::write(&path, raw.replace("Ola@X", "zły adres@")).unwrap();
        assert_eq!(RosterCache::load(&path, "jan@x"), None);
        std::fs::write(&path, "{zepsuty").unwrap();
        assert_eq!(RosterCache::load(&path, "jan@x"), None);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
