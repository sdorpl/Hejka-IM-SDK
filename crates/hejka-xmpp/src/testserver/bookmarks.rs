//! Zakładki pokojów serwera testowego: węzeł PEP `urn:xmpp:bookmarks:1` (XEP-0402, wiele
//! pozycji, wycofywanie, powiadomienia tylko do sesji właściciela) i prywatny schowek XML
//! z `storage:bookmarks` (XEP-0048 + XEP-0049). Bez XEP-0402 ([`Store::no_pep`]) – jak starszy
//! serwer: zapytanie o węzeł kończy się błędem.

use std::collections::HashMap;

use tokio_xmpp::jid::{FullJid, Jid};
use tokio_xmpp::minidom::Element;
use tokio_xmpp::parsers::iq::Iq;
use tokio_xmpp::parsers::stanza_error::DefinedCondition;

use super::{Shared, error_reply};

const NS_BOOKMARKS: &str = "urn:xmpp:bookmarks:1";
const NS_PUBSUB: &str = "http://jabber.org/protocol/pubsub";
const NS_EVENT: &str = "http://jabber.org/protocol/pubsub#event";
const NS_PRIVATE: &str = "jabber:iq:private";
const NS_STORAGE: &str = "storage:bookmarks";

#[derive(Default)]
pub(super) struct Store {
    /// XEP-0402 według nazwy użytkownika: identyfikator pozycji (adres pokoju) → `conference`.
    pep: HashMap<String, Vec<(String, Element)>>,
    /// XEP-0048 według nazwy użytkownika: element `storage`.
    private: HashMap<String, Element>,
    /// Serwer bez XEP-0402.
    pub(super) no_pep: bool,
}

fn el(name: &str, ns: &str) -> Element {
    Element::builder(name, ns).build()
}

fn with_attr(mut e: Element, name: &'static str, value: &str) -> Element {
    let name = tokio_xmpp::minidom::rxml::NcName::try_from(name).expect("nazwa atrybutu");
    e.set_attr(
        tokio_xmpp::minidom::rxml::Namespace::NONE,
        name,
        value.to_owned(),
    );
    e
}

fn result(id: String, me: &FullJid, payload: Option<Element>) -> Element {
    Element::from(Iq::Result {
        from: None,
        to: Some(me.clone().into()),
        id,
        payload,
    })
}

impl Store {
    /// Adresy pokojów w zakładkach konta `local` (XEP-0402 albo XEP-0048).
    pub(super) fn rooms(&self, local: &str) -> Vec<String> {
        if let Some(items) = self.pep.get(local) {
            return items.iter().map(|(id, _)| id.clone()).collect();
        }
        self.private
            .get(local)
            .map(|s| {
                s.children()
                    .filter_map(|c| c.attr("jid").map(str::to_owned))
                    .collect()
            })
            .unwrap_or_default()
    }
}

/// Zakładka XEP-0402 (z innego urządzenia).
pub(super) fn conference(name: &str, autojoin: bool) -> Element {
    let c = with_attr(el("conference", NS_BOOKMARKS), "name", name);
    with_attr(c, "autojoin", if autojoin { "true" } else { "false" })
}

/// Zmiana węzła z innego urządzenia: zapis i powiadomienie sesji właściciela.
pub(super) fn publish(st: &mut Shared, local: &str, room: &str, conference: Element) {
    let items = st.bookmarks.pep.entry(local.to_owned()).or_default();
    items.retain(|(id, _)| id != room);
    items.push((room.to_owned(), conference.clone()));
    let mut item = with_attr(el("item", NS_EVENT), "id", room);
    item.append_child(conference);
    notify(st, local, item);
}

fn notify(st: &Shared, local: &str, change: Element) {
    let mut items = with_attr(el("items", NS_EVENT), "node", NS_BOOKMARKS);
    items.append_child(change);
    let mut event = el("event", NS_EVENT);
    event.append_child(items);
    let owner = format!("{local}@{}", st.domain);
    for (jid, s) in &st.sessions {
        if jid.node().is_some_and(|l| l.as_str() == local) {
            let mut m = with_attr(el("message", "jabber:client"), "from", &owner);
            m = with_attr(m, "to", &jid.to_string());
            m = with_attr(m, "type", "headline");
            m.append_child(event.clone());
            let _ = s.tx.send(m);
        }
    }
}

pub(super) fn iq(st: &mut Shared, me: &FullJid, iq: &Iq) -> Option<Option<Element>> {
    let (set, to, id, payload) = match iq {
        Iq::Get {
            to, id, payload, ..
        } => (false, to, id, payload),
        Iq::Set {
            to, id, payload, ..
        } => (true, to, id, payload),
        _ => return None,
    };
    if to.as_ref().is_some_and(|t| t.to_bare() != me.to_bare()) {
        return None;
    }
    let local = me.node()?.as_str().to_owned();
    let err = |c| Some(Some(error_reply(id.clone(), Jid::from(me.clone()), c)));
    if payload.is("query", NS_PRIVATE) {
        let storage = payload.get_child("storage", NS_STORAGE)?;
        if set {
            st.bookmarks.private.insert(local, storage.clone());
            return Some(Some(result(id.clone(), me, None)));
        }
        let stored = st
            .bookmarks
            .private
            .get(&local)
            .cloned()
            .unwrap_or_else(|| el("storage", NS_STORAGE));
        let mut q = el("query", NS_PRIVATE);
        q.append_child(stored);
        return Some(Some(result(id.clone(), me, Some(q))));
    }
    if !payload.is("pubsub", NS_PUBSUB) {
        return None;
    }
    let op = payload.children().next()?;
    if op.attr("node") != Some(NS_BOOKMARKS) {
        return None;
    }
    if st.bookmarks.no_pep {
        return err(DefinedCondition::ServiceUnavailable);
    }
    match (set, op.name()) {
        (false, "items") => {
            let items = st.bookmarks.pep.get(&local).filter(|i| !i.is_empty());
            let Some(items) = items else {
                return err(DefinedCondition::ItemNotFound);
            };
            let mut list = with_attr(el("items", NS_PUBSUB), "node", NS_BOOKMARKS);
            for (iid, c) in items {
                let mut item = with_attr(el("item", NS_PUBSUB), "id", iid);
                item.append_child(c.clone());
                list.append_child(item);
            }
            let mut q = el("pubsub", NS_PUBSUB);
            q.append_child(list);
            Some(Some(result(id.clone(), me, Some(q))))
        }
        (true, "publish") => {
            let item = op.get_child("item", NS_PUBSUB)?;
            let (Some(room), Some(c)) =
                (item.attr("id"), item.get_child("conference", NS_BOOKMARKS))
            else {
                return err(DefinedCondition::BadRequest);
            };
            let (room, c) = (room.to_owned(), c.clone());
            publish(st, &local, &room, c);
            Some(Some(result(id.clone(), me, None)))
        }
        (true, "retract") => {
            let room = op.get_child("item", NS_PUBSUB)?.attr("id")?.to_owned();
            if let Some(items) = st.bookmarks.pep.get_mut(&local) {
                items.retain(|(iid, _)| *iid != room);
            }
            notify(st, &local, with_attr(el("retract", NS_EVENT), "id", &room));
            Some(Some(result(id.clone(), me, None)))
        }
        _ => err(DefinedCondition::FeatureNotImplemented),
    }
}
