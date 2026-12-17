//! Magazyn sesji konta (API 3, funkcja `store`, od programu 0.9.4): trwałe dane wtyczki
//! protokołowej dla jednego konta – większe niż `storage` (np. klucze szyfrowania rozmów, stan
//! synchronizacji sieci). Akcje `store-get` (odpowiedź – zdarzenie `store`), `store-set`
//! (wartość albo `null` – usunięcie) i `store-keys` (klucze z przedrostkiem – zdarzenie
//! `store-keys`).
//!
//! Granica danych: klucze i wartości są obce – klucz z [`valid_key`], wartość tekstem do
//! [`MAX_VALUE`], razem do [`MAX_KEYS`] kluczy i [`MAX_TOTAL`] bajtów. Plik (JSON obiektu
//! klucz → wartość) zapisuje program atomowo z prawami tylko dla właściciela, najwyżej raz na
//! [`SAVE_EVERY`] i na końcu sesji. Uszkodzonego pliku nie nadpisujemy – magazyn jest wtedy
//! niedostępny (błąd akcji), a plik czeka na użytkownika.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::Duration;

use serde_json::{Value, json};
use tokio::time::Instant;

use super::Session;

/// Najwięcej kluczy magazynu konta.
pub const MAX_KEYS: usize = 4096;
/// Najdłuższy klucz (bajty).
pub const MAX_KEY: usize = 128;
/// Najdłuższa wartość (bajty).
pub const MAX_VALUE: usize = 256 * 1024;
/// Najwięcej danych razem (klucze i wartości, bajty).
pub const MAX_TOTAL: usize = 4 * 1024 * 1024;
/// Najkrótsza przerwa między zapisami pliku.
pub const SAVE_EVERY: Duration = Duration::from_secs(2);

/// Klucz magazynu: litery, cyfry i `. _ - : /`, od 1 do [`MAX_KEY`] bajtów.
pub fn valid_key(k: &str) -> bool {
    !k.is_empty()
        && k.len() <= MAX_KEY
        && k.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-' | b':' | b'/'))
}

/// Stan magazynu w sesji.
#[derive(Default)]
pub(super) struct AccountStore {
    /// Plik magazynu (`None` – program nie podał miejsca, magazyn niedostępny).
    path: Option<PathBuf>,
    /// Dane po wczytaniu pliku (`None` – jeszcze nie wczytane).
    data: Option<BTreeMap<String, String>>,
    /// Plik uszkodzony albo nieczytelny – powód; magazyn niedostępny do końca sesji.
    broken: Option<String>,
    /// Zmiany czekające na zapis i chwila ostatniego zapisu.
    dirty: bool,
    saved: Option<Instant>,
}

impl AccountStore {
    pub(super) fn new(path: Option<PathBuf>) -> Self {
        Self {
            path,
            ..Self::default()
        }
    }

    /// Dane magazynu (wczytane przy pierwszym użyciu).
    fn data(&mut self) -> Result<&mut BTreeMap<String, String>, String> {
        if let Some(e) = &self.broken {
            return Err(e.clone());
        }
        if self.data.is_none() {
            let path = self.path.as_ref().ok_or("magazyn konta niedostępny")?;
            let loaded = match std::fs::read(path) {
                Ok(raw) if raw.len() > MAX_TOTAL * 2 => Err("plik magazynu jest za duży".into()),
                Ok(raw) => serde_json::from_slice::<BTreeMap<String, String>>(&raw)
                    .map_err(|e| format!("plik magazynu jest uszkodzony: {e}")),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(BTreeMap::new()),
                Err(e) => Err(format!("plik magazynu jest nieczytelny: {e}")),
            };
            match loaded {
                Ok(d) => self.data = Some(d),
                Err(e) => {
                    self.broken = Some(e.clone());
                    return Err(e);
                }
            }
        }
        Ok(self.data.get_or_insert_with(BTreeMap::new))
    }

    pub(super) fn get(&mut self, key: &str) -> Result<Option<String>, String> {
        Ok(self.data()?.get(key).cloned())
    }

    /// Klucze z przedrostkiem (w kolejności).
    pub(super) fn keys(&mut self, prefix: &str) -> Result<Vec<String>, String> {
        Ok(self
            .data()?
            .range(prefix.to_owned()..)
            .take_while(|(k, _)| k.starts_with(prefix))
            .map(|(k, _)| k.clone())
            .collect())
    }

    /// Zapis albo usunięcie klucza w limitach (przekroczenie – nic się nie zmienia).
    pub(super) fn set(&mut self, key: &str, value: Option<String>) -> Result<(), String> {
        let data = self.data()?;
        match value {
            None => {
                if data.remove(key).is_none() {
                    return Ok(());
                }
            }
            Some(v) => {
                if v.len() > MAX_VALUE {
                    return Err(format!("wartość jest za długa (najwięcej {MAX_VALUE} B)"));
                }
                if !data.contains_key(key) && data.len() >= MAX_KEYS {
                    return Err(format!("najwięcej {MAX_KEYS} kluczy magazynu"));
                }
                let total: usize = data
                    .iter()
                    .filter(|(k, _)| *k != key)
                    .map(|(k, v)| k.len() + v.len())
                    .sum::<usize>()
                    + key.len()
                    + v.len();
                if total > MAX_TOTAL {
                    return Err(format!(
                        "magazyn przekroczyłby limit {} MiB",
                        MAX_TOTAL / 1024 / 1024
                    ));
                }
                data.insert(key.to_owned(), v);
            }
        }
        self.dirty = true;
        Ok(())
    }

    /// Chwila następnego zapisu (zmiany czekają) albo `None`.
    pub(super) fn save_at(&self) -> Option<Instant> {
        self.dirty
            .then(|| self.saved.map_or_else(Instant::now, |t| t + SAVE_EVERY))
    }

    /// Zapis pliku, gdy są zmiany: plik tymczasowy, `fsync`, zmiana nazwy.
    pub(super) fn save(&mut self) -> Result<(), String> {
        if !self.dirty {
            return Ok(());
        }
        let (Some(path), Some(data)) = (&self.path, &self.data) else {
            return Ok(());
        };
        self.dirty = false;
        self.saved = Some(Instant::now());
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        }
        let body = serde_json::to_vec(data).map_err(|e| e.to_string())?;
        hejka_core::store::write_atomic_private(path, &body).map_err(|e| e.to_string())
    }
}

impl Session {
    pub(super) fn store_on(&self) -> bool {
        self.v3() && self.has("store")
    }

    /// Akcje `store-get`, `store-set`, `store-keys`.
    pub(super) fn store_action(&mut self, name: &str, args: &Value) -> Result<(), String> {
        if !self.store_on() {
            return Err("sieć bez funkcji „store” w protocol.features".into());
        }
        match name {
            "store-keys" => {
                let prefix = match args.get("prefix") {
                    None | Some(Value::Null) => "",
                    Some(Value::String(p)) if p.is_empty() || valid_key(p) => p.as_str(),
                    Some(_) => return Err("zły „prefix”".into()),
                };
                let keys = self.store.keys(prefix)?;
                let ev = self.event("store-keys", json!({ "prefix": prefix, "keys": keys }));
                self.queue.push_back(ev);
            }
            _ => {
                let key = args
                    .get("key")
                    .and_then(Value::as_str)
                    .filter(|k| valid_key(k))
                    .ok_or("zły „key”")?;
                if name == "store-set" {
                    let value = match args.get("value") {
                        None | Some(Value::Null) => None,
                        Some(Value::String(v)) => Some(v.clone()),
                        Some(_) => return Err("wartość musi być tekstem albo null".into()),
                    };
                    self.store.set(key, value)?;
                } else {
                    let value = self.store.get(key)?;
                    let ev = self.event("store", json!({ "key": key, "value": value }));
                    self.queue.push_back(ev);
                }
            }
        }
        Ok(())
    }

    /// Zapis magazynu (sprawy programu i koniec sesji); błąd – dziennik.
    pub(super) fn store_save(&mut self) {
        if let Err(e) = self.store.save() {
            eprintln!("wtyczka {}: zapis magazynu konta: {e}", self.cfg.plugin);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_and_limits() {
        assert!(valid_key("signal/session:42.1"));
        assert!(!valid_key(""));
        assert!(!valid_key("a b"));
        assert!(!valid_key(&"k".repeat(MAX_KEY + 1)));
        let dir = std::env::temp_dir().join(format!("hejka-store-{}", std::process::id()));
        let path = dir.join("p.json");
        let _ = std::fs::remove_dir_all(&dir);
        let mut s = AccountStore::new(Some(path.clone()));
        s.set("a/1", Some("x".into())).unwrap();
        s.set("a/2", Some("y".into())).unwrap();
        s.set("b", Some("z".into())).unwrap();
        assert_eq!(s.keys("a/").unwrap(), ["a/1", "a/2"]);
        assert!(s.set("big", Some("v".repeat(MAX_VALUE + 1))).is_err());
        s.set("b", None).unwrap();
        assert!(s.save_at().is_some());
        s.save().unwrap();
        assert!(s.save_at().is_none());
        let mut again = AccountStore::new(Some(path.clone()));
        assert_eq!(again.get("a/2").unwrap().as_deref(), Some("y"));
        assert_eq!(again.get("b").unwrap(), None);
        // Uszkodzony plik – magazyn niedostępny, plik zostaje.
        std::fs::write(&path, b"{nie json").unwrap();
        let mut bad = AccountStore::new(Some(path.clone()));
        assert!(bad.get("a/1").is_err());
        assert!(bad.set("c", Some("1".into())).is_err());
        assert_eq!(std::fs::read(&path).unwrap(), b"{nie json");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn total_limit() {
        let mut s = AccountStore::new(Some(std::env::temp_dir().join("hejka-nie-istnieje.json")));
        let v = "v".repeat(MAX_VALUE);
        let n = MAX_TOTAL / (MAX_VALUE + 8);
        for i in 0..n {
            s.set(&format!("k{i}"), Some(v.clone())).unwrap();
        }
        assert!(s.set("ponad", Some(v.clone())).is_err());
        // Zastąpienie istniejącego klucza mieści się w limicie.
        s.set("k0", Some(v)).unwrap();
    }
}
