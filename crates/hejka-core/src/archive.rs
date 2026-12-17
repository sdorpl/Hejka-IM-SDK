//! Archiwum rozmów: jeden plik JSONL na rozmówcę (albo pokój) w katalogu konta, plus indeks
//! oryginalnych identyfikatorów (`peers.json`). Dopisywanie wiersza na końcu pliku; przepisanie
//! (usunięcie dnia) – atomowo. Odczyt ma limity i pomija uszkodzone wiersze: zepsuty plik
//! archiwum nie blokuje rozmowy ani reszty archiwum.
//!
//! Na podstawie AQQ-RS (`crates/aqq-core/src/archive.rs`), MIT – układ plików, indeks nazw,
//! bezpieczne nazwy plików; daty w czasie lokalnym (strefa podawana przez wołającego).

use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File, OpenOptions};
use std::io::{self, BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};

use chrono::{DateTime, TimeZone};
use serde::{Deserialize, Serialize};

use crate::account::AccountId;
use crate::contact::{self, MAX_MESSAGE};
use crate::store::{self, StoreError};

/// Największy plik jednej rozmowy, jaki wczytujemy w całości.
pub const MAX_PEER_FILE: u64 = 64 * 1024 * 1024;
/// Najdłuższy wiersz pliku (wpis z treścią do 64 KiB po zakodowaniu w JSON).
pub const MAX_LINE: usize = 512 * 1024;
/// Najwięcej wyników wyszukiwania.
pub const MAX_RESULTS: usize = 1000;
/// Najwięcej rozmówców w indeksie konta.
pub const MAX_PEERS: usize = 100_000;

/// Rodzaj rozmowy.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    #[default]
    Chat,
    /// Czat grupowy (pokój); `sender` – pseudonim w pokoju.
    Room,
}

/// Wpis archiwum.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    pub id: u64,
    /// Czas uniksowy (UTC, sekundy).
    pub time: i64,
    pub incoming: bool,
    #[serde(default)]
    pub kind: Kind,
    /// Nadawca: zasób rozmówcy albo pseudonim w pokoju; puste – rozmówca / ja.
    #[serde(default)]
    pub sender: String,
    pub body: String,
    /// Stały identyfikator nadany przez serwer konta (XEP-0359 `stanza-id`, w archiwum serwera –
    /// identyfikator archiwum); puste – brak.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub sid: String,
    /// Identyfikator nadawcy (`origin-id` albo `id` strofy); puste – brak.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub mid: String,
    /// Treść poprawiona przez nadawcę (XEP-0308).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub edited: bool,
    /// Wiadomość wycofana przez nadawcę (XEP-0424) – bez treści.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub retracted: bool,
}

/// Zmiana zapisanej wiadomości.
#[derive(Clone, Copy, Debug)]
pub enum Amend<'a> {
    /// Nowa treść (poprawka).
    Edit(&'a str),
    /// Wycofanie – treść usunięta.
    Retract,
}

/// Wiadomość do zapisania.
#[derive(Clone, Copy, Debug)]
pub struct Message<'a> {
    pub kind: Kind,
    pub incoming: bool,
    /// Zasób rozmówcy albo pseudonim w pokoju; puste – rozmówca / ja.
    pub sender: &'a str,
    pub body: &'a str,
    /// Czas uniksowy (UTC, sekundy).
    pub time: i64,
    /// Stałe identyfikatory (jak w [`Entry`]); nieprawidłowe są pomijane.
    pub sid: &'a str,
    pub mid: &'a str,
}

/// Najdłuższy stały identyfikator wiadomości.
pub const MAX_ID: usize = 128;

/// Stały identyfikator z sieci: 1–[`MAX_ID`] znaków drukowalnych ASCII bez spacji.
pub fn valid_id(id: &str) -> bool {
    (1..=MAX_ID).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_graphic())
}

fn clean_id(id: &str) -> String {
    if valid_id(id) {
        id.to_owned()
    } else {
        String::new()
    }
}

/// Identyfikatory wiadomości już zapisanych w rozmowie – do pomijania dubli z archiwum serwera.
#[derive(Clone, Debug, Default)]
pub struct KnownIds {
    pub sids: std::collections::HashSet<String>,
    pub mids: std::collections::HashSet<String>,
    /// Wpisy bez identyfikatorów (zapisane przed ich wprowadzeniem): kierunek i treść → czasy.
    plain: std::collections::HashMap<(bool, String), Vec<i64>>,
}

/// Wpis bez identyfikatorów uznajemy za tę samą wiadomość z archiwum serwera, gdy ma ten sam
/// kierunek i treść, a czas różni się najwyżej o tyle sekund (czas odbioru a czas serwera).
const PLAIN_WINDOW: i64 = 300;

impl KnownIds {
    /// Wiadomość o tych identyfikatorach już jest (`sid` albo `mid` – w tym samym kierunku nie
    /// sprawdzamy: `mid` nadaje nadawca, a nadawca to zawsze ta sama strona).
    pub fn contains(&self, sid: &str, mid: &str) -> bool {
        (!sid.is_empty() && self.sids.contains(sid)) || (!mid.is_empty() && self.mids.contains(mid))
    }

    pub fn insert(&mut self, sid: &str, mid: &str) {
        if valid_id(sid) {
            self.sids.insert(sid.to_owned());
        }
        if valid_id(mid) {
            self.mids.insert(mid.to_owned());
        }
    }

    /// Wiadomość już jest w rozmowie: po identyfikatorach, a wśród starych wpisów bez nich – po
    /// kierunku, treści i czasie.
    pub fn has(&self, m: &Message) -> bool {
        self.contains(m.sid, m.mid)
            || self
                .plain
                .get(&(m.incoming, m.body.to_owned()))
                .is_some_and(|t| t.iter().any(|t| (t - m.time).abs() <= PLAIN_WINDOW))
    }

    /// Zapamiętanie zapisanej wiadomości (kolejne kopie z archiwum serwera będą pominięte).
    pub fn add(&mut self, m: &Message) {
        let (sid, mid) = (clean_id(m.sid), clean_id(m.mid));
        if sid.is_empty() && mid.is_empty() {
            self.plain
                .entry((m.incoming, m.body.to_owned()))
                .or_default()
                .push(m.time);
        } else {
            self.insert(&sid, &mid);
        }
    }
}

/// Rozmówca w archiwum.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct PeerSummary {
    pub jid: String,
    pub kind: Kind,
    pub count: usize,
    pub last_time: i64,
}

/// Wynik wyszukiwania.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Hit {
    pub jid: String,
    pub entry: Entry,
}

/// Punkt synchronizacji z archiwum serwera (plik `server-archive.json` konta).
#[derive(Serialize, Deserialize)]
struct SyncPoint {
    last: String,
}

/// Archiwum wszystkich kont w katalogu `root`.
#[derive(Debug)]
pub struct Archive {
    root: PathBuf,
    /// Następny identyfikator wpisu dla pliku (żeby dopisanie nie czytało całego pliku).
    next_id: BTreeMap<PathBuf, u64>,
}

fn io_err(path: &Path, source: io::Error) -> StoreError {
    StoreError::Io {
        path: path.to_path_buf(),
        source,
    }
}

impl Archive {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self {
            root: root.into(),
            next_id: BTreeMap::new(),
        }
    }

    fn account_dir(&self, account: AccountId) -> PathBuf {
        self.root.join(account.0.to_string())
    }

    fn peer_file(&self, account: AccountId, jid: &str) -> PathBuf {
        self.account_dir(account)
            .join(format!("{}.jsonl", file_key(jid)))
    }

    fn index_file(&self, account: AccountId) -> PathBuf {
        self.account_dir(account).join("peers.json")
    }

    fn load_index(&self, account: AccountId) -> BTreeMap<String, String> {
        store::load_json(&self.index_file(account))
            .ok()
            .flatten()
            .unwrap_or_default()
    }

    /// Dopisuje wiadomość. Treść jest oczyszczana i przycinana do limitu wiadomości.
    pub fn append(
        &mut self,
        account: AccountId,
        jid: &str,
        msg: Message<'_>,
    ) -> Result<Entry, StoreError> {
        let Message {
            kind,
            incoming,
            sender,
            body,
            time,
            sid,
            mid,
        } = msg;
        let path = self.peer_file(account, jid);
        let dir = self.account_dir(account);
        fs::create_dir_all(&dir).map_err(|e| io_err(&dir, e))?;
        let id = match self.next_id.get(&path) {
            Some(id) => *id,
            None => read_entries(&path)?.last().map_or(1, |e| e.id + 1),
        };
        let (body, _) = contact::clean_message(body);
        let entry = Entry {
            id,
            time,
            incoming,
            kind,
            sender: contact::clean_text(sender, contact::MAX_NAME),
            body,
            sid: clean_id(sid),
            mid: clean_id(mid),
            edited: false,
            retracted: false,
        };
        let mut line = serde_json::to_vec(&entry).map_err(|e| StoreError::Corrupt {
            path: path.clone(),
            reason: e.to_string(),
        })?;
        line.push(b'\n');
        let new_file = !path.exists();
        let mut f = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&path)
            .map_err(|e| io_err(&path, e))?;
        f.write_all(&line).map_err(|e| io_err(&path, e))?;
        f.sync_data().map_err(|e| io_err(&path, e))?;
        self.next_id.insert(path, id + 1);
        if new_file {
            self.record_peer(account, jid)?;
        }
        Ok(entry)
    }

    fn record_peer(&self, account: AccountId, jid: &str) -> Result<(), StoreError> {
        let key = file_key(jid);
        let mut index = self.load_index(account);
        if index.get(&key).map(String::as_str) == Some(jid) || index.len() >= MAX_PEERS {
            return Ok(());
        }
        index.insert(key, jid.to_owned());
        store::save_json(&self.index_file(account), &index)
    }

    /// Rozmówcy konta, od ostatniej rozmowy.
    pub fn peers(&self, account: AccountId) -> Result<Vec<PeerSummary>, StoreError> {
        let dir = self.account_dir(account);
        let Ok(items) = fs::read_dir(&dir) else {
            return Ok(Vec::new());
        };
        let index = self.load_index(account);
        let mut out = Vec::new();
        for item in items.flatten() {
            let path = item.path();
            if path.extension().and_then(|s| s.to_str()) != Some("jsonl") {
                continue;
            }
            let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else {
                continue;
            };
            let entries = read_entries(&path)?;
            let Some(last) = entries.last() else { continue };
            out.push(PeerSummary {
                jid: index.get(stem).cloned().unwrap_or_else(|| stem.to_owned()),
                kind: last.kind,
                count: entries.len(),
                last_time: last.time,
            });
        }
        out.sort_by(|a, b| b.last_time.cmp(&a.last_time).then(a.jid.cmp(&b.jid)));
        Ok(out)
    }

    /// Ostatni wpis każdej rozmowy konta – z końca pliku (do [`TAIL_BYTES`]), bez czytania
    /// całości; do odbudowy listy ostatnich rozmów. Plik bez poprawnego wpisu w końcówce jest
    /// pomijany.
    pub fn tails(&self, account: AccountId) -> Result<Vec<(String, Entry)>, StoreError> {
        let dir = self.account_dir(account);
        let Ok(items) = fs::read_dir(&dir) else {
            return Ok(Vec::new());
        };
        let index = self.load_index(account);
        let mut out = Vec::new();
        for item in items.flatten().take(MAX_PEERS) {
            let path = item.path();
            if path.extension().and_then(|s| s.to_str()) != Some("jsonl") {
                continue;
            }
            let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else {
                continue;
            };
            if let Some(e) = read_tail(&path)? {
                out.push((
                    index.get(stem).cloned().unwrap_or_else(|| stem.to_owned()),
                    e,
                ));
            }
        }
        out.sort_by(|a, b| b.1.time.cmp(&a.1.time).then(a.0.cmp(&b.0)));
        Ok(out)
    }

    /// Wszystkie wpisy rozmowy.
    /// Wpisy rozmowy według czasu (wiadomości z archiwum serwera dopisane później stają na swoim
    /// miejscu; przy równym czasie – w kolejności zapisu).
    pub fn messages(&self, account: AccountId, jid: &str) -> Result<Vec<Entry>, StoreError> {
        let mut all = read_entries(&self.peer_file(account, jid))?;
        all.sort_by_key(|e| e.time);
        Ok(all)
    }

    /// Zmiana wiadomości o identyfikatorze nadawcy `mid` w kierunku `incoming` (poprawka albo
    /// wycofanie). Plik jest przepisywany atomowo; wiersze, których nie da się odczytać, zostają
    /// bez zmian. `false` – takiej wiadomości nie ma.
    pub fn amend(
        &mut self,
        account: AccountId,
        jid: &str,
        incoming: bool,
        mid: &str,
        change: Amend<'_>,
    ) -> Result<bool, StoreError> {
        if !valid_id(mid) {
            return Ok(false);
        }
        let path = self.peer_file(account, jid);
        let raw = match fs::read(&path) {
            Ok(r) => r,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(false),
            Err(e) => return Err(io_err(&path, e)),
        };
        if raw.len() as u64 > MAX_PEER_FILE {
            return Err(StoreError::TooLarge {
                path,
                size: raw.len() as u64,
            });
        }
        let mut out = Vec::with_capacity(raw.len() + 64);
        let mut found = false;
        for line in raw.split_inclusive(|b| *b == b'\n') {
            let entry = (line.len() <= MAX_LINE)
                .then(|| serde_json::from_slice::<Entry>(line).ok())
                .flatten()
                .filter(|e| e.incoming == incoming && e.mid == mid);
            let Some(mut e) = entry else {
                out.extend_from_slice(line);
                continue;
            };
            found = true;
            match change {
                Amend::Edit(body) => {
                    let (body, _) = contact::clean_message(body);
                    e.body = body;
                    e.edited = true;
                }
                Amend::Retract => {
                    e.body.clear();
                    e.retracted = true;
                }
            }
            let mut new = serde_json::to_vec(&e).map_err(|err| StoreError::Corrupt {
                path: path.clone(),
                reason: err.to_string(),
            })?;
            new.push(b'\n');
            out.extend_from_slice(&new);
        }
        if found {
            store::write_atomic(&path, &out)?;
        }
        Ok(found)
    }

    /// Identyfikatory wiadomości zapisanych w rozmowie.
    pub fn known_ids(&self, account: AccountId, jid: &str) -> Result<KnownIds, StoreError> {
        let mut known = KnownIds::default();
        for e in read_entries(&self.peer_file(account, jid))? {
            known.add(&Message {
                kind: e.kind,
                incoming: e.incoming,
                sender: &e.sender,
                body: &e.body,
                time: e.time,
                sid: &e.sid,
                mid: &e.mid,
            });
        }
        Ok(known)
    }

    fn sync_file(&self, account: AccountId) -> PathBuf {
        self.account_dir(account).join("server-archive.json")
    }

    /// Punkt synchronizacji z archiwum serwera (identyfikator ostatniej pobranej wiadomości).
    pub fn sync_point(&self, account: AccountId) -> Option<String> {
        store::load_json::<SyncPoint>(&self.sync_file(account))
            .ok()
            .flatten()
            .map(|p| p.last)
            .filter(|l| valid_id(l))
    }

    /// Zapisuje punkt synchronizacji (atomowo); nieprawidłowy identyfikator – bez zmian.
    pub fn set_sync_point(&self, account: AccountId, last: &str) -> Result<(), StoreError> {
        if !valid_id(last) {
            return Ok(());
        }
        let dir = self.account_dir(account);
        fs::create_dir_all(&dir).map_err(|e| io_err(&dir, e))?;
        store::save_json(
            &self.sync_file(account),
            &SyncPoint {
                last: last.to_owned(),
            },
        )
    }

    /// Ostatnie `n` wpisów rozmowy (do pokazania w oknie rozmowy).
    pub fn recent(
        &self,
        account: AccountId,
        jid: &str,
        n: usize,
    ) -> Result<Vec<Entry>, StoreError> {
        let mut all = self.messages(account, jid)?;
        let skip = all.len().saturating_sub(n);
        Ok(all.split_off(skip))
    }

    /// „Wczytaj ostatnią rozmowę”: ostatnia rozmowa przed czasem `before` (bez – ostatnia w ogóle),
    /// najwyżej `max` wpisów; zob. [`last_conversation`].
    pub fn conversation_before(
        &self,
        account: AccountId,
        jid: &str,
        before: Option<i64>,
        max: usize,
    ) -> Result<Vec<Entry>, StoreError> {
        let all = self.messages(account, jid)?;
        let end = match before {
            Some(t) => all.partition_point(|e| e.time < t),
            None => all.len(),
        };
        let run = last_conversation(&all[..end]);
        Ok(run[run.len().saturating_sub(max)..].to_vec())
    }

    /// Dni rozmowy (`RRRR-MM-DD` w strefie `tz`), od najnowszego.
    pub fn days<Tz: TimeZone>(
        &self,
        account: AccountId,
        jid: &str,
        tz: &Tz,
    ) -> Result<Vec<String>, StoreError> {
        let set: BTreeSet<String> = self
            .messages(account, jid)?
            .iter()
            .map(|e| day_key(e.time, tz))
            .collect();
        Ok(set.into_iter().rev().collect())
    }

    /// Wpisy z jednego dnia (w strefie `tz`).
    pub fn day<Tz: TimeZone>(
        &self,
        account: AccountId,
        jid: &str,
        day: &str,
        tz: &Tz,
    ) -> Result<Vec<Entry>, StoreError> {
        Ok(self
            .messages(account, jid)?
            .into_iter()
            .filter(|e| day_key(e.time, tz) == day)
            .collect())
    }

    /// Szukanie tekstu (bez wielkości liter) w treści i nadawcy; od najnowszych, do [`MAX_RESULTS`].
    pub fn search(
        &self,
        account: AccountId,
        query: &str,
        only: Option<&str>,
    ) -> Result<Vec<Hit>, StoreError> {
        let needle = query.trim().to_lowercase();
        if needle.is_empty() {
            return Ok(Vec::new());
        }
        let peers: Vec<String> = match only {
            Some(j) => vec![j.to_owned()],
            None => self.peers(account)?.into_iter().map(|p| p.jid).collect(),
        };
        let mut out = Vec::new();
        for jid in peers {
            for entry in self.messages(account, &jid)? {
                if entry.body.to_lowercase().contains(&needle)
                    || entry.sender.to_lowercase().contains(&needle)
                {
                    out.push(Hit {
                        jid: jid.clone(),
                        entry,
                    });
                }
            }
        }
        out.sort_by_key(|h| std::cmp::Reverse(h.entry.time));
        out.truncate(MAX_RESULTS);
        Ok(out)
    }

    /// Usuwa całą rozmowę.
    pub fn delete_peer(&mut self, account: AccountId, jid: &str) -> Result<(), StoreError> {
        let path = self.peer_file(account, jid);
        self.next_id.remove(&path);
        match fs::remove_file(&path) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => Err(io_err(&path, e)),
            _ => Ok(()),
        }
    }

    /// Usuwa jeden dzień rozmowy (przepisanie pliku atomowo).
    pub fn delete_day<Tz: TimeZone>(
        &mut self,
        account: AccountId,
        jid: &str,
        day: &str,
        tz: &Tz,
    ) -> Result<(), StoreError> {
        let path = self.peer_file(account, jid);
        let kept: Vec<Entry> = read_entries(&path)?
            .into_iter()
            .filter(|e| day_key(e.time, tz) != day)
            .collect();
        if kept.is_empty() {
            return self.delete_peer(account, jid);
        }
        let mut body = Vec::new();
        for e in &kept {
            serde_json::to_writer(&mut body, e).map_err(|err| StoreError::Corrupt {
                path: path.clone(),
                reason: err.to_string(),
            })?;
            body.push(b'\n');
        }
        store::write_atomic(&path, &body)
    }

    /// Usuwa archiwum konta (po usunięciu konta – na prośbę użytkownika).
    pub fn delete_account(&mut self, account: AccountId) -> Result<(), StoreError> {
        let dir = self.account_dir(account);
        self.next_id.retain(|p, _| !p.starts_with(&dir));
        match fs::remove_dir_all(&dir) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => Err(io_err(&dir, e)),
            _ => Ok(()),
        }
    }
}

/// Dzień `RRRR-MM-DD` w strefie `tz`.
pub fn day_key<Tz: TimeZone>(time: i64, tz: &Tz) -> String {
    match DateTime::from_timestamp(time, 0) {
        Some(utc) => utc
            .with_timezone(tz)
            .date_naive()
            .format("%Y-%m-%d")
            .to_string(),
        None => "1970-01-01".to_owned(),
    }
}

/// Czy tekst ma postać dnia `RRRR-MM-DD` (granica danych z okna).
pub fn is_day(s: &str) -> bool {
    chrono::NaiveDate::parse_from_str(s, "%Y-%m-%d").is_ok() && s.len() == 10
}

/// Wczytuje wpisy pliku: brak pliku – pusto; za duży – błąd; uszkodzone wiersze są pomijane.
/// Ile bajtów z końca pliku czyta [`Archive::tails`].
pub const TAIL_BYTES: u64 = 64 * 1024;

/// Najnowszy (wg czasu) poprawny wpis z końcówki pliku.
fn read_tail(path: &Path) -> Result<Option<Entry>, StoreError> {
    use std::io::{Seek, SeekFrom};
    let mut file = match File::open(path) {
        Ok(f) => f,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(io_err(path, e)),
    };
    let size = file.metadata().map_err(|e| io_err(path, e))?.len();
    let start = size.saturating_sub(TAIL_BYTES);
    file.seek(SeekFrom::Start(start))
        .map_err(|e| io_err(path, e))?;
    let mut buf = Vec::new();
    file.take(TAIL_BYTES)
        .read_to_end(&mut buf)
        .map_err(|e| io_err(path, e))?;
    let mut lines = buf.split(|b| *b == b'\n');
    if start > 0 {
        // Pierwszy kawałek to zwykle koniec przeciętego wiersza.
        lines.next();
    }
    let best = lines
        .filter_map(|l| serde_json::from_slice::<Entry>(l).ok())
        .filter(|e| e.body.len() <= MAX_MESSAGE)
        .max_by_key(|e| e.time)
        .map(|mut e| {
            e.body = contact::clean_message(&e.body).0;
            e.sender = contact::clean_text(&e.sender, contact::MAX_NAME);
            e
        });
    Ok(best)
}

fn read_entries(path: &Path) -> Result<Vec<Entry>, StoreError> {
    let file = match File::open(path) {
        Ok(f) => f,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(io_err(path, e)),
    };
    let size = file.metadata().map_err(|e| io_err(path, e))?.len();
    if size > MAX_PEER_FILE {
        return Err(StoreError::TooLarge {
            path: path.to_path_buf(),
            size,
        });
    }
    let mut reader = BufReader::new(file.take(MAX_PEER_FILE));
    let mut out = Vec::new();
    let mut line = Vec::new();
    loop {
        line.clear();
        let n = reader
            .by_ref()
            .take(MAX_LINE as u64 + 1)
            .read_until(b'\n', &mut line)
            .map_err(|e| io_err(path, e))?;
        if n == 0 {
            break;
        }
        if line.len() > MAX_LINE {
            // Za długi wiersz: przewiń do końca wiersza i pomiń.
            let mut rest = Vec::new();
            reader
                .read_until(b'\n', &mut rest)
                .map_err(|e| io_err(path, e))?;
            continue;
        }
        if let Ok(mut e) = serde_json::from_slice::<Entry>(&line) {
            let (body, _) = contact::clean_message(&e.body);
            e.body = body;
            e.sender = contact::clean_text(&e.sender, contact::MAX_NAME);
            if e.body.len() <= MAX_MESSAGE {
                out.push(e);
            }
        }
    }
    Ok(out)
}

/// Bezpieczna nazwa pliku z identyfikatora: czytelna, a przy znakach spoza `[a-z0-9-_.@]` –
/// z sumą FNV-1a, żeby różne identyfikatory nie trafiły do jednego pliku.
pub fn file_key(raw: &str) -> String {
    let mut clean = String::with_capacity(raw.len());
    let mut changed = false;
    for b in raw.bytes().take(200) {
        if b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'-' | b'_' | b'.' | b'@') {
            clean.push(b as char);
        } else {
            clean.push('_');
            changed = true;
        }
    }
    if clean.starts_with('.') {
        clean.insert(0, '_');
        changed = true;
    }
    if raw.len() > 200 || clean.is_empty() || clean == "peers" {
        changed = true;
    }
    if changed {
        let hash = raw.bytes().fold(0xcbf2_9ce4_8422_2325_u64, |acc, b| {
            (acc ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3)
        });
        format!("{clean}_{hash:016x}")
    } else {
        clean
    }
}

/// Przerwa (sekundy), od której zaczyna się nowa rozmowa – jak wzór: 30 minut między wiadomościami.
pub const CONVERSATION_GAP: i64 = 30 * 60;

/// Ostatnia rozmowa z wpisów (od najstarszego): końcowy ciąg bez przerwy ≥ [`CONVERSATION_GAP`].
pub fn last_conversation(entries: &[Entry]) -> &[Entry] {
    let mut start = entries.len();
    while start > 0 {
        if start < entries.len()
            && entries[start].time - entries[start - 1].time >= CONVERSATION_GAP
        {
            break;
        }
        start -= 1;
    }
    &entries[start..]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_dir;
    use chrono::{FixedOffset, Utc};

    const A: AccountId = AccountId(1);

    fn msg<'a>(
        kind: Kind,
        incoming: bool,
        sender: &'a str,
        body: &'a str,
        time: i64,
    ) -> Message<'a> {
        Message {
            kind,
            incoming,
            sender,
            body,
            time,
            sid: "",
            mid: "",
        }
    }

    #[test]
    fn previous_conversations_split_on_half_hour_gap() {
        let dir = test_dir("archive-conversations");
        let mut ar = Archive::new(dir.join("archive"));
        // Dwie rozmowy: 0–1700 s (przerwy < 30 min) i 5000–5100 s.
        for (t, body) in [(0, "a"), (900, "b"), (1700, "c"), (5000, "d"), (5100, "e")] {
            ar.append(A, "ola@x", msg(Kind::Chat, t % 2 == 0, "", body, t))
                .unwrap();
        }
        let bodies = |v: Vec<Entry>| v.into_iter().map(|e| e.body).collect::<Vec<_>>();
        let last = ar.conversation_before(A, "ola@x", None, 100).unwrap();
        assert_eq!(bodies(last), ["d", "e"]);
        let prev = ar.conversation_before(A, "ola@x", Some(5000), 100).unwrap();
        assert_eq!(bodies(prev), ["a", "b", "c"]);
        // Limit wierszy – najnowsze z rozmowy; przed pierwszą – nic.
        let prev = ar.conversation_before(A, "ola@x", Some(5000), 2).unwrap();
        assert_eq!(bodies(prev), ["b", "c"]);
        assert!(
            ar.conversation_before(A, "ola@x", Some(0), 100)
                .unwrap()
                .is_empty()
        );
        assert!(
            ar.conversation_before(A, "ewa@x", None, 100)
                .unwrap()
                .is_empty()
        );
        // Pusta lista – pusta rozmowa.
        assert_eq!(last_conversation(&[]).len(), 0);
    }

    #[test]
    fn server_archive_ids_order_and_sync_point() {
        let dir = test_dir("archive-ids");
        let mut ar = Archive::new(dir.join("archive"));
        let mut m = msg(Kind::Chat, true, "", "na żywo", 200);
        m.sid = "arch-2";
        m.mid = "o1";
        ar.append(A, "ola@x", m).unwrap();
        // Starsza wiadomość pobrana później z archiwum serwera – na swoim miejscu.
        let mut m = msg(Kind::Chat, false, "", "z telefonu", 100);
        m.sid = "arch-1";
        m.mid = "zły id";
        ar.append(A, "ola@x", m).unwrap();
        let all = ar.messages(A, "ola@x").unwrap();
        assert_eq!(all[0].body, "z telefonu");
        assert_eq!((all[0].sid.as_str(), all[0].mid.as_str()), ("arch-1", ""));
        let known = ar.known_ids(A, "ola@x").unwrap();
        assert!(known.contains("arch-2", ""));
        assert!(known.contains("", "o1"));
        assert!(known.contains("inny", "o1"));
        assert!(!known.contains("arch-3", "o2"));
        assert!(!known.contains("", ""));
        // Poprawka i wycofanie: tylko wiadomość o tym `mid` i kierunku; uszkodzony wiersz zostaje.
        let file = dir
            .join("archive/1")
            .join(format!("{}.jsonl", file_key("ola@x")));
        let mut raw = std::fs::read(&file).unwrap();
        raw.extend_from_slice(b"{zepsuty\n");
        std::fs::write(&file, &raw).unwrap();
        assert!(
            ar.amend(A, "ola@x", true, "o1", Amend::Edit("na żywo!"))
                .unwrap()
        );
        assert!(!ar.amend(A, "ola@x", false, "o1", Amend::Retract).unwrap());
        assert!(!ar.amend(A, "ola@x", true, "brak", Amend::Retract).unwrap());
        let all = ar.messages(A, "ola@x").unwrap();
        let e = all.iter().find(|e| e.mid == "o1").unwrap();
        assert!(e.edited && e.body == "na żywo!");
        assert!(
            std::fs::read_to_string(&file)
                .unwrap()
                .contains("{zepsuty\n")
        );
        assert!(ar.amend(A, "ola@x", true, "o1", Amend::Retract).unwrap());
        let e = ar
            .messages(A, "ola@x")
            .unwrap()
            .into_iter()
            .find(|e| e.mid == "o1")
            .unwrap();
        assert!(e.retracted && e.body.is_empty());
        // Stary wpis bez identyfikatorów: ta sama treść i kierunek w oknie czasu – dubel.
        ar.append(A, "ola@x", msg(Kind::Chat, true, "", "stara", 1000))
            .unwrap();
        let mut known = ar.known_ids(A, "ola@x").unwrap();
        let mut m = msg(Kind::Chat, true, "", "stara", 1100);
        m.sid = "arch-9";
        assert!(known.has(&m));
        m.incoming = false;
        assert!(!known.has(&m));
        m.incoming = true;
        m.time = 2000;
        assert!(!known.has(&m));
        known.add(&m);
        assert!(!known.has(&msg(Kind::Chat, false, "", "?", 0)));
        let mut again = msg(Kind::Chat, false, "", "inna treść", 5);
        again.sid = "arch-9";
        assert!(known.has(&again));
        // Punkt synchronizacji: zapis, odczyt, nieprawidłowy – bez zmian.
        assert_eq!(ar.sync_point(A), None);
        ar.set_sync_point(A, "arch-2").unwrap();
        ar.set_sync_point(A, "zły id").unwrap();
        assert_eq!(ar.sync_point(A).as_deref(), Some("arch-2"));
        // Stary wpis bez identyfikatorów nadal się czyta.
        let file = dir.join("archive/1/old.jsonl");
        std::fs::write(
            &file,
            "{\"id\":1,\"time\":5,\"incoming\":true,\"body\":\"x\"}\n",
        )
        .unwrap();
        assert_eq!(read_entries(&file).unwrap()[0].sid, "");
    }

    #[test]
    fn append_list_and_days() {
        let dir = test_dir("archive-basic");
        let mut ar = Archive::new(dir.join("archive"));
        // 2026-12-05 23:30 UTC = 2026-12-06 00:30 w UTC+1.
        let t = 1_796_513_400;
        ar.append(
            A,
            "Ola@hejka.test",
            msg(Kind::Chat, true, "dom", "cześć", t),
        )
        .unwrap();
        let e = ar
            .append(
                A,
                "Ola@hejka.test",
                msg(Kind::Chat, false, "", "hej\u{0}", t + 60),
            )
            .unwrap();
        assert_eq!(e.id, 2);
        assert_eq!(e.body, "hej");
        // Nowa instancja (po restarcie) kontynuuje numerację.
        let mut ar = Archive::new(dir.join("archive"));
        assert_eq!(
            ar.append(A, "Ola@hejka.test", msg(Kind::Chat, true, "", "x", t + 120))
                .unwrap()
                .id,
            3
        );

        let peers = ar.peers(A).unwrap();
        assert_eq!(peers.len(), 1);
        assert_eq!(peers[0].jid, "Ola@hejka.test");
        assert_eq!(peers[0].count, 3);
        assert_eq!(ar.days(A, "Ola@hejka.test", &Utc).unwrap(), ["2026-12-05"]);
        let plus1 = FixedOffset::east_opt(3600).unwrap();
        assert_eq!(
            ar.days(A, "Ola@hejka.test", &plus1).unwrap(),
            ["2026-12-06"]
        );
        assert_eq!(
            ar.day(A, "Ola@hejka.test", "2026-12-06", &plus1)
                .unwrap()
                .len(),
            3
        );
        assert_eq!(ar.recent(A, "Ola@hejka.test", 2).unwrap()[0].id, 2);
        assert!(ar.peers(AccountId(2)).unwrap().is_empty());
    }

    #[test]
    fn search_and_delete() {
        let dir = test_dir("archive-delete");
        let mut ar = Archive::new(dir.join("archive"));
        let day = 86_400;
        ar.append(
            A,
            "a@x.pl",
            msg(Kind::Chat, true, "", "Ala ma kota", 10 * day),
        )
        .unwrap();
        ar.append(A, "a@x.pl", msg(Kind::Chat, true, "", "nic", 11 * day))
            .unwrap();
        ar.append(
            A,
            "pokoj@muc.x.pl",
            msg(Kind::Room, true, "Kot", "miau", 12 * day),
        )
        .unwrap();
        let hits = ar.search(A, "KOT", None).unwrap();
        assert_eq!(hits.len(), 2);
        assert_eq!(hits[0].jid, "pokoj@muc.x.pl");
        assert!(ar.search(A, "  ", None).unwrap().is_empty());
        assert_eq!(ar.search(A, "kot", Some("a@x.pl")).unwrap().len(), 1);

        ar.delete_day(A, "a@x.pl", &day_key(10 * day, &Utc), &Utc)
            .unwrap();
        assert_eq!(ar.messages(A, "a@x.pl").unwrap().len(), 1);
        assert_eq!(
            ar.append(A, "a@x.pl", msg(Kind::Chat, false, "", "dalej", 13 * day))
                .unwrap()
                .id,
            3
        );
        ar.delete_peer(A, "a@x.pl").unwrap();
        assert!(ar.messages(A, "a@x.pl").unwrap().is_empty());
        assert_eq!(
            ar.append(A, "a@x.pl", msg(Kind::Chat, false, "", "od nowa", 14 * day))
                .unwrap()
                .id,
            1
        );
        ar.delete_account(A).unwrap();
        assert!(ar.peers(A).unwrap().is_empty());
    }

    #[test]
    fn damaged_lines_are_skipped() {
        let dir = test_dir("archive-damaged");
        let mut ar = Archive::new(dir.join("archive"));
        ar.append(A, "a@x.pl", msg(Kind::Chat, true, "", "pierwsza", 1))
            .unwrap();
        let path = ar.peer_file(A, "a@x.pl");
        let mut f = OpenOptions::new().append(true).open(&path).unwrap();
        f.write_all(b"{to nie json\n").unwrap();
        f.write_all(&vec![b'x'; MAX_LINE + 10]).unwrap();
        f.write_all(b"\n").unwrap();
        f.write_all(b"{\"id\":9,\"time\":2,\"incoming\":true,\"body\":\"ok\\u0007\"}\n")
            .unwrap();
        drop(f);
        let all = ar.messages(A, "a@x.pl").unwrap();
        assert_eq!(all.len(), 2);
        assert_eq!(all[1].body, "ok");
    }

    #[test]
    fn file_keys_are_safe_and_distinct() {
        assert_eq!(file_key("ola@hejka.test"), "ola@hejka.test");
        for bad in ["../x", "a/b", "A@x", ".hidden", "", "peers", "a\\b"] {
            let k = file_key(bad);
            assert!(
                !k.contains('/') && !k.contains('\\') && !k.starts_with('.'),
                "{k}"
            );
        }
        assert_ne!(file_key("A@x"), file_key("B@x"));
        assert_ne!(file_key("a/b"), file_key("a\\b"));
        assert!(file_key(&"a".repeat(5000)).len() < 240);
        assert!(is_day("2026-12-06"));
        assert!(!is_day("2026-12-6") && !is_day("../2026") && !is_day("2026-13-01"));
    }
}
