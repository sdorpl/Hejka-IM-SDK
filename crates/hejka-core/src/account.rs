//! Konta komunikatora. Model od początku zakłada wiele kont naraz (`accounts.json`),
//! hasła są osobno (`secrets.json`, plik tylko dla właściciela) i nie trafiają do logów.

use std::collections::BTreeMap;
use std::fmt;

use serde::{Deserialize, Serialize};

use crate::jid::{self, JidError};

/// Największa liczba kont.
pub const MAX_ACCOUNTS: usize = 32;
/// Największa długość hasła w bajtach.
pub const MAX_PASSWORD: usize = 1024;
/// Zasób nadawany nowym kontom.
pub const DEFAULT_RESOURCE: &str = "Hejka";

/// Szyfrowanie połączenia konta.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TlsMode {
    /// STARTTLS na zwykłym porcie.
    #[default]
    StartTls,
    /// TLS od początku połączenia (zwykle port 5223).
    Direct,
    /// Bez szyfrowania – tylko serwer na tym komputerze (testy).
    None,
}

/// Stały identyfikator konta (nie zmienia się przy zmianie kolejności ani JID).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct AccountId(pub u32);

/// Konto Jabber zapisane w `accounts.json`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Account {
    pub id: AccountId,
    pub jid: String,
    #[serde(default = "default_resource")]
    pub resource: String,
    #[serde(default)]
    pub priority: i8,
    /// Serwer podany ręcznie zamiast odczytu z DNS (SRV).
    #[serde(default)]
    pub host: Option<String>,
    #[serde(default)]
    pub port: Option<u16>,
    #[serde(default = "yes")]
    pub auto_connect: bool,
    #[serde(default)]
    pub tls: TlsMode,
    /// Sieć z wtyczki protokołowej (identyfikator wtyczki, np. `gg`); brak – Jabber/XMPP.
    /// Adres konta ma wtedy postać `identyfikator@domena-sieci`, a `host`/`port` – serwer
    /// podany ręcznie zamiast domyślnego wtyczki.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub protocol: Option<String>,
}

fn default_resource() -> String {
    DEFAULT_RESOURCE.to_owned()
}

fn yes() -> bool {
    true
}

/// Dane konta z formularza – przed walidacją. Nieznane pola są błędem (dane z okna).
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AccountDraft {
    pub jid: String,
    #[serde(default)]
    pub resource: String,
    #[serde(default)]
    pub priority: i8,
    #[serde(default)]
    pub host: Option<String>,
    #[serde(default)]
    pub port: Option<u16>,
    #[serde(default = "yes")]
    pub auto_connect: bool,
    #[serde(default)]
    pub tls: TlsMode,
    #[serde(default)]
    pub protocol: Option<String>,
}

/// Błąd operacji na kontach – tekst do pokazania użytkownikowi.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AccountError {
    Jid(JidError),
    Duplicate,
    TooMany,
    NotFound,
    BadPort,
    PlainNotLocal,
    BadPassword(&'static str),
    BadProtocol,
}

impl fmt::Display for AccountError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Jid(e) => e.fmt(f),
            Self::Duplicate => f.write_str("Takie konto już istnieje"),
            Self::TooMany => write!(f, "Można mieć najwyżej {MAX_ACCOUNTS} kont"),
            Self::NotFound => f.write_str("Nie ma takiego konta"),
            Self::BadPort => f.write_str("Port musi być liczbą od 1 do 65535"),
            Self::PlainNotLocal => f.write_str(
                "Połączenie bez szyfrowania jest dozwolone tylko z serwerem na tym komputerze",
            ),
            Self::BadPassword(why) => f.write_str(why),
            Self::BadProtocol => f.write_str("Nieznana sieć konta"),
        }
    }
}

impl std::error::Error for AccountError {}

impl From<JidError> for AccountError {
    fn from(e: JidError) -> Self {
        Self::Jid(e)
    }
}

impl AccountDraft {
    /// Sprawdza dane i daje gotowe konto o podanym identyfikatorze.
    fn validate(&self, id: AccountId) -> Result<Account, AccountError> {
        let jid = jid::normalize_bare(&self.jid)?;
        let resource = match self.resource.trim() {
            "" => default_resource(),
            r => {
                jid::check_resource(r)?;
                r.to_owned()
            }
        };
        let host = match self.host.as_deref().map(str::trim) {
            None | Some("") => None,
            Some(h) => Some(jid::normalize_domain(h)?),
        };
        if self.port == Some(0) {
            return Err(AccountError::BadPort);
        }
        let local = host.as_deref().is_some_and(|h| {
            h == "localhost"
                || h.parse::<std::net::Ipv4Addr>()
                    .is_ok_and(|ip| ip.is_loopback())
        });
        let protocol = match self.protocol.as_deref().map(str::trim) {
            None | Some("") => None,
            Some(p) if crate::settings::is_valid_addon_id(p) => Some(p.to_owned()),
            Some(_) => return Err(AccountError::BadProtocol),
        };
        // Szyfrowanie konta sieci z wtyczki ustala wtyczka (serwer lokalny – bez TLS).
        if protocol.is_none() && self.tls == TlsMode::None && !local {
            return Err(AccountError::PlainNotLocal);
        }
        Ok(Account {
            id,
            jid,
            resource,
            priority: self.priority,
            host,
            port: self.port,
            auto_connect: self.auto_connect,
            tls: self.tls,
            protocol,
        })
    }
}

impl Account {
    fn to_draft(&self) -> AccountDraft {
        AccountDraft {
            jid: self.jid.clone(),
            resource: self.resource.clone(),
            priority: self.priority,
            host: self.host.clone(),
            port: self.port,
            auto_connect: self.auto_connect,
            tls: self.tls,
            protocol: self.protocol.clone(),
        }
    }

    /// Dane konta jako szkic formularza (do edycji).
    pub fn draft(&self) -> AccountDraft {
        self.to_draft()
    }
}

/// Lista kont w kolejności wyświetlania (`accounts.json`).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AccountList {
    #[serde(default)]
    accounts: Vec<Account>,
}

impl AccountList {
    pub fn accounts(&self) -> &[Account] {
        &self.accounts
    }

    pub fn get(&self, id: AccountId) -> Option<&Account> {
        self.accounts.iter().find(|a| a.id == id)
    }

    /// Porządkuje listę wczytaną z pliku: odrzuca wpisy nieprawidłowe, powtórzone (ten sam
    /// identyfikator albo JID) i ponad limit. Zwraca liczbę odrzuconych wpisów.
    pub fn sanitize(&mut self) -> usize {
        let before = self.accounts.len();
        let mut kept: Vec<Account> = Vec::with_capacity(before.min(MAX_ACCOUNTS));
        for acc in self.accounts.drain(..) {
            if kept.len() >= MAX_ACCOUNTS {
                break;
            }
            let Ok(valid) = acc.to_draft().validate(acc.id) else {
                continue;
            };
            if kept
                .iter()
                .any(|k| k.id == valid.id || k.jid.eq_ignore_ascii_case(&valid.jid))
            {
                continue;
            }
            kept.push(valid);
        }
        self.accounts = kept;
        before - self.accounts.len()
    }

    /// Dodaje konto na końcu listy.
    pub fn add(&mut self, draft: &AccountDraft) -> Result<AccountId, AccountError> {
        if self.accounts.len() >= MAX_ACCOUNTS {
            return Err(AccountError::TooMany);
        }
        let next = self
            .accounts
            .iter()
            .map(|a| a.id.0)
            .max()
            .map_or(1, |m| m.saturating_add(1));
        let account = draft.validate(AccountId(next))?;
        if self.find_jid(&account.jid).is_some() {
            return Err(AccountError::Duplicate);
        }
        self.accounts.push(account);
        Ok(AccountId(next))
    }

    /// Zmienia dane konta (identyfikator i miejsce na liście zostają).
    pub fn update(&mut self, id: AccountId, draft: &AccountDraft) -> Result<(), AccountError> {
        let account = draft.validate(id)?;
        if self.find_jid(&account.jid).is_some_and(|other| other != id) {
            return Err(AccountError::Duplicate);
        }
        let slot = self
            .accounts
            .iter_mut()
            .find(|a| a.id == id)
            .ok_or(AccountError::NotFound)?;
        *slot = account;
        Ok(())
    }

    /// Przesuwa konto o jedno miejsce w górę albo w dół listy. `false` – już na brzegu.
    pub fn move_by_one(&mut self, id: AccountId, up: bool) -> Result<bool, AccountError> {
        let pos = self
            .accounts
            .iter()
            .position(|a| a.id == id)
            .ok_or(AccountError::NotFound)?;
        let other = if up {
            pos.checked_sub(1)
        } else {
            Some(pos + 1).filter(|p| *p < self.accounts.len())
        };
        let Some(other) = other else { return Ok(false) };
        self.accounts.swap(pos, other);
        Ok(true)
    }

    pub fn remove(&mut self, id: AccountId) -> Result<Account, AccountError> {
        let pos = self
            .accounts
            .iter()
            .position(|a| a.id == id)
            .ok_or(AccountError::NotFound)?;
        Ok(self.accounts.remove(pos))
    }

    fn find_jid(&self, jid: &str) -> Option<AccountId> {
        self.accounts
            .iter()
            .find(|a| a.jid.eq_ignore_ascii_case(jid))
            .map(|a| a.id)
    }
}

/// Sekret (hasło). `Debug` go nie pokazuje, więc nie wycieknie do logów.
#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Secret(String);

impl Secret {
    pub fn new(value: String) -> Result<Self, AccountError> {
        if value.len() > MAX_PASSWORD {
            return Err(AccountError::BadPassword("Hasło jest za długie"));
        }
        if value.contains('\0') {
            return Err(AccountError::BadPassword("Hasło zawiera niedozwolony znak"));
        }
        Ok(Self(value))
    }

    pub fn expose(&self) -> &str {
        &self.0
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Secret(***)")
    }
}

/// Hasła kont (`secrets.json`).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Secrets {
    #[serde(default)]
    passwords: BTreeMap<AccountId, Secret>,
    /// Hasło serwera pośredniczącego (proxy).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    proxy: Option<Secret>,
    /// Hasła skrzynek pocztowych źródeł powiadomień (identyfikator źródła → hasło).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    mail: BTreeMap<String, Secret>,
}

impl Secrets {
    pub fn password(&self, id: AccountId) -> Option<&Secret> {
        self.passwords.get(&id).filter(|s| !s.is_empty())
    }

    /// Ustawia hasło; puste hasło usuwa wpis (konto bez zapamiętanego hasła).
    pub fn set_password(&mut self, id: AccountId, secret: Secret) {
        if secret.is_empty() {
            self.passwords.remove(&id);
        } else {
            self.passwords.insert(id, secret);
        }
    }

    pub fn proxy_password(&self) -> Option<&Secret> {
        self.proxy.as_ref().filter(|s| !s.is_empty())
    }

    /// Ustawia hasło pośrednika; puste usuwa.
    pub fn set_proxy_password(&mut self, secret: Secret) {
        self.proxy = (!secret.is_empty()).then_some(secret);
    }

    /// Hasło skrzynki źródła powiadomień `source`.
    pub fn mail_password(&self, source: &str) -> Option<&Secret> {
        self.mail.get(source).filter(|s| !s.is_empty())
    }

    /// Ustawia hasło skrzynki; puste usuwa. Najwyżej 64 skrzynki.
    pub fn set_mail_password(&mut self, source: &str, secret: Secret) {
        if secret.is_empty() {
            self.mail.remove(source);
        } else if self.mail.len() < 64 || self.mail.contains_key(source) {
            self.mail.insert(source.to_owned(), secret);
        }
    }

    /// Zostawia hasła tylko istniejących skrzynek.
    pub fn retain_mail(&mut self, keep: impl Fn(&str) -> bool) {
        self.mail.retain(|k, _| keep(k));
    }

    /// Usuwa hasła kont, których nie ma na liście, i hasła niespełniające limitów.
    pub fn retain_accounts(&mut self, list: &AccountList) {
        self.passwords.retain(|id, s| {
            list.get(*id).is_some() && s.0.len() <= MAX_PASSWORD && !s.0.contains('\0')
        });
        if self
            .proxy
            .as_ref()
            .is_some_and(|s| s.0.len() > MAX_PASSWORD || s.0.contains('\0'))
        {
            self.proxy = None;
        }
        self.mail.retain(|k, s| {
            crate::events::valid_news_source(k) && s.0.len() <= MAX_PASSWORD && !s.0.contains('\0')
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn draft(jid: &str) -> AccountDraft {
        AccountDraft {
            jid: jid.into(),
            auto_connect: true,
            ..Default::default()
        }
    }

    #[test]
    fn protocol_accounts() {
        let mut list = AccountList::default();
        let gg = AccountDraft {
            jid: "12345@gg".into(),
            protocol: Some("gg".into()),
            host: Some("127.0.0.1".into()),
            port: Some(18074),
            ..Default::default()
        };
        let id = list.add(&gg).unwrap();
        let acc = list.get(id).unwrap();
        assert_eq!(acc.protocol.as_deref(), Some("gg"));
        assert_eq!(acc.draft().protocol.as_deref(), Some("gg"));
        // Zapis i odczyt; konto XMPP nie ma pola w pliku.
        let json = serde_json::to_string(&list).unwrap();
        let back: AccountList = serde_json::from_str(&json).unwrap();
        assert_eq!(back, list);
        list.add(&draft("jan@example.org")).unwrap();
        assert!(
            !serde_json::to_string(&list.accounts()[1])
                .unwrap()
                .contains("protocol")
        );
        let bad = AccountDraft {
            protocol: Some("../gg".into()),
            ..gg
        };
        assert_eq!(list.add(&bad), Err(AccountError::BadProtocol));
    }

    #[test]
    fn add_update_remove() {
        let mut list = AccountList::default();
        let a = list.add(&draft("jan@Example.org")).unwrap();
        let b = list.add(&draft("ola@example.org")).unwrap();
        assert_ne!(a, b);
        assert_eq!(list.get(a).unwrap().jid, "jan@example.org");
        assert_eq!(list.get(a).unwrap().resource, DEFAULT_RESOURCE);
        assert_eq!(
            list.add(&draft("JAN@example.org")),
            Err(AccountError::Duplicate)
        );
        assert_eq!(
            list.update(b, &draft("jan@example.org")),
            Err(AccountError::Duplicate)
        );
        let mut d = draft("ola@example.org");
        d.port = Some(0);
        assert_eq!(list.update(b, &d), Err(AccountError::BadPort));
        d.port = Some(5223);
        d.host = Some("XMPP.example.org".into());
        list.update(b, &d).unwrap();
        assert_eq!(
            list.get(b).unwrap().host.as_deref(),
            Some("xmpp.example.org")
        );
        list.remove(a).unwrap();
        assert_eq!(list.remove(a), Err(AccountError::NotFound));
        // Identyfikator nie wraca po usunięciu ostatniego – rośnie od największego.
        let c = list.add(&draft("ewa@example.org")).unwrap();
        assert!(c > b);
    }

    #[test]
    fn draft_from_window_rejects_unknown_fields() {
        assert!(serde_json::from_str::<AccountDraft>(r#"{"jid":"a@b.c","admin":true}"#).is_err());
        let d: AccountDraft = serde_json::from_str(r#"{"jid":"a@b.c"}"#).unwrap();
        assert!(d.auto_connect);
    }

    #[test]
    fn plaintext_only_local_and_moving() {
        let mut list = AccountList::default();
        let mut d = draft("jan@example.org");
        d.tls = TlsMode::None;
        assert_eq!(list.add(&d), Err(AccountError::PlainNotLocal));
        d.host = Some("example.org".into());
        assert_eq!(list.add(&d), Err(AccountError::PlainNotLocal));
        d.host = Some("127.0.0.1".into());
        let a = list.add(&d).unwrap();
        let b = list.add(&draft("ola@example.org")).unwrap();
        assert_eq!(list.move_by_one(a, true), Ok(false));
        assert_eq!(list.move_by_one(a, false), Ok(true));
        assert_eq!(list.accounts()[0].id, b);
        assert_eq!(list.move_by_one(a, false), Ok(false));
        // Plik ze zmienionym ręcznie trybem – wpis odrzucony przy porządkowaniu.
        let mut bad: AccountList = serde_json::from_str(
            r#"{"accounts":[{"id":1,"jid":"a@example.org","tls":"none","host":"example.org"}]}"#,
        )
        .unwrap();
        assert_eq!(bad.sanitize(), 1);
    }

    #[test]
    fn limit_of_accounts() {
        let mut list = AccountList::default();
        for i in 0..MAX_ACCOUNTS {
            list.add(&draft(&format!("u{i}@example.org"))).unwrap();
        }
        assert_eq!(
            list.add(&draft("x@example.org")),
            Err(AccountError::TooMany)
        );
    }

    #[test]
    fn sanitize_drops_bad_entries_from_file() {
        let json = r#"{"accounts":[
            {"id":1,"jid":"jan@example.org"},
            {"id":1,"jid":"inny@example.org"},
            {"id":2,"jid":"to nie jid"},
            {"id":3,"jid":"JAN@example.org"},
            {"id":4,"jid":"ola@example.org","port":0},
            {"id":5,"jid":"ewa@example.org","resource":"Dom","priority":-5}
        ]}"#;
        let mut list: AccountList = serde_json::from_str(json).unwrap();
        assert_eq!(list.sanitize(), 4);
        let jids: Vec<_> = list.accounts().iter().map(|a| a.jid.as_str()).collect();
        assert_eq!(jids, ["jan@example.org", "ewa@example.org"]);
        assert_eq!(list.get(AccountId(5)).unwrap().priority, -5);
    }

    #[test]
    fn secret_is_masked_and_validated() {
        let s = Secret::new("tajne".into()).unwrap();
        assert_eq!(format!("{s:?}"), "Secret(***)");
        let mut secrets = Secrets::default();
        secrets.set_password(AccountId(1), s);
        assert!(!format!("{secrets:?}").contains("tajne"));
        assert!(Secret::new("a\0b".into()).is_err());
        assert!(Secret::new("x".repeat(MAX_PASSWORD + 1)).is_err());
    }

    #[test]
    fn secrets_round_trip_and_retain() {
        let mut list = AccountList::default();
        let id = list.add(&draft("jan@example.org")).unwrap();
        let mut secrets = Secrets::default();
        secrets.set_password(id, Secret::new("haslo".into()).unwrap());
        secrets.set_password(AccountId(99), Secret::new("stare".into()).unwrap());
        let json = serde_json::to_string(&secrets).unwrap();
        let mut back: Secrets = serde_json::from_str(&json).unwrap();
        back.retain_accounts(&list);
        assert_eq!(back.password(id).unwrap().expose(), "haslo");
        assert!(back.password(AccountId(99)).is_none());
        back.set_password(id, Secret::default());
        assert!(back.password(id).is_none());
    }
}
