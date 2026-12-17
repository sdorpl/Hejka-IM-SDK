//! Ostatnie rozmowy i trwałe nieprzeczytane (etap 11, ponad wzór).
//!
//! Na każde konto lista do [`MAX_PER_ACCOUNT`] rozmów (kontakt, pokój, wiadomość prywatna w pokoju):
//! czas, kierunek i początek ostatniej wiadomości oraz liczba nieprzeczytanych. Lista jest
//! aktualizowana przy każdej wiadomości (bez czytania archiwum) i zapisywana atomowo do jednego
//! pliku (`recent.json` w katalogu danych). Plik jest obcy: przy odczycie sprawdzane są adresy,
//! długości, liczby i czasy; uszkodzony plik jest odkładany obok ([`store::load_or_default`]),
//! a lista – odbudowywana z końców plików archiwum ([`Recent::rebuild`]).
//!
//! Wpisy z nieprzeczytanymi nie wypadają z listy przed przeczytanymi; razem nieprzeczytanych
//! rozmów jest najwyżej [`MAX_UNREAD_PEERS`].

use std::collections::BTreeMap;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::account::AccountId;
use crate::archive::{Entry, Kind};
use crate::jid;
use crate::store::{self, Loaded, StoreError};

/// Nazwa pliku w katalogu danych.
pub const FILE: &str = "recent.json";
/// Najwięcej rozmów na konto.
pub const MAX_PER_ACCOUNT: usize = 200;
/// Najwięcej rozmów z nieprzeczytanymi (wszystkie konta).
pub const MAX_UNREAD_PEERS: usize = 1000;
/// Największy licznik nieprzeczytanych jednej rozmowy.
pub const MAX_COUNT: u32 = 9999;
/// Najdłuższy początek ostatniej wiadomości (znaki).
pub const PREVIEW_LEN: usize = 120;
/// Najwięcej kont w pliku.
pub const MAX_ACCOUNTS: usize = 256;
/// Najdłuższy adres rozmowy (z zasobem – wiadomość prywatna w pokoju).
pub const MAX_JID: usize = 3071;

/// Rodzaj rozmowy.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RecentKind {
    /// Rozmowa z kontaktem.
    #[default]
    Chat,
    /// Pokój rozmów.
    Room,
    /// Wiadomość prywatna w pokoju (`pokój/pseudonim`).
    Private,
}

/// Rozmowa na liście.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecentEntry {
    pub jid: String,
    #[serde(default)]
    pub kind: RecentKind,
    /// Czas ostatniej wiadomości (uniksowy, UTC, s).
    pub time: i64,
    /// Ostatnia wiadomość wysłana przez nas.
    #[serde(default)]
    pub outgoing: bool,
    /// Początek ostatniej wiadomości (pusty – bez zapisu rozmów w archiwum). W pokoju – z nadawcą.
    #[serde(default)]
    pub preview: String,
    /// Nieprzeczytane wiadomości (w pokoju – tylko ze wzmianką albo prywatne).
    #[serde(default)]
    pub unread: u32,
    /// Pokój: nowe wiadomości bez wzmianki (sam znak, bez liczby).
    #[serde(default)]
    pub fresh: bool,
    /// Czas pierwszej i ostatniej nieprzeczytanej (0 – brak).
    #[serde(default)]
    pub unread_first: i64,
    #[serde(default)]
    pub unread_last: i64,
}

impl RecentEntry {
    /// Rozmowa ma coś nowego (licznik albo znak „nowe” w pokoju).
    pub fn is_unread(&self) -> bool {
        self.unread > 0 || self.fresh
    }

    fn clear_unread(&mut self) -> bool {
        let was = self.is_unread();
        self.unread = 0;
        self.fresh = false;
        self.unread_first = 0;
        self.unread_last = 0;
        was
    }
}

/// Jak nowa wiadomość zmienia nieprzeczytane.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Bump {
    /// Bez zmian (np. wiadomość oglądana od razu albo historia pokoju).
    None,
    /// Licznik +1.
    Count,
    /// Pokój: sam znak „nowe”.
    Mark,
}

/// Nowa wiadomość do zapisania na liście.
#[derive(Clone, Copy, Debug)]
pub struct Note<'a> {
    pub kind: RecentKind,
    pub time: i64,
    pub outgoing: bool,
    /// Treść (`None` – bez zapisu rozmów: zostaje sam adres i czas).
    pub body: Option<&'a str>,
    /// Nadawca w pokoju (pseudonim), dopisywany przed treścią.
    pub sender: &'a str,
    pub bump: Bump,
}

/// Ostatnie rozmowy wszystkich kont.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Recent {
    /// Konto → rozmowy od najnowszej.
    accounts: BTreeMap<u32, Vec<RecentEntry>>,
}

/// Adres rozmowy z pliku albo sieci: `nazwa@domena` (albo sama domena) z opcjonalnym zasobem.
pub fn valid_peer(peer: &str) -> bool {
    if peer.is_empty()
        || peer.len() > MAX_JID
        || peer.chars().any(|c| c.is_whitespace() || c.is_control())
    {
        return false;
    }
    let (bare, resource) = match peer.split_once('/') {
        Some((b, r)) => (b, Some(r)),
        None => (peer, None),
    };
    if resource.is_some_and(|r| jid::check_resource(r).is_err()) {
        return false;
    }
    if bare.contains('@') {
        jid::normalize_bare(bare).is_ok()
    } else {
        jid::normalize_domain(bare).is_ok()
    }
}

/// Znaczniki obrazków sieci z wtyczki (`{image:<SHA-1>.<rozszerzenie>}`, API 3 `images`) jako
/// „[obrazek]” – podgląd, powiadomienie i dymek nie pokazują nazwy pliku z katalogu danych.
pub fn image_marks_as_text(body: &str) -> String {
    const OPEN: &str = "{image:";
    let mut out = String::with_capacity(body.len());
    let mut rest = body;
    while let Some(at) = rest.find(OPEN) {
        out.push_str(&rest[..at]);
        let after = &rest[at + OPEN.len()..];
        let name = after.split_once('}').map(|(n, _)| n);
        match name.filter(|n| is_image_name(n)) {
            Some(n) => {
                out.push_str("[obrazek]");
                rest = &after[n.len() + 1..];
            }
            None => {
                out.push_str(OPEN);
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

/// Nazwa obrazka w katalogu danych: 40 znaków szesnastkowych i rozszerzenie rodzaju obrazka.
fn is_image_name(n: &str) -> bool {
    n.split_once('.').is_some_and(|(hash, ext)| {
        hash.len() == 40
            && hash.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
            && matches!(ext, "png" | "jpg" | "gif" | "webp")
    })
}

/// Początek wiadomości: jeden wiersz bez znaków sterujących, do [`PREVIEW_LEN`] znaków; znaczniki
/// obrazków – „[obrazek]”.
pub fn preview(body: &str) -> String {
    let one_line: String = image_marks_as_text(body)
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    let squeezed = one_line.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut out: String = squeezed.chars().take(PREVIEW_LEN).collect();
    if squeezed.chars().count() > PREVIEW_LEN {
        out.pop();
        out.push('…');
    }
    out
}

impl Recent {
    /// Wczytuje listę z `path`. Wpisy nieznanych kont i błędne – pomijane; czasy z przyszłości –
    /// przycinane do `now`; `keep_unread == false` – liczniki zerowane (opcja „Pamiętaj
    /// nieprzeczytane po zamknięciu programu”). Uszkodzony plik – odłożony obok, lista pusta
    /// (`quarantined` – do komunikatu i odbudowy z archiwum).
    pub fn load(
        path: &Path,
        known: &[AccountId],
        keep_unread: bool,
        now: i64,
    ) -> Result<Loaded<Self>, StoreError> {
        let mut loaded: Loaded<Self> = store::load_or_default(path)?;
        loaded.value.sanitize(known, keep_unread, now);
        Ok(loaded)
    }

    pub fn save(&self, path: &Path) -> Result<(), StoreError> {
        store::save_json(path, self)
    }

    fn sanitize(&mut self, known: &[AccountId], keep_unread: bool, now: i64) {
        let accounts = std::mem::take(&mut self.accounts);
        for (account, entries) in accounts.into_iter().take(MAX_ACCOUNTS) {
            if !known.contains(&AccountId(account)) {
                continue;
            }
            let mut clean: Vec<RecentEntry> = Vec::new();
            for mut e in entries {
                if !valid_peer(&e.jid) || clean.iter().any(|c| c.jid == e.jid) {
                    continue;
                }
                e.time = e.time.clamp(0, now);
                e.preview = preview(&e.preview);
                e.unread = e.unread.min(MAX_COUNT);
                if e.kind != RecentKind::Room {
                    e.fresh = false;
                }
                if !keep_unread || !e.is_unread() {
                    e.clear_unread();
                } else {
                    e.unread_last = e.unread_last.clamp(0, now);
                    e.unread_first = e.unread_first.clamp(0, e.unread_last);
                }
                clean.push(e);
                if clean.len() >= MAX_PER_ACCOUNT {
                    break;
                }
            }
            clean.sort_by(|a, b| b.time.cmp(&a.time).then(a.jid.cmp(&b.jid)));
            if !clean.is_empty() {
                self.accounts.insert(account, clean);
            }
        }
        self.trim_unread();
    }

    /// Nowa wiadomość w rozmowie: wpis na górę listy (nowy albo przeniesiony). Zwraca `false`, gdy
    /// adres jest nieprawidłowy (nic nie zapisano).
    pub fn note(&mut self, account: AccountId, peer: &str, n: Note<'_>) -> bool {
        if !valid_peer(peer) {
            return false;
        }
        let list = self.accounts.entry(account.0).or_default();
        let mut e = match list.iter().position(|e| e.jid == peer) {
            Some(i) => list.remove(i),
            None => RecentEntry {
                jid: peer.to_owned(),
                kind: n.kind,
                time: 0,
                outgoing: false,
                preview: String::new(),
                unread: 0,
                fresh: false,
                unread_first: 0,
                unread_last: 0,
            },
        };
        e.kind = n.kind;
        // Starsza wiadomość (np. z archiwum serwera) nie zmienia „ostatniej”.
        if n.time >= e.time {
            e.time = n.time;
            e.outgoing = n.outgoing;
            e.preview = match n.body {
                Some(b) if !n.sender.is_empty() => preview(&format!("{}: {b}", n.sender)),
                Some(b) => preview(b),
                None => String::new(),
            };
        }
        match n.bump {
            Bump::None => {}
            Bump::Count => {
                e.unread = (e.unread + 1).min(MAX_COUNT);
                if e.unread_first == 0 {
                    e.unread_first = n.time;
                }
                e.unread_last = e.unread_last.max(n.time);
            }
            Bump::Mark => {
                e.fresh = true;
                if e.unread_first == 0 {
                    e.unread_first = n.time;
                }
                e.unread_last = e.unread_last.max(n.time);
            }
        }
        let at = list
            .iter()
            .position(|x| x.time <= e.time)
            .unwrap_or(list.len());
        list.insert(at, e);
        if list.len() > MAX_PER_ACCOUNT {
            // Wypada najstarsza przeczytana; gdy wszystkie nieprzeczytane – najstarsza.
            let victim = list
                .iter()
                .rposition(|x| !x.is_unread())
                .unwrap_or(list.len() - 1);
            list.remove(victim);
        }
        self.trim_unread();
        true
    }

    /// Ponad [`MAX_UNREAD_PEERS`] rozmów z nieprzeczytanymi – najstarsze tracą licznik.
    fn trim_unread(&mut self) {
        let mut unread: Vec<(i64, u32, usize)> = Vec::new();
        for (a, list) in &self.accounts {
            for (i, e) in list.iter().enumerate() {
                if e.is_unread() {
                    unread.push((e.unread_last, *a, i));
                }
            }
        }
        if unread.len() <= MAX_UNREAD_PEERS {
            return;
        }
        unread.sort();
        let excess = unread.len() - MAX_UNREAD_PEERS;
        for (_, a, i) in unread.into_iter().take(excess) {
            if let Some(e) = self.accounts.get_mut(&a).and_then(|l| l.get_mut(i)) {
                e.clear_unread();
            }
        }
    }

    pub fn get(&self, account: AccountId, peer: &str) -> Option<&RecentEntry> {
        self.accounts
            .get(&account.0)?
            .iter()
            .find(|e| e.jid == peer)
    }

    /// Liczba nieprzeczytanych rozmowy.
    pub fn unread(&self, account: AccountId, peer: &str) -> u32 {
        self.get(account, peer).map_or(0, |e| e.unread)
    }

    /// Rozmowa przeczytana. Zwraca, czy coś się zmieniło.
    pub fn mark_read(&mut self, account: AccountId, peer: &str) -> bool {
        self.accounts
            .get_mut(&account.0)
            .and_then(|l| l.iter_mut().find(|e| e.jid == peer))
            .is_some_and(RecentEntry::clear_unread)
    }

    /// Wszystkie rozmowy przeczytane (`account` – tylko jednego konta).
    pub fn mark_all_read(&mut self, account: Option<AccountId>) -> bool {
        let mut changed = false;
        for (a, list) in &mut self.accounts {
            if account.is_some_and(|x| x.0 != *a) {
                continue;
            }
            for e in list {
                changed |= e.clear_unread();
            }
        }
        changed
    }

    /// Usuwa rozmowę z listy (np. „Usuń z widoku”, usunięcie z Historii).
    pub fn remove(&mut self, account: AccountId, peer: &str) -> bool {
        let Some(list) = self.accounts.get_mut(&account.0) else {
            return false;
        };
        let before = list.len();
        list.retain(|e| e.jid != peer);
        before != list.len()
    }

    /// Usuwa wszystkie rozmowy konta (usunięte konto).
    pub fn remove_account(&mut self, account: AccountId) -> bool {
        self.accounts.remove(&account.0).is_some()
    }

    /// Czyści listę (zostają tylko nieprzeczytane – „Usuń wszystko z widoku” ich nie gubi).
    pub fn clear_read(&mut self) -> bool {
        let mut changed = false;
        for list in self.accounts.values_mut() {
            let before = list.len();
            list.retain(RecentEntry::is_unread);
            changed |= before != list.len();
        }
        self.accounts.retain(|_, l| !l.is_empty());
        changed
    }

    /// Rozmowy konta od najnowszej.
    pub fn entries(&self, account: AccountId) -> &[RecentEntry] {
        self.accounts.get(&account.0).map_or(&[], Vec::as_slice)
    }

    /// Rozmowy wszystkich kont od najnowszej.
    pub fn all(&self) -> Vec<(AccountId, &RecentEntry)> {
        let mut out: Vec<(AccountId, &RecentEntry)> = self
            .accounts
            .iter()
            .flat_map(|(a, l)| l.iter().map(move |e| (AccountId(*a), e)))
            .collect();
        out.sort_by(|a, b| b.1.time.cmp(&a.1.time).then(a.0.cmp(&b.0)));
        out
    }

    /// Suma nieprzeczytanych wiadomości (`account` – jednego konta).
    pub fn total_unread(&self, account: Option<AccountId>) -> u32 {
        self.accounts
            .iter()
            .filter(|(a, _)| account.is_none_or(|x| x.0 == **a))
            .flat_map(|(_, l)| l.iter())
            .fold(0u32, |s, e| s.saturating_add(e.unread))
    }

    /// Liczba rozmów z czymś nowym (zdarzenia widoku „Powiadomienia”: rozmowa = jedno zdarzenie).
    pub fn unread_conversations(&self) -> usize {
        self.accounts
            .values()
            .flat_map(|l| l.iter())
            .filter(|e| e.is_unread())
            .count()
    }

    /// Odbudowa listy konta z ostatnich wpisów archiwum (`(adres, wpis)` – np. z
    /// [`crate::archive::Archive::tails`]). Istniejące wpisy konta (z licznikami) zostają;
    /// brakujące są dopisywane bez nieprzeczytanych. `with_body == false` – bez treści.
    pub fn rebuild(&mut self, account: AccountId, tails: &[(String, Entry)], with_body: bool) {
        for (peer, e) in tails {
            if self.get(account, peer).is_some() {
                continue;
            }
            let kind = match (e.kind, peer.contains('/')) {
                (Kind::Room, _) => RecentKind::Room,
                (Kind::Chat, true) => RecentKind::Private,
                (Kind::Chat, false) => RecentKind::Chat,
            };
            self.note(
                account,
                peer,
                Note {
                    kind,
                    time: e.time,
                    outgoing: !e.incoming,
                    body: (with_body && !e.retracted).then_some(e.body.as_str()),
                    sender: if kind == RecentKind::Room {
                        &e.sender
                    } else {
                        ""
                    },
                    bump: Bump::None,
                },
            );
        }
    }

    /// Czy lista nie ma żadnego wpisu.
    pub fn is_empty(&self) -> bool {
        self.accounts.values().all(Vec::is_empty)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::archive::{Archive, Message};
    use crate::test_dir;

    const A: AccountId = AccountId(1);
    const B: AccountId = AccountId(2);

    fn chat(time: i64, body: &str, bump: Bump) -> Note<'_> {
        Note {
            kind: RecentKind::Chat,
            time,
            outgoing: false,
            body: Some(body),
            sender: "",
            bump,
        }
    }

    #[test]
    fn note_orders_counts_and_reads() {
        let mut r = Recent::default();
        assert!(r.note(A, "ola@x", chat(100, "cześć", Bump::Count)));
        assert!(r.note(A, "jan@x", chat(200, "hej", Bump::None)));
        assert!(r.note(A, "ola@x", chat(300, "jesteś?", Bump::Count)));
        let e = r.entries(A);
        assert_eq!(e[0].jid, "ola@x");
        assert_eq!(
            (e[0].unread, e[0].unread_first, e[0].unread_last),
            (2, 100, 300)
        );
        assert_eq!(e[0].preview, "jesteś?");
        assert_eq!(r.total_unread(None), 2);
        assert_eq!(r.unread_conversations(), 1);
        // Starsza wiadomość (archiwum serwera) liczy się, ale nie zmienia ostatniej.
        r.note(A, "ola@x", chat(50, "stara", Bump::Count));
        assert_eq!(r.get(A, "ola@x").unwrap().preview, "jesteś?");
        assert_eq!(r.unread(A, "ola@x"), 3);
        assert!(r.mark_read(A, "ola@x"));
        assert!(!r.mark_read(A, "ola@x"));
        assert_eq!(r.total_unread(None), 0);
    }

    #[test]
    fn rooms_mark_without_count_and_sender_in_preview() {
        let mut r = Recent::default();
        let n = Note {
            kind: RecentKind::Room,
            time: 10,
            outgoing: false,
            body: Some("ruch\nw pokoju"),
            sender: "ewa",
            bump: Bump::Mark,
        };
        r.note(A, "pokoj@muc.x", n);
        let e = r.get(A, "pokoj@muc.x").unwrap();
        assert!(e.fresh && e.unread == 0 && e.is_unread());
        assert_eq!(e.preview, "ewa: ruch w pokoju");
        assert_eq!(r.total_unread(None), 0);
        assert_eq!(r.unread_conversations(), 1);
        // Prywatna w pokoju – z zasobem.
        assert!(r.note(
            A,
            "pokoj@muc.x/ewa",
            Note {
                kind: RecentKind::Private,
                ..chat(11, "psst", Bump::Count)
            }
        ));
    }

    #[test]
    fn image_marks_become_text_in_previews() {
        let hash = "16700108f5df2fcc2b77e748b2f7fe03aa11bb22";
        assert_eq!(
            preview(&format!(
                "Zobacz{{image:{hash}.png}} i {{image:{hash}.webp}}"
            )),
            "Zobacz[obrazek] i [obrazek]"
        );
        // Nie znacznik programu (zła nazwa, brak zamknięcia) – tekst bez zmian.
        for body in [
            "{image:kot.png}",
            "{image:",
            &format!("{{image:{hash}.exe}}"),
            "{image:{image:",
        ] {
            assert_eq!(image_marks_as_text(body), body);
        }
        assert_eq!(
            image_marks_as_text(&format!("{{image:{{image:{hash}.gif}}")),
            "{image:[obrazek]"
        );
    }

    #[test]
    fn invalid_peers_and_previews_are_cleaned() {
        let mut r = Recent::default();
        for bad in [
            "",
            "a b@x",
            "ola@",
            "@x",
            "ola@x/\u{7}",
            &"a".repeat(MAX_JID + 1),
        ] {
            assert!(!r.note(A, bad, chat(1, "x", Bump::Count)), "{bad:?}");
        }
        assert!(r.is_empty());
        let long = "ż".repeat(500);
        r.note(A, "ola@x", chat(1, &long, Bump::None));
        let p = &r.get(A, "ola@x").unwrap().preview;
        assert_eq!(p.chars().count(), PREVIEW_LEN);
        assert!(p.ends_with('…'));
        r.note(A, "gg.serwer.pl", chat(2, "transport", Bump::None));
        r.note(
            A,
            "123@gg",
            Note {
                body: None,
                ..chat(3, "x", Bump::None)
            },
        );
        assert_eq!(r.get(A, "123@gg").unwrap().preview, "");
    }

    #[test]
    fn limits_keep_unread_before_read() {
        let mut r = Recent::default();
        r.note(A, "wazny@x", chat(0, "stara nieprzeczytana", Bump::Count));
        for i in 1..=MAX_PER_ACCOUNT as i64 + 5 {
            r.note(A, &format!("p{i}@x"), chat(i, "x", Bump::None));
        }
        assert_eq!(r.entries(A).len(), MAX_PER_ACCOUNT);
        assert_eq!(r.unread(A, "wazny@x"), 1);
        assert!(r.get(A, "p1@x").is_none());
        // Licznik ma górną granicę.
        for i in 0..(MAX_COUNT + 10) {
            r.note(B, "duzo@x", chat(i64::from(i), "x", Bump::Count));
        }
        assert_eq!(r.unread(B, "duzo@x"), MAX_COUNT);
    }

    #[test]
    fn unread_peers_are_capped() {
        let mut r = Recent::default();
        for acc in 1..=6u32 {
            for i in 0..MAX_PER_ACCOUNT as i64 {
                let t = i64::from(acc) * 1000 + i;
                r.note(
                    AccountId(acc),
                    &format!("p{i}@x"),
                    chat(t, "x", Bump::Count),
                );
            }
        }
        assert_eq!(r.unread_conversations(), MAX_UNREAD_PEERS);
        // Najstarsze straciły licznik, najnowsze go mają.
        assert_eq!(r.unread(AccountId(1), "p0@x"), 0);
        assert_eq!(r.unread(AccountId(6), "p199@x"), 1);
    }

    #[test]
    fn save_load_sanitizes_and_forgets_unread_on_request() {
        let dir = test_dir("recent-load");
        let path = dir.join(FILE);
        let mut r = Recent::default();
        r.note(A, "ola@x", chat(100, "cześć", Bump::Count));
        r.note(B, "jan@x", chat(100, "hej", Bump::Count));
        r.save(&path).unwrap();
        let l = Recent::load(&path, &[A], true, 1000).unwrap();
        assert!(l.quarantined.is_none());
        assert_eq!(l.value.unread(A, "ola@x"), 1);
        assert!(l.value.entries(B).is_empty(), "nieznane konto pominięte");
        let l = Recent::load(&path, &[A, B], false, 1000).unwrap();
        assert_eq!(l.value.total_unread(None), 0);
        assert_eq!(l.value.entries(B).len(), 1);

        // Obce dane: czas z przyszłości, licznik ponad limit, zły adres, powtórzenie, długi podgląd.
        let raw = serde_json::json!({ "accounts": { "1": [
            { "jid": "ola@x", "time": 9_999_999, "unread": 1_000_000, "unread_first": 5, "unread_last": 9_999_999,
              "preview": format!("a\u{0}b{}", "x".repeat(400)) },
            { "jid": "zły adres", "time": 1 },
            { "jid": "ola@x", "time": 2 },
            { "jid": "jan@x", "time": 3, "fresh": true }
        ]}});
        std::fs::write(&path, raw.to_string()).unwrap();
        let v = Recent::load(&path, &[A], true, 1000).unwrap().value;
        let e = v.entries(A);
        assert_eq!(e.len(), 2);
        assert_eq!(
            (e[0].jid.as_str(), e[0].time, e[0].unread),
            ("ola@x", 1000, MAX_COUNT)
        );
        assert_eq!(e[0].unread_last, 1000);
        assert!(e[0].preview.starts_with("a b") && e[0].preview.chars().count() == PREVIEW_LEN);
        assert!(!e[1].fresh, "znak „nowe” tylko w pokoju");
    }

    #[test]
    fn corrupt_file_is_set_aside_not_overwritten() {
        let dir = test_dir("recent-corrupt");
        let path = dir.join(FILE);
        std::fs::write(&path, b"{ zepsute").unwrap();
        let l = Recent::load(&path, &[A], true, 10).unwrap();
        assert!(l.value.is_empty());
        let aside = l.quarantined.expect("odłożony");
        assert_eq!(std::fs::read(aside).unwrap(), b"{ zepsute");
    }

    #[test]
    fn remove_peer_account_and_clear() {
        let mut r = Recent::default();
        r.note(A, "ola@x", chat(1, "a", Bump::Count));
        r.note(A, "jan@x", chat(2, "b", Bump::None));
        r.note(B, "ewa@x", chat(3, "c", Bump::None));
        assert!(r.clear_read());
        assert!(r.get(A, "jan@x").is_none() && r.get(A, "ola@x").is_some());
        assert!(r.entries(B).is_empty());
        assert!(r.remove(A, "ola@x"));
        r.note(B, "ewa@x", chat(3, "c", Bump::Count));
        assert!(!r.mark_all_read(Some(A)));
        assert!(r.remove_account(B));
        assert!(r.is_empty());
    }

    #[test]
    fn rebuild_from_archive_tails() {
        let dir = test_dir("recent-rebuild");
        let mut ar = Archive::new(dir.join("archive"));
        let m = |kind, incoming, sender, body, time| Message {
            kind,
            incoming,
            sender,
            body,
            time,
            sid: "",
            mid: "",
        };
        ar.append(A, "ola@x", m(Kind::Chat, true, "", "pierwsza", 10))
            .unwrap();
        ar.append(A, "ola@x", m(Kind::Chat, false, "", "ostatnia", 20))
            .unwrap();
        ar.append(A, "pokoj@muc.x", m(Kind::Room, true, "ewa", "w pokoju", 30))
            .unwrap();
        ar.append(
            A,
            "pokoj@muc.x/ewa",
            m(Kind::Chat, true, "", "prywatna", 40),
        )
        .unwrap();
        let tails = ar.tails(A).unwrap();
        assert_eq!(tails.len(), 3);
        let mut r = Recent::default();
        r.note(A, "ola@x", chat(5, "z listy", Bump::Count));
        r.rebuild(A, &tails, true);
        let e = r.entries(A);
        assert_eq!(e[0].jid, "pokoj@muc.x/ewa");
        assert_eq!(e[0].kind, RecentKind::Private);
        assert_eq!(e[1].preview, "ewa: w pokoju");
        assert_eq!(e[1].kind, RecentKind::Room);
        // Istniejący wpis (z licznikiem) zostaje.
        assert_eq!(r.unread(A, "ola@x"), 1);
        let mut r = Recent::default();
        r.rebuild(A, &tails, false);
        assert!(r.entries(A).iter().all(|e| e.preview.is_empty()));
        assert_eq!(r.get(A, "ola@x").unwrap().time, 20);
        assert!(r.get(A, "ola@x").unwrap().outgoing);
    }
}
