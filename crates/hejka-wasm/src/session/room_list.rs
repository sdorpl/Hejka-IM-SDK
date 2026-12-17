//! Lista pokoi sieci wtyczki (API 3, funkcja `room-list` w `protocol.features`, od 0.9.3).
//!
//! Widok „Czaty” okna głównego zna usługi pokoi XMPP (disco#info, disco#items, węzły jako
//! foldery) – sesja wtyczki udaje jedną usługę pokoi pod adresem `rooms.<domena>`, więc ten sam
//! widok pokazuje pokoje sieci dodatku (wzór wspólny dla XMPP i wtyczek):
//! - disco#info `rooms.<domena>` – tożsamość „conference” (bez wtyczki);
//! - disco#items `rooms.<domena>` (węzeł = folder albo brak – początek) → zdarzenie `room-list`
//!   `{ request, folder }`; akcja `room-list` `{ request, items | error }` → pozycje: folder
//!   (`folder: true`) jako węzeł tej usługi, pokój jako `<id>@rooms.<domena>`;
//! - disco#info pokoju albo folderu – z ostatniej odpowiedzi (nazwa, liczba osób, kategoria,
//!   temat);
//! - wejście do pokoju z listy (`JoinRoom`) – zdarzenie `room-join` `{ room }` (`rooms.rs`).
//!
//! Granica danych: identyfikatory jak loginy ([`valid_id`]), do [`MAX_ITEMS`] pozycji, teksty
//! przycięte; odpowiedź na inne niż trwające zapytanie – odrzucona.

use std::collections::HashMap;

use hejka_core::contact::clean_text;
use hejka_xmpp::{DiscoItem, Event, Identity, Query};
use serde_json::{Value, json};

use super::{MAX_REASON, Session, u32_arg, valid_id};

/// Najwięcej pozycji jednej odpowiedzi.
pub const MAX_ITEMS: usize = 2000;
/// Najdłuższa nazwa pokoju albo folderu.
const MAX_NAME: usize = 100;
/// Najdłuższa nazwa kategorii (nagłówek grupy pokoi).
const MAX_GROUP: usize = 64;
/// Najdłuższy temat pokoju.
const MAX_TOPIC: usize = 200;
/// Przestrzeń możliwości pokoi (XEP-0045).
const NS_MUC: &str = "http://jabber.org/protocol/muc";
/// Pole rozszerzonego disco#info z kategorią pokoju (nagłówek w widoku „Czaty”).
pub const FIELD_GROUP: &str = "x-hejka#group";
/// Pole rozszerzonego disco#info folderu z liczbą pozycji.
pub const FIELD_COUNT: &str = "x-hejka#count";

/// Pozycja z ostatniej odpowiedzi wtyczki.
#[derive(Debug, Clone, Default)]
pub(super) struct Listed {
    name: String,
    group: String,
    count: Option<u64>,
    topic: String,
}

/// Stan listy pokoi sesji.
#[derive(Debug, Default)]
pub(super) struct RoomList {
    seq: u32,
    /// Trwające zapytanie: numer i folder (`None` – początek).
    pending: Option<(u32, Option<String>)>,
    /// Pokoje i foldery z odpowiedzi (identyfikator → opis).
    known: HashMap<String, Listed>,
}

impl Session {
    pub(super) fn room_list_on(&self) -> bool {
        self.rooms_on() && self.cfg.features.iter().any(|f| f == "room-list")
    }

    fn room_service(&self) -> String {
        format!("rooms.{}", self.cfg.domain)
    }

    /// Zapytanie o usługę pokoi sieci albo jej pokój: `None` – nie dotyczy listy pokoi (obsługuje
    /// je reszta sesji), `Some(ev)` – obsłużone, `ev` – zdarzenie dla wtyczki.
    pub(super) fn room_list_query(
        &mut self,
        query: Query,
        jid: &str,
        node: Option<String>,
    ) -> Option<Option<Value>> {
        if !self.room_list_on() {
            return None;
        }
        let service = self.room_service();
        if jid.eq_ignore_ascii_case(&service) {
            return Some(match query {
                Query::DiscoInfo => {
                    let (name, extended) =
                        match node.as_deref().map(|n| self.room_list.known.get(n)) {
                            Some(Some(f)) => (
                                f.name.clone(),
                                f.count
                                    .map(|c| vec![(FIELD_COUNT.to_owned(), c.to_string())])
                                    .unwrap_or_default(),
                            ),
                            _ => (format!("Pokoje sieci {}", self.cfg.name), Vec::new()),
                        };
                    self.emit(Event::DiscoInfo {
                        jid: service,
                        node,
                        identities: vec![Identity {
                            category: "conference".into(),
                            kind: "text".into(),
                            name,
                        }],
                        features: vec![NS_MUC.into()],
                        extended,
                    });
                    None
                }
                Query::DiscoItems => {
                    self.room_list.seq = self.room_list.seq.wrapping_add(1).max(1);
                    let request = self.room_list.seq;
                    self.room_list.pending = Some((request, node.clone()));
                    Some(self.event("room-list", json!({ "request": request, "folder": node })))
                }
                query => {
                    self.emit(Event::QueryFailed {
                        jid: service,
                        query,
                        reason: "Ta sieć nie ma tej usługi".into(),
                    });
                    None
                }
            });
        }
        // Pokój z listy: opis z ostatniej odpowiedzi.
        let id = self.room_local(jid)?.to_owned();
        if query != Query::DiscoInfo {
            return None;
        }
        let r = self.room_list.known.get(&id).cloned().unwrap_or_default();
        let mut extended = Vec::new();
        if let Some(c) = r.count {
            extended.push(("muc#roominfo_occupants".to_owned(), c.to_string()));
        }
        if !r.topic.is_empty() {
            extended.push(("muc#roominfo_description".to_owned(), r.topic.clone()));
        }
        if !r.group.is_empty() {
            extended.push((FIELD_GROUP.to_owned(), r.group.clone()));
        }
        self.emit(Event::DiscoInfo {
            jid: jid.to_owned(),
            node: None,
            identities: vec![Identity {
                category: "conference".into(),
                kind: "text".into(),
                name: r.name,
            }],
            features: vec![NS_MUC.into(), "muc_persistent".into()],
            extended,
        });
        Some(None)
    }

    /// Akcja `room-list`: `request`, `items` albo `error`.
    pub(super) fn room_list_result(&mut self, args: &Value) -> Result<(), String> {
        if !self.room_list_on() {
            return Err("sieć bez funkcji „room-list” w protocol.features".into());
        }
        let req = u32_arg(args, "request").ok_or("brak „request”")?;
        let Some((pending, folder)) = self.room_list.pending.clone() else {
            return Err(format!("lista pokoi {req} nie trwa"));
        };
        if req != pending {
            return Err(format!("lista pokoi {req} nie trwa"));
        }
        self.room_list.pending = None;
        let service = self.room_service();
        if let Some(e) = args.get("error").and_then(Value::as_str) {
            self.emit(Event::QueryFailed {
                jid: service,
                query: Query::DiscoItems,
                reason: clean_text(e, MAX_REASON),
            });
            return Ok(());
        }
        let items = match args.get("items") {
            Some(Value::Array(a)) if a.len() <= MAX_ITEMS => a,
            Some(Value::Array(_)) => {
                self.emit(Event::QueryFailed {
                    jid: service,
                    query: Query::DiscoItems,
                    reason: "Za długa lista pokoi".into(),
                });
                return Err(format!("„items”: najwyżej {MAX_ITEMS}"));
            }
            _ => {
                self.emit(Event::QueryFailed {
                    jid: service,
                    query: Query::DiscoItems,
                    reason: "Wtyczka nie podała listy pokoi".into(),
                });
                return Err("brak „items”".into());
            }
        };
        let text = |v: &Value, key: &str, max: usize| {
            v.get(key)
                .and_then(Value::as_str)
                .map(|s| clean_text(s, max).trim().to_owned())
                .unwrap_or_default()
        };
        let mut out = Vec::new();
        for it in items {
            let Some(id) = it.get("id").and_then(Value::as_str).filter(|i| valid_id(i)) else {
                continue;
            };
            let folder = it.get("folder").and_then(Value::as_bool) == Some(true);
            let mut name = text(it, "name", MAX_NAME);
            if name.is_empty() {
                name = id.to_owned();
            }
            let listed = Listed {
                name: name.clone(),
                group: if folder {
                    String::new()
                } else {
                    text(it, "group", MAX_GROUP)
                },
                count: it
                    .get("count")
                    .and_then(Value::as_u64)
                    .map(|c| c.min(10_000_000)),
                topic: text(it, "topic", MAX_TOPIC),
            };
            out.push(if folder {
                DiscoItem {
                    jid: service.clone(),
                    node: Some(id.to_owned()),
                    name,
                }
            } else {
                DiscoItem {
                    jid: format!("{id}@{service}"),
                    node: None,
                    name,
                }
            });
            if self.room_list.known.len() < 4 * MAX_ITEMS || self.room_list.known.contains_key(id) {
                self.room_list.known.insert(id.to_owned(), listed);
            }
        }
        self.emit(Event::DiscoItems {
            jid: service,
            node: folder,
            items: out,
        });
        Ok(())
    }
}
