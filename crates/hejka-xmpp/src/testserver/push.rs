//! Powiadomienia push serwera testowego (XEP-0357) z wbudowaną bramką `push.<domena>`.
//!
//! Klient włącza push (`enable` z adresem bramki, węzłem i adresem UnifiedPush w polu `endpoint`
//! opcji publikacji). Gdy wiadomość przychodzi do konta, które nie ma żadnego żywego połączenia
//! (brak sesji albo tylko sesje czekające na wznowienie, XEP-0198), serwer publikuje
//! powiadomienie: zapisuje je ([`super::TestServer::pushes`]), a dla bramki `push.<domena>`
//! wywołuje adres UnifiedPush (`POST`, jak bramka prawdziwa). Inne bramki – tylko zapis (serwer
//! testowy nie łączy się z innymi serwerami).

use tokio_xmpp::jid::{BareJid, FullJid};
use tokio_xmpp::minidom::Element;
use tokio_xmpp::parsers::iq::Iq;
use tokio_xmpp::parsers::push::{Disable, Enable};

use super::Shared;
use crate::session::push::{NS_PUSH, endpoint_of};

/// Włączona bramka konta.
#[derive(Clone, Debug)]
pub(super) struct Registration {
    service: BareJid,
    node: Option<String>,
    endpoint: Option<String>,
}

/// `enable`/`disable` od klienta – odpowiedź IQ; inne zapytania – `None`.
pub(super) fn iq(st: &mut Shared, me: &FullJid, iq: &Iq) -> Option<Option<Element>> {
    let Iq::Set {
        to, id, payload, ..
    } = iq
    else {
        return None;
    };
    if !payload.has_ns(NS_PUSH) || to.as_ref().is_some_and(|t| t.to_bare() != me.to_bare()) {
        return None;
    }
    let local = me.node().map(|n| n.as_str().to_owned()).unwrap_or_default();
    let ok = if payload.is("enable", NS_PUSH) {
        Enable::try_from(payload.clone()).ok().map(|e| {
            let endpoint = endpoint_of(&e);
            let list = st.push.entry(local).or_default();
            list.retain(|r| !(r.service == e.jid && r.node == e.node));
            list.push(Registration {
                service: e.jid,
                node: e.node,
                endpoint,
            });
        })
    } else if payload.is("disable", NS_PUSH) {
        Disable::try_from(payload.clone()).ok().map(|d| {
            if let Some(list) = st.push.get_mut(&local) {
                list.retain(|r| !(r.service == d.jid && (d.node.is_none() || r.node == d.node)));
            }
        })
    } else {
        None
    };
    Some(Some(match ok {
        Some(()) => super::services::result(id.clone(), me, &st.domain, None),
        None => super::error_reply(
            id.clone(),
            me.clone().into(),
            tokio_xmpp::parsers::stanza_error::DefinedCondition::BadRequest,
        ),
    }))
}

/// Wiadomość do konta `local`: bez żywego połączenia – powiadomienie do każdej włączonej bramki.
pub(super) fn notify(st: &mut Shared, local: &str) {
    let live = st.sessions.keys().any(|j| {
        j.node().is_some_and(|n| n.as_str() == local) && !st.detached.values().any(|d| d.me == *j)
    });
    if live {
        return;
    }
    let Some(list) = st.push.get(local).cloned() else {
        return;
    };
    let gateway = format!("push.{}", st.domain);
    for r in list {
        st.pushes
            .push((local.to_owned(), r.node.clone().unwrap_or_default()));
        if r.service.as_str() != gateway {
            continue;
        }
        if let Some(endpoint) = r.endpoint {
            // Treść bez danych rozmowy – bramka tylko budzi program.
            tokio::spawn(async move {
                let opts = crate::http::Options {
                    allow_local: true,
                    ..Default::default()
                };
                let body = br#"{"type":"urn:xmpp:push:0"}"#;
                if let Err(e) =
                    crate::http::post(&endpoint, body, "application/json", 1024, &opts).await
                {
                    eprintln!("serwer testowy: bramka push – {e}");
                }
            });
        }
    }
}
