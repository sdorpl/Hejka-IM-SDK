//! Hejka IM – rdzeń niezależny od interfejsu i systemu: model danych, ustawienia, konta
//! i bezpieczny zapis plików w katalogu danych użytkownika.

pub mod account;
pub mod archive;
pub mod channels;
pub mod contact;
pub mod contacts_io;
pub mod events;
pub mod jid;
pub mod media;
pub mod mp4_flat;
pub mod recent;
pub mod room;
pub mod roster;
pub mod roster_cache;
pub mod servers;
pub mod settings;
pub mod store;
pub mod uri;
pub mod vcard;
pub mod xmpp_ns;

use std::path::{Path, PathBuf};

use account::{AccountList, Secrets};
use settings::Settings;
use store::{Loaded, StoreError};

/// Katalog danych użytkownika (ustawienia, konta, później archiwum). Ścieżkę wybiera aplikacja:
/// na komputerze katalog danych systemu, w testach – katalog tymczasowy (`HEJKA_DATA_DIR`).
#[derive(Clone, Debug)]
pub struct DataDir {
    root: PathBuf,
}

impl DataDir {
    pub const SETTINGS: &'static str = "settings.json";
    pub const ACCOUNTS: &'static str = "accounts.json";
    pub const SECRETS: &'static str = "secrets.json";

    /// Otwiera katalog, zakładając go w razie potrzeby.
    pub fn open(root: impl Into<PathBuf>) -> Result<Self, StoreError> {
        let root = root.into();
        std::fs::create_dir_all(&root).map_err(|source| StoreError::Io {
            path: root.clone(),
            source,
        })?;
        Ok(Self { root })
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn path(&self, name: &str) -> PathBuf {
        self.root.join(name)
    }

    /// Ustawienia po [`Settings::sanitize`].
    pub fn load_settings(&self) -> Result<Loaded<Settings>, StoreError> {
        let mut loaded: Loaded<Settings> = store::load_or_default(&self.path(Self::SETTINGS))?;
        loaded.value.sanitize();
        Ok(loaded)
    }

    pub fn save_settings(&self, settings: &Settings) -> Result<(), StoreError> {
        store::save_json(&self.path(Self::SETTINGS), settings)
    }

    /// Konta po [`AccountList::sanitize`].
    pub fn load_accounts(&self) -> Result<Loaded<AccountList>, StoreError> {
        let mut loaded: Loaded<AccountList> = store::load_or_default(&self.path(Self::ACCOUNTS))?;
        loaded.value.sanitize();
        Ok(loaded)
    }

    pub fn save_accounts(&self, accounts: &AccountList) -> Result<(), StoreError> {
        store::save_json(&self.path(Self::ACCOUNTS), accounts)
    }

    /// Hasła tylko kont z listy `accounts`.
    pub fn load_secrets(&self, accounts: &AccountList) -> Result<Loaded<Secrets>, StoreError> {
        let mut loaded: Loaded<Secrets> = store::load_or_default(&self.path(Self::SECRETS))?;
        loaded.value.retain_accounts(accounts);
        Ok(loaded)
    }

    pub fn save_secrets(&self, secrets: &Secrets) -> Result<(), StoreError> {
        store::save_json_private(&self.path(Self::SECRETS), secrets)
    }
}

/// Pusty katalog tymczasowy dla testu (nigdy katalog danych użytkownika).
#[cfg(test)]
pub(crate) fn test_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir()
        .join("hejka-core-tests")
        .join(format!("{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[cfg(test)]
mod tests {
    use super::*;
    use account::{AccountDraft, Secret};

    #[test]
    fn data_dir_round_trip() {
        let dir = DataDir::open(test_dir("data-dir").join("nowy")).unwrap();
        let mut settings = dir.load_settings().unwrap().value;
        assert_eq!(settings, Settings::default());
        settings.show_offline = false;
        dir.save_settings(&settings).unwrap();
        assert!(!dir.load_settings().unwrap().value.show_offline);

        let mut accounts = AccountList::default();
        let draft = AccountDraft {
            jid: "jan@example.org".into(),
            ..Default::default()
        };
        let id = accounts.add(&draft).unwrap();
        dir.save_accounts(&accounts).unwrap();
        let mut secrets = Secrets::default();
        secrets.set_password(id, Secret::new("haslo".into()).unwrap());
        dir.save_secrets(&secrets).unwrap();

        let accounts = dir.load_accounts().unwrap().value;
        let secrets = dir.load_secrets(&accounts).unwrap().value;
        assert_eq!(secrets.password(id).unwrap().expose(), "haslo");
        // Hasło nie trafia do pliku kont.
        let body = std::fs::read_to_string(dir.path(DataDir::ACCOUNTS)).unwrap();
        assert!(!body.contains("haslo"));
    }

    #[test]
    fn corrupt_settings_fall_back_to_defaults() {
        let dir = DataDir::open(test_dir("data-dir-corrupt")).unwrap();
        std::fs::write(dir.path(DataDir::SETTINGS), b"\xff\xfe").unwrap();
        let loaded = dir.load_settings().unwrap();
        assert_eq!(loaded.value, Settings::default());
        assert!(loaded.quarantined.is_some());
    }
}
