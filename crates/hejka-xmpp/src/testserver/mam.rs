//! Archiwum wiadomości serwera testowego (MAM, XEP-0313): wiadomości `chat` z treścią obu stron,
//! zapytania o własne archiwum z datą początkową (`start`) i stronami (`after`, `max`).

use std::sync::Mutex;

use tokio_xmpp::jid::{BareJid, FullJid, Jid};
use tokio_xmpp::minidom::Element;
use tokio_xmpp::parsers::date::DateTime;
use tokio_xmpp::parsers::delay::Delay;
use tokio_xmpp::parsers::forwarding::Forwarded;
use tokio_xmpp::parsers::iq::Iq;
use tokio_xmpp::parsers::mam::{Fin, Query, Result_};
use tokio_xmpp::parsers::message::{Lang, Message, MessageType};
use tokio_xmpp::parsers::rsm::{First, SetResult};
use tokio_xmpp::parsers::stanza_error::DefinedCondition;

use super::{Shared, error_reply, lock};

const NS_MAM: &str = "urn:xmpp:mam:2";
const MAX_PAGE: usize = 100;

fn local_of(jid: &Jid) -> Option<String> {
    jid.node().map(|n| n.as_str().to_owned())
}

/// Zapisuje wiadomość w archiwach nadawcy i adresata (użytkowników serwera). Zwraca
/// identyfikator i konto adresata – do `stanza-id`.
pub(super) fn record(st: &mut Shared, m: &Message) -> Option<(String, BareJid)> {
    if m.type_ != MessageType::Chat || m.bodies.is_empty() {
        return None;
    }
    let (from, to) = (m.from.as_ref()?, m.to.as_ref()?);
    if !to.domain().as_str().eq(&st.domain) {
        return None;
    }
    st.next_archive += 1;
    let id = format!("arch-{}", st.next_archive);
    let now = chrono::Utc::now().timestamp();
    for owner in [local_of(from), local_of(to)].into_iter().flatten() {
        if st.users.contains_key(&owner) {
            st.archives
                .entry(owner)
                .or_default()
                .push((id.clone(), now, m.clone()));
        }
    }
    let by = to.to_bare();
    st.users
        .contains_key(&local_of(to).unwrap_or_default())
        .then_some((id, by))
}

pub(super) fn add(
    st: &mut Shared,
    owner: &str,
    from: &str,
    to: &str,
    body: &str,
    time: i64,
) -> String {
    st.next_archive += 1;
    let id = format!("arch-{}", st.next_archive);
    let mut m = Message::new(to.parse::<Jid>().ok());
    m.type_ = MessageType::Chat;
    m.from = from.parse::<Jid>().ok();
    m.id = Some(tokio_xmpp::parsers::message::Id(format!("m-{id}")));
    m.bodies.insert(Lang(String::new()), body.to_owned());
    st.archives
        .entry(owner.to_owned())
        .or_default()
        .push((id.clone(), time, m));
    id
}

/// Zapytanie o własne archiwum.
pub(super) fn iq(shared: &Mutex<Shared>, me: &FullJid, iq: &Iq) -> Option<Option<Element>> {
    let Iq::Set {
        to, id, payload, ..
    } = iq
    else {
        return None;
    };
    if !payload.is("query", NS_MAM) || to.as_ref().is_some_and(|t| t.to_bare() != me.to_bare()) {
        return None;
    }
    let Ok(query) = Query::try_from(payload.clone()) else {
        return Some(Some(error_reply(
            id.clone(),
            me.clone().into(),
            DefinedCondition::BadRequest,
        )));
    };
    let start = query
        .form
        .as_ref()
        .and_then(|f| f.fields.iter().find(|x| x.var.as_deref() == Some("start")))
        .and_then(|f| f.values.first())
        .and_then(|v| v.parse::<DateTime>().ok())
        .map(|d| d.0.timestamp());
    let (max, after) = match &query.set {
        Some(set) => (set.max, set.after.clone()),
        None => (None, None),
    };
    let max = max.unwrap_or(MAX_PAGE).min(MAX_PAGE);
    let st = lock(shared);
    let local = me.node().map(|n| n.as_str()).unwrap_or_default();
    let all: Vec<&(String, i64, Message)> = st
        .archives
        .get(local)
        .map(|a| {
            a.iter()
                .filter(|(_, t, _)| start.is_none_or(|s| *t >= s))
                .collect()
        })
        .unwrap_or_default();
    let from = match &after {
        None => 0,
        Some(after) => match all.iter().position(|(i, _, _)| i == after) {
            Some(p) => p + 1,
            None => {
                return Some(Some(error_reply(
                    id.clone(),
                    me.clone().into(),
                    DefinedCondition::ItemNotFound,
                )));
            }
        },
    };
    let page: Vec<_> = all.iter().skip(from).take(max).collect();
    let session = st.sessions.get(me)?;
    for (aid, time, m) in &page {
        let result = Result_ {
            id: aid.clone(),
            queryid: query.queryid.clone(),
            forwarded: Forwarded {
                delay: Some(Delay {
                    from: None,
                    stamp: DateTime(
                        chrono::DateTime::from_timestamp(*time, 0)
                            .unwrap_or_default()
                            .fixed_offset(),
                    ),
                    data: None,
                }),
                message: m.clone(),
            },
        };
        let mut wrapper = Message::new(Some(Jid::from(me.clone())));
        wrapper.from = Some(Jid::from(me.to_bare()));
        wrapper.payloads.push(Element::from(result));
        let _ = session.tx.send(Element::from(wrapper));
    }
    let fin = Fin {
        complete: from + page.len() >= all.len(),
        set: SetResult {
            first: page.first().map(|(i, _, _)| First {
                index: None,
                item: i.clone(),
            }),
            last: page.last().map(|(i, _, _)| i.clone()),
            count: Some(all.len()),
        },
    };
    // Wynik zapytania po wiadomościach – tą samą kolejką (jak prawdziwy serwer).
    let _ = session.tx.send(Element::from(Iq::Result {
        from: None,
        to: Some(me.clone().into()),
        id: id.clone(),
        payload: Some(fin.into()),
    }));
    Some(None)
}
