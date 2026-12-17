//! Zakładki pokojów na serwerze: XEP-0402 (węzeł PEP `urn:xmpp:bookmarks:1`, po jednej
//! pozycji na pokój), a gdy serwer go nie obsługuje – XEP-0048 w prywatnym schowku XML
//! (XEP-0049, cała lista naraz). Po zalogowaniu sesja pobiera listę i oddaje ją jako
//! [`Event::Bookmarks`]; zmiany z innych urządzeń przychodzą jako powiadomienia PEP.
//!
//! Lista z serwera to obce dane: przyjmujemy ją tylko od własnego konta, z limitem pozycji,
//! z oczyszczoną nazwą i pseudonimem. Pól, których program nie pokazuje (hasło pokoju,
//! rozszerzenia, odnośniki XEP-0048), przy zapisie nie gubimy.

use tokio_xmpp::jid::{BareJid, ResourcePart};
use tokio_xmpp::minidom::Element;
use tokio_xmpp::parsers::bookmarks::{self, Storage, Url};
use tokio_xmpp::parsers::bookmarks2::Conference;
use tokio_xmpp::parsers::data_forms::{DataForm, DataFormType, Field};
use tokio_xmpp::parsers::iq::Iq;
use tokio_xmpp::parsers::message::Message;
use tokio_xmpp::parsers::private::Query as PrivateQuery;
use tokio_xmpp::parsers::pubsub::event::{Event as PubSubEvent, Payload};
use tokio_xmpp::parsers::pubsub::pubsub::{Item, Items, Publish, PublishOptions, Retract};
use tokio_xmpp::parsers::pubsub::{ItemId, NodeName, PubSub};
use tokio_xmpp::parsers::stanza_error::{DefinedCondition, StanzaError};

use super::{Pending, Session};
use crate::{Bookmark, Event, MAX_BOOKMARKS};

/// Węzeł PEP zakładek (XEP-0402).
pub(crate) const NS_BOOKMARKS: &str = "urn:xmpp:bookmarks:1";
const NS_PUBLISH_OPTIONS: &str = "http://jabber.org/protocol/pubsub#publish-options";

/// Gdzie serwer trzyma zakładki.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Store {
    /// Węzeł PEP (XEP-0402).
    Pep,
    /// Prywatny schowek XML (XEP-0048 + XEP-0049).
    Private,
}

/// Zakładki pobrane z serwera.
#[derive(Debug)]
pub(super) struct Bookmarks {
    store: Store,
    rooms: Vec<(BareJid, Conference)>,
    /// Odnośniki ze schowka XEP-0048 – oddawane bez zmian przy zapisie listy.
    urls: Vec<Url>,
}

/// Adres pokoju z zakładki: z częścią lokalną, bez zasobu.
fn room_jid(s: &str) -> Option<BareJid> {
    let jid = s.trim().to_lowercase().parse::<BareJid>().ok()?;
    jid.node().is_some().then_some(jid)
}

/// Zakładka dla aplikacji (oczyszczona).
fn to_bookmark(jid: &BareJid, c: &Conference) -> Bookmark {
    Bookmark {
        room: jid.to_string(),
        name: hejka_core::contact::clean_text(
            c.name.as_deref().unwrap_or_default(),
            hejka_core::contact::MAX_NAME,
        ),
        nick: c
            .nick
            .as_ref()
            .and_then(|n| hejka_core::room::clean_nick(n.as_str()))
            .unwrap_or_default(),
        autojoin: c.autojoin,
    }
}

/// Dopisanie albo zastąpienie pokoju na liście (do limitu).
fn upsert(rooms: &mut Vec<(BareJid, Conference)>, jid: BareJid, c: Conference) {
    if let Some(r) = rooms.iter_mut().find(|(j, _)| *j == jid) {
        r.1 = c;
    } else if rooms.len() < MAX_BOOKMARKS {
        rooms.push((jid, c));
    }
}

/// Pozycje węzła PEP z odpowiedzi albo powiadomienia: identyfikator pozycji to adres pokoju.
fn pep_rooms<'a>(
    items: impl Iterator<Item = (Option<&'a ItemId>, Option<&'a Element>)>,
) -> Vec<(BareJid, Conference)> {
    let mut rooms = Vec::new();
    for (id, payload) in items {
        let (Some(jid), Some(c)) = (
            id.and_then(|i| room_jid(&i.0)),
            payload.and_then(|p| Conference::try_from(p.clone()).ok()),
        ) else {
            continue;
        };
        upsert(&mut rooms, jid, c);
    }
    rooms
}

/// Ustawienia węzła zakładek (XEP-0402 §3): prywatny, trwały, bez limitu pozycji.
fn publish_options() -> PublishOptions {
    let fields = [
        ("pubsub#persist_items", "true"),
        ("pubsub#max_items", "max"),
        ("pubsub#send_last_published_item", "never"),
        ("pubsub#access_model", "whitelist"),
    ]
    .into_iter()
    .map(|(var, value)| Field::text_single(var, value))
    .collect();
    PublishOptions {
        form: Some(DataForm::new(
            DataFormType::Submit,
            NS_PUBLISH_OPTIONS,
            fields,
        )),
    }
}

impl Session {
    /// Po zalogowaniu: najpierw zakładki XEP-0402, przy braku – XEP-0048.
    pub(super) async fn fetch_bookmarks(&mut self) {
        let id = self.track(Pending::Bookmarks(Store::Pep), None);
        let q = PubSub::Items(Items::new(NS_BOOKMARKS));
        self.send(Iq::from_get(id, q)).await;
    }

    async fn fetch_private_bookmarks(&mut self) {
        let id = self.track(Pending::Bookmarks(Store::Private), None);
        let q = PrivateQuery {
            storage: Storage::new(),
        };
        self.send(Iq::from_get(id, q)).await;
    }

    pub(super) async fn bookmarks_result(&mut self, store: Store, payload: Option<Element>) {
        let (rooms, urls) = match store {
            Store::Pep => {
                let rooms = match payload.map(PubSub::try_from) {
                    Some(Ok(PubSub::Items(items))) => pep_rooms(
                        items
                            .items
                            .iter()
                            .map(|i| (i.id.as_ref(), i.payload.as_ref())),
                    ),
                    _ => Vec::new(),
                };
                (rooms, Vec::new())
            }
            Store::Private => {
                let Some(Ok(q)) = payload.map(PrivateQuery::try_from) else {
                    return;
                };
                let mut rooms = Vec::new();
                for c in q.storage.conferences {
                    let (jid, c) = c.into_bookmarks2();
                    if let Some(jid) = room_jid(jid.as_str()) {
                        upsert(&mut rooms, jid, c);
                    }
                }
                let mut urls = q.storage.urls;
                urls.truncate(MAX_BOOKMARKS);
                (rooms, urls)
            }
        };
        self.bookmarks = Some(Bookmarks { store, rooms, urls });
        self.emit_bookmarks();
    }

    pub(super) async fn bookmarks_error(&mut self, store: Store, error: &StanzaError) {
        match (store, &error.defined_condition) {
            // Pusty albo jeszcze nieutworzony węzeł – serwer obsługuje XEP-0402, zakładek brak.
            (Store::Pep, DefinedCondition::ItemNotFound) => {
                self.bookmarks_result(Store::Pep, None).await;
            }
            (Store::Pep, _) => self.fetch_private_bookmarks().await,
            // Bez zakładek na serwerze – zostają lokalne ulubione.
            (Store::Private, _) => {}
        }
    }

    fn emit_bookmarks(&self) {
        let Some(b) = &self.bookmarks else { return };
        let rooms = b.rooms.iter().map(|(j, c)| to_bookmark(j, c)).collect();
        self.emit(Event::Bookmarks { rooms });
    }

    /// Zapis zakładki (dopisanie albo zmiana). Hasło i rozszerzenia istniejącej zostają.
    pub(super) async fn set_bookmark(&mut self, b: Bookmark) {
        let Some(jid) = room_jid(&b.room) else { return };
        let Some(bm) = self.bookmarks.as_mut() else {
            return;
        };
        let nick = if b.nick.trim().is_empty() {
            None
        } else {
            match hejka_core::room::clean_nick(&b.nick).and_then(|n| n.parse::<ResourcePart>().ok())
            {
                Some(n) => Some(n),
                None => return,
            }
        };
        let name = hejka_core::contact::clean_text(&b.name, hejka_core::contact::MAX_NAME);
        let mut c = bm
            .rooms
            .iter()
            .find(|(j, _)| *j == jid)
            .map(|(_, c)| c.clone())
            .unwrap_or_default();
        c.autojoin = b.autojoin;
        c.name = (!name.is_empty()).then_some(name);
        c.nick = nick;
        if !bm.rooms.iter().any(|(j, _)| *j == jid) && bm.rooms.len() >= MAX_BOOKMARKS {
            return;
        }
        upsert(&mut bm.rooms, jid.clone(), c.clone());
        match bm.store {
            Store::Pep => {
                let id = self.track(Pending::BookmarkSet, None);
                let q = PubSub::Publish {
                    publish: Publish {
                        node: NodeName(NS_BOOKMARKS.into()),
                        items: vec![Item {
                            id: Some(ItemId(jid.to_string())),
                            publisher: None,
                            payload: Some(c.into()),
                        }],
                    },
                    publish_options: Some(publish_options()),
                };
                self.send(Iq::from_set(id, q)).await;
            }
            Store::Private => self.write_private_bookmarks().await,
        }
    }

    /// Usunięcie zakładki pokoju.
    pub(super) async fn remove_bookmark(&mut self, room: &str) {
        let Some(jid) = room_jid(room) else { return };
        let Some(bm) = self.bookmarks.as_mut() else {
            return;
        };
        let before = bm.rooms.len();
        bm.rooms.retain(|(j, _)| *j != jid);
        let store = bm.store;
        match store {
            Store::Pep => {
                let id = self.track(Pending::BookmarkSet, None);
                let q = PubSub::Retract(Retract {
                    node: NodeName(NS_BOOKMARKS.into()),
                    notify: true,
                    items: vec![Item {
                        id: Some(ItemId(jid.to_string())),
                        publisher: None,
                        payload: None,
                    }],
                });
                self.send(Iq::from_set(id, q)).await;
            }
            Store::Private if before != bm.rooms.len() => self.write_private_bookmarks().await,
            Store::Private => {}
        }
    }

    /// XEP-0048: cała lista naraz; powiadomień nie ma – lista wraca od razu do aplikacji.
    async fn write_private_bookmarks(&mut self) {
        let Some(bm) = &self.bookmarks else { return };
        let conferences = bm
            .rooms
            .iter()
            .map(|(jid, c)| bookmarks::Conference {
                autojoin: c.autojoin,
                jid: jid.clone(),
                name: c.name.clone(),
                nick: c.nick.clone(),
                password: c.password.clone(),
            })
            .collect();
        let q = PrivateQuery {
            storage: Storage {
                conferences,
                urls: bm.urls.clone(),
            },
        };
        let id = self.track(Pending::BookmarkSet, None);
        self.send(Iq::from_set(id, q)).await;
        self.emit_bookmarks();
    }

    /// Powiadomienie PEP o zmianie zakładek (z tego albo innego urządzenia). `true` – obsłużone.
    pub(super) fn bookmarks_message_in(&mut self, m: &Message) -> bool {
        let Some(event) = m
            .payloads
            .iter()
            .find(|p| p.is("event", super::files::NS_PUBSUB_EVENT))
            .and_then(|p| PubSubEvent::try_from(p.clone()).ok())
        else {
            return false;
        };
        let node = match &event.payload {
            Payload::Items { node, .. }
            | Payload::Purge { node }
            | Payload::Delete { node, .. } => node,
            _ => return false,
        };
        if node.0 != NS_BOOKMARKS {
            return false;
        }
        // Tylko od własnego konta (bez zasobu) – cudzych zakładek nie przyjmujemy.
        if m.from
            .as_ref()
            .is_some_and(|f| f.resource().is_some() || f.to_bare() != self.me)
        {
            return true;
        }
        let Some(bm) = self.bookmarks.as_mut().filter(|b| b.store == Store::Pep) else {
            return true;
        };
        match event.payload {
            Payload::Items {
                published,
                retracted,
                ..
            } => {
                for (jid, c) in pep_rooms(
                    published
                        .iter()
                        .map(|i| (i.id.as_ref(), i.payload.as_ref())),
                ) {
                    upsert(&mut bm.rooms, jid, c);
                }
                for id in retracted {
                    if let Some(jid) = room_jid(&id.0) {
                        bm.rooms.retain(|(j, _)| *j != jid);
                    }
                }
            }
            _ => bm.rooms.clear(),
        }
        self.emit_bookmarks();
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn room_address_and_cleaning() {
        assert_eq!(
            room_jid(" Kawa@MUC.x ").map(|j| j.to_string()).as_deref(),
            Some("kawa@muc.x")
        );
        assert!(room_jid("muc.x").is_none());
        assert!(room_jid("a@b/c").is_none());
        let c: Conference = format!(
            "<conference xmlns='{NS_BOOKMARKS}' autojoin='true' name='  Kawa\t'>\
             <nick>Ola</nick><password>tajne</password></conference>"
        )
        .parse::<Element>()
        .unwrap()
        .try_into()
        .unwrap();
        let b = to_bookmark(&room_jid("kawa@muc.x").unwrap(), &c);
        assert_eq!(
            b,
            Bookmark {
                room: "kawa@muc.x".into(),
                name: "Kawa".into(),
                nick: "Ola".into(),
                autojoin: true,
            }
        );
    }

    #[test]
    fn pep_items_need_room_id_and_conference() {
        let ok: Element = format!("<conference xmlns='{NS_BOOKMARKS}'/>")
            .parse()
            .unwrap();
        let bad: Element = "<x xmlns='y'/>".parse().unwrap();
        let (a, b, c) = (
            ItemId("kawa@muc.x".into()),
            ItemId("bez-malpy".into()),
            ItemId("Kawa@muc.x".into()),
        );
        let rooms = pep_rooms(
            [
                (Some(&a), Some(&ok)),
                (Some(&b), Some(&ok)),
                (None, Some(&ok)),
                (Some(&a), Some(&bad)),
                (Some(&c), Some(&ok)),
            ]
            .into_iter(),
        );
        assert_eq!(rooms.len(), 1);
        assert_eq!(rooms[0].0.as_str(), "kawa@muc.x");
    }
}
