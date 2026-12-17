//! Inne zdarzenia widoku „Powiadomienia” (etap 11, część C, ponad wzór).
//!
//! Prośba o autoryzację, jej cofnięcie, odebrany plik, zaproszenie do pokoju, „Daj mi znać”
//! (kontakt dostępny) i błąd połączenia konta. Lista do [`MAX_EVENTS`] zdarzeń, starsze niż
//! [`MAX_AGE`] wypadają; zapis atomowy do `events.json` w katalogu danych. Plik jest obcy: przy
//! odczycie sprawdzane są konta, adresy, długości i czasy; uszkodzony plik jest odkładany obok
//! ([`store::load_or_default`]).
//!
//! To samo zdarzenie (konto, rodzaj, adres) nieprzeczytane nie powtarza się – nowsze zastępuje starsze.
//!
//! Wpisy wtyczek (API 3, „źródła powiadomień”, wzór `NewsSource/*`) – rodzaj [`EventKind::News`] bez
//! konta (`account` = 0) z wtyczką, źródłem, tytułem i adresem `https://`; osobne limity
//! ([`MAX_NEWS_PER_SOURCE`], [`MAX_NEWS`]), więc wtyczka nie wypchnie zdarzeń kont.

use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::account::AccountId;
use crate::recent::{preview, valid_peer};
use crate::store::{self, Loaded, StoreError};

/// Nazwa pliku w katalogu danych.
pub const FILE: &str = "events.json";
/// Najwięcej zdarzeń.
pub const MAX_EVENTS: usize = 200;
/// Najstarsze zdarzenie (sekundy) – 30 dni.
pub const MAX_AGE: i64 = 30 * 24 * 3600;
/// Najwięcej wpisów jednego źródła wtyczki i wszystkich wpisów wtyczek.
pub const MAX_NEWS_PER_SOURCE: usize = 200;
pub const MAX_NEWS: usize = 1000;
/// Najdłuższy tytuł wpisu, nazwa źródła, adres i identyfikator źródła.
pub const MAX_NEWS_TITLE: usize = 200;
pub const MAX_NEWS_NAME: usize = 64;
pub const MAX_NEWS_URL: usize = 500;
pub const MAX_NEWS_SOURCE_ID: usize = 32;
/// Najdłuższy komunikat programu.
pub const MAX_NOTICE: usize = 300;

/// Rodzaj zdarzenia.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum EventKind {
    /// Prośba o autoryzację.
    Auth,
    /// Kontakt odrzucił albo cofnął autoryzację.
    AuthRevoked,
    /// Plik odebrany (pobrany).
    FileDone,
    /// Zaproszenie do pokoju.
    Invite,
    /// „Daj mi znać” – kontakt dostępny.
    Online,
    /// Błąd połączenia konta.
    Error,
    /// Wpis źródła powiadomień wtyczki (API 3).
    News,
    /// Komunikat programu (ostrzeżenie, wynik działania) – dawniej pasek w oknie głównym; bez konta.
    Notice,
}

/// Które rodzaje zdarzeń trafiają do widoku i do licznika (Ustawienia → Powiadomienia; domyślnie
/// wszystkie). Wyłączony rodzaj nie jest zapisywany, a zapisane wcześniej są ukryte i nie liczą się.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct EventKinds {
    pub auth: bool,
    pub auth_revoked: bool,
    pub file_done: bool,
    pub invite: bool,
    pub online: bool,
    pub error: bool,
    /// Wpisy wtyczek (źródła powiadomień).
    pub news: bool,
    /// Komunikaty programu.
    pub notice: bool,
}

impl Default for EventKinds {
    fn default() -> Self {
        Self {
            auth: true,
            auth_revoked: true,
            file_done: true,
            invite: true,
            online: true,
            error: true,
            news: true,
            notice: true,
        }
    }
}

impl EventKinds {
    pub fn allows(&self, kind: EventKind) -> bool {
        match kind {
            EventKind::Auth => self.auth,
            EventKind::AuthRevoked => self.auth_revoked,
            EventKind::FileDone => self.file_done,
            EventKind::Invite => self.invite,
            EventKind::Online => self.online,
            EventKind::Error => self.error,
            EventKind::News => self.news,
            EventKind::Notice => self.notice,
        }
    }
}

/// Zdarzenie.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct EventEntry {
    pub id: u64,
    pub account: u32,
    pub kind: EventKind,
    /// Adres kontaktu albo pokoju (dla błędu konta – pusty).
    #[serde(default)]
    pub jid: String,
    /// Opis (do [`crate::recent::PREVIEW_LEN`] znaków, bez znaków sterujących).
    #[serde(default)]
    pub text: String,
    /// Hasło pokoju z zaproszenia (tylko zaproszenie; do 256 znaków).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub password: Option<String>,
    pub time: i64,
    #[serde(default)]
    pub read: bool,
    /// Wpis wtyczki: wtyczka, źródło i jego nazwa, ikona (nazwa z `plugin.icons`), tytuł, adres.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub news: Option<News>,
}

/// Wpis źródła powiadomień wtyczki.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct News {
    pub plugin: String,
    pub source: String,
    pub source_name: String,
    #[serde(default)]
    pub icon: String,
    pub title: String,
    /// `https://…` albo pusty.
    #[serde(default)]
    pub url: String,
}

/// Identyfikator źródła: małe litery ASCII, cyfry, `-`, `_`, 1–[`MAX_NEWS_SOURCE_ID`].
pub fn valid_news_source(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= MAX_NEWS_SOURCE_ID
        && id
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'_')
}

/// Adres wpisu: pusty albo `https://` bez odstępów i znaków sterujących, do [`MAX_NEWS_URL`].
pub fn valid_news_url(url: &str) -> bool {
    url.is_empty()
        || (url.len() <= MAX_NEWS_URL
            && url.len() > "https://".len()
            && url
                .get(..8)
                .is_some_and(|p| p.eq_ignore_ascii_case("https://"))
            && !url.chars().any(|c| c.is_whitespace() || c.is_control()))
}

/// Tekst jednowierszowy: bez znaków sterujących, przycięty do `max` znaków.
fn line(t: &str, max: usize) -> String {
    t.chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(max)
        .collect()
}

impl News {
    /// Oczyszczony wpis; zła wtyczka, źródło, pusty tytuł albo zły adres – `None`.
    pub fn checked(&self) -> Option<News> {
        let n = News {
            plugin: self.plugin.clone(),
            source: self.source.clone(),
            source_name: line(&self.source_name, MAX_NEWS_NAME),
            icon: self.icon.clone(),
            title: line(&self.title, MAX_NEWS_TITLE),
            url: self.url.trim().to_owned(),
        };
        let icon_ok = n.icon.len() <= 64
            && n.icon
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_');
        (crate::settings::is_valid_addon_id(&n.plugin)
            && valid_news_source(&n.source)
            && !n.source_name.is_empty()
            && !n.title.is_empty()
            && icon_ok
            && valid_news_url(&n.url))
        .then_some(n)
    }
}

/// Lista zdarzeń, od najnowszego.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Events {
    #[serde(default)]
    items: Vec<EventEntry>,
    #[serde(default)]
    next_id: u64,
}

/// Najdłuższe hasło pokoju z zaproszenia.
const MAX_PASSWORD: usize = 256;

impl Events {
    pub fn load(path: &Path, known: &[AccountId], now: i64) -> Result<Loaded<Self>, StoreError> {
        let mut loaded: Loaded<Self> = store::load_or_default(path)?;
        loaded.value.sanitize(known, now);
        Ok(loaded)
    }

    pub fn save(&self, path: &Path) -> Result<(), StoreError> {
        store::save_json(path, self)
    }

    fn sanitize(&mut self, known: &[AccountId], now: i64) {
        let items = std::mem::take(&mut self.items);
        let mut max_id = 0;
        for mut e in items {
            if e.kind == EventKind::News || e.news.is_some() {
                // Wpis wtyczki: bez konta i adresu, wpis sprawdzony jak przy dodaniu.
                let Some(n) = e.news.as_ref().and_then(News::checked) else {
                    continue;
                };
                if e.kind != EventKind::News
                    || e.account != 0
                    || !e.jid.is_empty()
                    || self.items.iter().any(|x| x.id == e.id)
                {
                    continue;
                }
                e.news = Some(n);
                e.password = None;
                e.time = e.time.clamp(0, now);
                e.text = preview(&e.text);
                max_id = max_id.max(e.id);
                self.items.push(e);
                continue;
            }
            if e.kind == EventKind::Notice {
                // Komunikat programu: bez konta, adresu i hasła, tekst jednowierszowy.
                e.text = line(&e.text, MAX_NOTICE);
                if e.account != 0
                    || !e.jid.is_empty()
                    || e.text.is_empty()
                    || self.items.iter().any(|x| x.id == e.id)
                {
                    continue;
                }
                e.password = None;
                e.time = e.time.clamp(0, now);
                max_id = max_id.max(e.id);
                self.items.push(e);
                continue;
            }
            if self.items.len() >= MAX_EVENTS
                || !known.contains(&AccountId(e.account))
                || (e.kind != EventKind::Error && !valid_peer(&e.jid))
                || (e.kind == EventKind::Error && !e.jid.is_empty())
                || self.items.iter().any(|x| x.id == e.id)
            {
                continue;
            }
            e.time = e.time.clamp(0, now);
            e.text = preview(&e.text);
            if e.kind != EventKind::Invite
                || e.password
                    .as_ref()
                    .is_some_and(|p| p.len() > MAX_PASSWORD || p.chars().any(char::is_control))
            {
                e.password = None;
            }
            max_id = max_id.max(e.id);
            self.items.push(e);
        }
        self.items
            .sort_by(|a, b| b.time.cmp(&a.time).then(b.id.cmp(&a.id)));
        self.next_id = self.next_id.max(max_id);
        self.prune(now);
    }

    /// Usuwa zdarzenia starsze niż [`MAX_AGE`], ponad [`MAX_EVENTS`] zdarzeń kont i ponad limity
    /// wpisów wtyczek (najstarsze); `true` – coś usunięto.
    pub fn prune(&mut self, now: i64) -> bool {
        let before = self.items.len();
        self.items.retain(|e| now - e.time <= MAX_AGE);
        let (mut accounts, mut news) = (0usize, 0usize);
        let mut per: std::collections::HashMap<(String, String), usize> = Default::default();
        // Lista jest od najnowszego – liczymy od początku, nadmiar to najstarsze.
        self.items.retain(|e| match &e.news {
            None => {
                accounts += 1;
                accounts <= MAX_EVENTS
            }
            Some(n) => {
                news += 1;
                let c = per.entry((n.plugin.clone(), n.source.clone())).or_default();
                *c += 1;
                news <= MAX_NEWS && *c <= MAX_NEWS_PER_SOURCE
            }
        });
        self.items.len() != before
    }

    /// Komunikat programu (nieprzeczytany, na górze listy). Ten sam tekst nieprzeczytany – tylko
    /// nowszy czas (bez powtórzeń). Pusty – `None`.
    pub fn add_notice(&mut self, text: &str, now: i64) -> Option<u64> {
        let text = line(text, MAX_NOTICE);
        if text.is_empty() {
            return None;
        }
        let same = self
            .items
            .iter()
            .position(|e| e.kind == EventKind::Notice && !e.read && e.text == text);
        let entry = match same {
            Some(i) => {
                let mut e = self.items.remove(i);
                e.time = now;
                e
            }
            None => {
                self.next_id += 1;
                EventEntry {
                    id: self.next_id,
                    account: 0,
                    kind: EventKind::Notice,
                    jid: String::new(),
                    text,
                    password: None,
                    time: now,
                    read: false,
                    news: None,
                }
            }
        };
        let id = entry.id;
        self.items.insert(0, entry);
        self.prune(now);
        Some(id)
    }

    /// Wpis wtyczki (nieprzeczytany) z czasem `time` (przyszły – „teraz”). Ten sam wpis (wtyczka,
    /// źródło, tytuł, adres) już jest – bez zmian, jego numer (odświeżenie źródła nie robi z
    /// przeczytanego nowego). Zły wpis albo starszy niż [`MAX_AGE`] – `None`.
    pub fn add_news(&mut self, news: &News, text: &str, time: i64, now: i64) -> Option<u64> {
        let n = news.checked()?;
        let time = time.min(now);
        if now - time > MAX_AGE {
            return None;
        }
        if let Some(e) = self.items.iter().find(|e| {
            e.news.as_ref().is_some_and(|x| {
                x.plugin == n.plugin && x.source == n.source && x.title == n.title && x.url == n.url
            })
        }) {
            return Some(e.id);
        }
        self.next_id += 1;
        let entry = EventEntry {
            id: self.next_id,
            account: 0,
            kind: EventKind::News,
            jid: String::new(),
            text: preview(text),
            password: None,
            time,
            read: false,
            news: Some(n),
        };
        // Lista od najnowszego.
        let at = self
            .items
            .iter()
            .position(|e| e.time <= time)
            .unwrap_or(self.items.len());
        self.items.insert(at, entry);
        self.prune(now);
        self.get(self.next_id).map(|e| e.id)
    }

    /// Wpisy wtyczki (całej albo jednego źródła) – precz; `true` – coś usunięto.
    pub fn remove_news(&mut self, plugin: &str, source: Option<&str>) -> bool {
        let before = self.items.len();
        self.items.retain(|e| {
            !e.news
                .as_ref()
                .is_some_and(|n| n.plugin == plugin && source.is_none_or(|s| s == n.source))
        });
        self.items.len() != before
    }

    /// Dodaje zdarzenie (nieprzeczytane); to samo nieprzeczytane (konto, rodzaj, adres) – zastąpione.
    /// Zły adres – pominięte (`None`).
    pub fn add(
        &mut self,
        account: AccountId,
        kind: EventKind,
        jid: &str,
        text: &str,
        password: Option<&str>,
        now: i64,
    ) -> Option<u64> {
        if kind == EventKind::Error {
            if !jid.is_empty() {
                return None;
            }
        } else if !valid_peer(jid) {
            return None;
        }
        self.items
            .retain(|e| e.read || e.account != account.0 || e.kind != kind || e.jid != jid);
        self.next_id += 1;
        let password = password
            .filter(|p| {
                kind == EventKind::Invite
                    && p.len() <= MAX_PASSWORD
                    && !p.chars().any(char::is_control)
            })
            .map(str::to_owned);
        self.items.insert(
            0,
            EventEntry {
                id: self.next_id,
                account: account.0,
                kind,
                jid: jid.to_owned(),
                text: preview(text),
                password,
                time: now,
                read: false,
                news: None,
            },
        );
        self.prune(now);
        Some(self.next_id)
    }

    pub fn items(&self) -> &[EventEntry] {
        &self.items
    }

    pub fn get(&self, id: u64) -> Option<&EventEntry> {
        self.items.iter().find(|e| e.id == id)
    }

    /// Oznacza jako przeczytane; `true` – zmiana.
    pub fn mark_read(&mut self, id: u64) -> bool {
        match self.items.iter_mut().find(|e| e.id == id && !e.read) {
            Some(e) => {
                e.read = true;
                true
            }
            None => false,
        }
    }

    /// Zdarzenie obsłużone gdzie indziej (np. autoryzacja z paska, połączone konto) – przeczytane.
    pub fn mark_read_where(&mut self, account: AccountId, kind: EventKind, jid: &str) -> bool {
        let mut changed = false;
        for e in &mut self.items {
            if !e.read && e.account == account.0 && e.kind == kind && e.jid == jid {
                e.read = true;
                changed = true;
            }
        }
        changed
    }

    /// Wszystkie (albo jednego konta) przeczytane; `true` – zmiana.
    pub fn mark_all_read(&mut self, account: Option<AccountId>) -> bool {
        let mut changed = false;
        for e in &mut self.items {
            if !e.read && account.is_none_or(|a| a.0 == e.account) {
                e.read = true;
                changed = true;
            }
        }
        changed
    }

    pub fn remove(&mut self, id: u64) -> bool {
        let before = self.items.len();
        self.items.retain(|e| e.id != id);
        self.items.len() != before
    }

    /// „Usuń wszystko z widoku” – nieprzeczytane zostają.
    pub fn clear_read(&mut self) -> bool {
        let before = self.items.len();
        self.items.retain(|e| !e.read);
        self.items.len() != before
    }

    pub fn remove_account(&mut self, account: AccountId) -> bool {
        let before = self.items.len();
        self.items.retain(|e| e.account != account.0);
        self.items.len() != before
    }

    pub fn unread(&self) -> usize {
        self.items.iter().filter(|e| !e.read).count()
    }

    /// Nieodczytane zdarzenia rodzajów, które widać.
    pub fn unread_shown(&self, kinds: &EventKinds) -> usize {
        self.items
            .iter()
            .filter(|e| !e.read && kinds.allows(e.kind))
            .count()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn news(source: &str, title: &str, url: &str) -> News {
        News {
            plugin: "kanal".into(),
            source: source.into(),
            source_name: "Nowości".into(),
            icon: String::new(),
            title: title.into(),
            url: url.into(),
        }
    }

    #[test]
    fn plugin_news_items_are_checked_limited_and_kept() {
        let mut ev = Events::default();
        ev.add(A, EventKind::Auth, "ola@hejka.test", "Prośba", None, NOW)
            .unwrap();
        let a = ev
            .add_news(
                &news("rss", " Nowa\u{7} wersja ", "https://x.pl/1"),
                "opis",
                NOW - 10,
                NOW,
            )
            .unwrap();
        assert_eq!(
            ev.get(a).unwrap().news.as_ref().unwrap().title,
            "Nowa wersja"
        );
        assert_eq!(ev.get(a).unwrap().account, 0);
        // Ten sam wpis – ten sam numer, przeczytany zostaje przeczytany.
        assert!(ev.mark_read(a));
        assert_eq!(
            ev.add_news(&news("rss", "Nowa wersja", "https://x.pl/1"), "", NOW, NOW),
            Some(a)
        );
        assert_eq!(ev.unread(), 1);
        // Złe wpisy.
        for bad in [
            news("RSS", "t", ""),
            news("rss", "  ", ""),
            news("rss", "t", "http://x.pl"),
            news("rss", "t", "https://x.pl/a b"),
            News {
                plugin: "Zła".into(),
                ..news("rss", "t", "")
            },
        ] {
            assert!(ev.add_news(&bad, "", NOW, NOW).is_none(), "{bad:?}");
        }
        assert!(
            ev.add_news(&news("rss", "stary", ""), "", NOW - MAX_AGE - 1, NOW)
                .is_none()
        );
        // Przyszły czas – „teraz”.
        let f = ev
            .add_news(&news("rss", "jutro", ""), "", NOW + 999, NOW)
            .unwrap();
        assert_eq!(ev.get(f).unwrap().time, NOW);
        // Limit na źródło – wypadają najstarsze wpisy, zdarzenie konta zostaje.
        for i in 0..MAX_NEWS_PER_SOURCE + 5 {
            ev.add_news(
                &news("dużo", &format!("w{i}"), ""),
                "",
                NOW - 1000 + i as i64,
                NOW,
            );
        }
        let bad_source = |ev: &Events| {
            ev.items()
                .iter()
                .filter(|e| e.news.as_ref().is_some_and(|n| n.source == "dużo"))
                .count()
        };
        // „dużo” to zły identyfikator źródła (nie ASCII) – nic nie dodano.
        assert_eq!(bad_source(&ev), 0);
        for i in 0..MAX_NEWS_PER_SOURCE + 5 {
            ev.add_news(
                &news("duzo", &format!("w{i}"), ""),
                "",
                NOW - 1000 + i as i64,
                NOW,
            );
        }
        let n = ev
            .items()
            .iter()
            .filter(|e| e.news.as_ref().is_some_and(|n| n.source == "duzo"))
            .collect::<Vec<_>>();
        assert_eq!(n.len(), MAX_NEWS_PER_SOURCE);
        assert!(n.iter().all(|e| e.news.as_ref().unwrap().title != "w0"));
        assert!(ev.items().iter().any(|e| e.kind == EventKind::Auth));
        // Zapis i odczyt: wpis wtyczki bez konta przechodzi, podrobiony z kontem – nie.
        let mut raw = serde_json::to_value(&ev).unwrap();
        raw["items"][0]["account"] = serde_json::json!(5);
        let mut back: Events = serde_json::from_value(raw).unwrap();
        back.sanitize(&[A], NOW);
        assert_eq!(back.items().len(), ev.items().len() - 1);
        assert!(ev.remove_news("kanal", Some("duzo")));
        assert!(ev.remove_news("kanal", None));
        assert_eq!(ev.items().len(), 1);
    }

    const A: AccountId = AccountId(1);
    const NOW: i64 = 1_800_000_000;

    #[test]
    fn program_notices() {
        let mut ev = Events::default();
        let a = ev.add_notice(" Nie udało się\nzapisać ", NOW - 5).unwrap();
        assert_eq!(ev.get(a).unwrap().text, "Nie udało się zapisać");
        assert_eq!(
            (ev.get(a).unwrap().account, ev.get(a).unwrap().kind),
            (0, EventKind::Notice)
        );
        // Ten sam nieprzeczytany – ten sam wpis, nowszy czas; przeczytany – nowy wpis.
        assert_eq!(ev.add_notice("Nie udało się zapisać", NOW), Some(a));
        assert_eq!(ev.get(a).unwrap().time, NOW);
        assert_eq!(ev.items().len(), 1);
        ev.mark_read(a);
        assert_ne!(ev.add_notice("Nie udało się zapisać", NOW), Some(a));
        assert_eq!(ev.add_notice(" \u{7} ", NOW), None);
        let long = ev.add_notice(&"x".repeat(1000), NOW).unwrap();
        assert_eq!(ev.get(long).unwrap().text.chars().count(), MAX_NOTICE);
        // Odczyt z pliku: komunikat bez konta zostaje, z kontem albo adresem – nie.
        let mut bad = ev.clone();
        bad.items.push(EventEntry {
            id: 99,
            account: 1,
            kind: EventKind::Notice,
            jid: "x@y".into(),
            text: "zły".into(),
            password: Some("p".into()),
            time: NOW,
            read: false,
            news: None,
        });
        bad.sanitize(&[], NOW);
        assert_eq!(bad.items().len(), 3);
        assert!(
            bad.items()
                .iter()
                .all(|e| e.kind == EventKind::Notice && e.account == 0)
        );
        assert!(
            !EventKinds {
                notice: false,
                ..Default::default()
            }
            .allows(EventKind::Notice)
        );
    }

    #[test]
    fn add_replaces_unread_duplicate_and_validates() {
        let mut ev = Events::default();
        let a = ev
            .add(A, EventKind::Auth, "ola@hejka.test", "Prośba", None, NOW)
            .unwrap();
        let b = ev
            .add(A, EventKind::Auth, "ola@hejka.test", "Znowu", None, NOW + 1)
            .unwrap();
        assert_ne!(a, b);
        assert_eq!(ev.items().len(), 1);
        assert_eq!(ev.items()[0].text, "Znowu");
        // Przeczytane zostaje, nowe obok.
        assert!(ev.mark_read(b));
        ev.add(
            A,
            EventKind::Auth,
            "ola@hejka.test",
            "Trzecia",
            None,
            NOW + 2,
        );
        assert_eq!(ev.items().len(), 2);
        assert_eq!(ev.unread(), 1);
        // Złe adresy, hasło tylko przy zaproszeniu, opis bez znaków sterujących.
        assert!(
            ev.add(A, EventKind::Online, "zły adres", "", None, NOW)
                .is_none()
        );
        assert!(
            ev.add(A, EventKind::Error, "ola@hejka.test", "", None, NOW)
                .is_none()
        );
        let id = ev
            .add(
                A,
                EventKind::Online,
                "ewa@hejka.test",
                "a\u{7}b",
                Some("x"),
                NOW,
            )
            .unwrap();
        let e = ev.get(id).unwrap();
        assert_eq!(e.password, None);
        assert!(!e.text.contains('\u{7}'));
        let id = ev.add(
            A,
            EventKind::Invite,
            "kawa@conference.hejka.test",
            "",
            Some("tajne"),
            NOW,
        );
        assert_eq!(
            ev.get(id.unwrap()).unwrap().password.as_deref(),
            Some("tajne")
        );
        assert!(
            ev.add(A, EventKind::Error, "", "Złe hasło", None, NOW)
                .is_some()
        );
    }

    #[test]
    fn limits_age_and_read_marks() {
        let mut ev = Events::default();
        ev.add(
            A,
            EventKind::Online,
            "stara@hejka.test",
            "",
            None,
            NOW - MAX_AGE - 10,
        );
        for i in 0..MAX_EVENTS + 5 {
            ev.add(
                A,
                EventKind::Online,
                &format!("k{i}@hejka.test"),
                "",
                None,
                NOW,
            );
        }
        assert_eq!(ev.items().len(), MAX_EVENTS);
        assert!(ev.items().iter().all(|e| e.jid != "stara@hejka.test"));
        assert!(ev.mark_read_where(A, EventKind::Online, "k10@hejka.test"));
        assert!(!ev.mark_read_where(A, EventKind::Auth, "k11@hejka.test"));
        assert!(ev.clear_read());
        assert_eq!(ev.items().len(), MAX_EVENTS - 1);
        assert!(!ev.mark_all_read(Some(AccountId(2))));
        assert!(ev.mark_all_read(None));
        assert_eq!(ev.unread(), 0);
        assert!(ev.remove_account(A));
        assert!(ev.items().is_empty());
    }

    #[test]
    fn load_checks_foreign_file() {
        let dir = std::env::temp_dir().join(format!("hejka-events-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(FILE);
        let json = format!(
            r#"{{"items":[
              {{"id":5,"account":1,"kind":"auth","jid":"ola@hejka.test","text":"ok","time":{NOW}}},
              {{"id":5,"account":1,"kind":"online","jid":"dup@hejka.test","time":{NOW}}},
              {{"id":6,"account":9,"kind":"auth","jid":"obce@hejka.test","time":{NOW}}},
              {{"id":7,"account":1,"kind":"online","jid":"zły adres","time":{NOW}}},
              {{"id":8,"account":1,"kind":"error","jid":"","text":"x","time":{}}},
              {{"id":9,"account":1,"kind":"online","jid":"pass@hejka.test","password":"p","time":{NOW}}}
            ],"next_id":1}}"#,
            NOW + 1000
        );
        std::fs::write(&path, json).unwrap();
        let loaded = Events::load(&path, &[A], NOW).unwrap();
        let ev = loaded.value;
        let ids: Vec<u64> = ev.items().iter().map(|e| e.id).collect();
        assert_eq!(ids, vec![9, 8, 5]);
        assert_eq!(ev.get(8).unwrap().time, NOW);
        assert_eq!(ev.get(9).unwrap().password, None);
        // Nowe numery nie powtarzają starych.
        let mut ev = ev;
        assert_eq!(
            ev.add(A, EventKind::Online, "n@hejka.test", "", None, NOW),
            Some(10)
        );
        // Uszkodzony plik – odłożony obok, pusta lista.
        std::fs::write(&path, "{nie json").unwrap();
        let loaded = Events::load(&path, &[A], NOW).unwrap();
        assert!(loaded.value.items().is_empty());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn hidden_kinds_do_not_count() {
        let mut e = Events::default();
        e.add(A, EventKind::Online, "ola@x.pl", "", None, NOW)
            .unwrap();
        e.add(A, EventKind::Error, "", "błąd", None, NOW).unwrap();
        let all = EventKinds::default();
        assert_eq!(e.unread_shown(&all), 2);
        let no_online = EventKinds {
            online: false,
            ..all
        };
        assert!(!no_online.allows(EventKind::Online) && no_online.allows(EventKind::Error));
        assert_eq!(e.unread_shown(&no_online), 1);
        // Stary plik ustawień bez pola – wszystkie rodzaje; brakujące pole – włączone.
        let partial: EventKinds = serde_json::from_str(r#"{"invite": false}"#).unwrap();
        assert!(!partial.invite && partial.auth && partial.error);
    }
}
