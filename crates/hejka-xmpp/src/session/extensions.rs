//! Rozszerzenia XMPP wtyczek (API 3, punkt 8 etapu 8; wzór `SendXML`, `Interpret/XML`, `SetAgent`).
//! Sesja zna przestrzenie nazw włączonych wtyczek: zapytania IQ do nas w tych przestrzeniach idą do
//! aplikacji (odpowiada wtyczka), elementy z nich w wiadomościach i obecnościach – jako
//! [`Event::PluginExtension`]; przestrzenie są w `disco#info` i skrócie caps. Wtyczka wysyła
//! zapytania IQ i wiadomości z elementem ze swojej przestrzeni – element buduje i sprawdza
//! [`XmlElement::build`]; identyfikatora i nadawcy strofy wtyczka nie podaje.

use tokio_xmpp::jid::Jid;
use tokio_xmpp::minidom::Element;
use tokio_xmpp::parsers::iq::Iq;
use tokio_xmpp::parsers::message::{Lang, Message, MessageType};
use tokio_xmpp::parsers::stanza_error::{DefinedCondition, StanzaError};

use super::{Pending, Session};
use crate::{Event, XmlElement};

/// Najwięcej przestrzeni nazw wszystkich wtyczek razem.
const MAX_SESSION_NAMESPACES: usize = 64;
/// Najwięcej zapytań do nas czekających na odpowiedź wtyczki.
const MAX_PLUGIN_IN: usize = 32;
/// Najwięcej elementów wtyczek z jednej strofy.
const MAX_EXTENSIONS: usize = 4;

/// Warunek błędu strofy jako nazwa elementu (RFC 6120 §8.3.3, np. „service-unavailable”).
pub(super) fn condition_name(c: &DefinedCondition) -> String {
    let debug = format!("{c:?}");
    let mut out = String::new();
    for (i, ch) in debug
        .chars()
        .take_while(|c| c.is_ascii_alphanumeric())
        .enumerate()
    {
        if ch.is_ascii_uppercase() && i > 0 {
            out.push('-');
        }
        out.push(ch.to_ascii_lowercase());
    }
    out
}

/// Przestrzenie z aplikacji: tylko poprawne i spoza rdzenia, bez powtórzeń, do limitu.
pub(super) fn session_namespaces(list: Vec<String>) -> Vec<String> {
    let mut ns: Vec<String> = list
        .into_iter()
        .filter(|n| hejka_core::xmpp_ns::check_plugin_namespace(n).is_ok())
        .collect();
    ns.sort_unstable();
    ns.dedup();
    ns.truncate(MAX_SESSION_NAMESPACES);
    ns
}

impl Session {
    fn plugin_owns(&self, el: &Element) -> bool {
        let ns = el.ns();
        self.plugin_ns.contains(&ns)
    }

    pub(super) async fn set_plugin_namespaces(&mut self, list: Vec<String>) {
        let ns = session_namespaces(list);
        if ns == self.plugin_ns {
            return;
        }
        self.plugin_ns = ns;
        self.plugin_in.clear();
        self.refresh_caps().await;
    }

    /// Zapytanie IQ do nas: w przestrzeni wtyczki – do aplikacji (`true`), inaczej `false`.
    pub(super) async fn plugin_iq_in(
        &mut self,
        from: Option<Jid>,
        id: &str,
        set: bool,
        payload: &Element,
    ) -> bool {
        if !self.plugin_owns(payload) {
            return false;
        }
        let Some(el) = XmlElement::from_element(payload) else {
            self.reply_error(from, id.to_owned(), DefinedCondition::BadRequest)
                .await;
            return true;
        };
        if self.plugin_in.len() >= MAX_PLUGIN_IN {
            self.reply_error(from, id.to_owned(), DefinedCondition::ResourceConstraint)
                .await;
            return true;
        }
        self.next_id += 1;
        let key = self.next_id;
        let sender = from
            .as_ref()
            .map(|f| f.to_string())
            .unwrap_or_else(|| self.me.to_string());
        self.plugin_in.insert(key, (from, id.to_owned()));
        self.emit(Event::PluginIq {
            key,
            from: sender,
            set,
            payload: el,
        });
        true
    }

    /// Odpowiedź wtyczki na zapytanie do nas; zły element – „service-unavailable”.
    pub(super) async fn plugin_iq_reply(&mut self, key: u64, reply: Option<Option<XmlElement>>) {
        let Some((to, id)) = self.plugin_in.remove(&key) else {
            return;
        };
        let payload = match reply {
            Some(None) => Ok(None),
            Some(Some(e)) => e.build(&self.plugin_ns).map(Some),
            None => Err(String::new()),
        };
        match payload {
            Ok(payload) => {
                self.send(Iq::Result {
                    from: None,
                    to,
                    id,
                    payload,
                })
                .await
            }
            Err(_) => {
                self.reply_error(to, id, DefinedCondition::ServiceUnavailable)
                    .await
            }
        }
    }

    /// Zapytanie IQ wtyczki; odrzucone przed wysłaniem – od razu wynik z błędem.
    pub(super) async fn plugin_iq_out(
        &mut self,
        request: u64,
        to: &str,
        set: bool,
        payload: &XmlElement,
    ) {
        let fail = |s: &Self, c: &str| {
            s.emit(Event::PluginIqResult {
                request,
                result: Err(c.to_owned()),
            })
        };
        let Ok(to) = to.parse::<Jid>() else {
            return fail(self, "jid-malformed");
        };
        let Ok(el) = payload.build(&self.plugin_ns) else {
            return fail(self, "bad-request");
        };
        if !self.online {
            return fail(self, "remote-server-timeout");
        }
        let id = self.track(Pending::Plugin(request), Some(to.clone()));
        let iq = if set {
            Iq::Set {
                from: None,
                to: Some(to),
                id,
                payload: el,
            }
        } else {
            Iq::Get {
                from: None,
                to: Some(to),
                id,
                payload: el,
            }
        };
        self.send(iq).await;
    }

    pub(super) fn plugin_iq_result(&self, request: u64, payload: Option<Element>) {
        let result = match payload {
            None => Ok(None),
            Some(p) => XmlElement::from_element(&p)
                .map(Some)
                .ok_or_else(|| "undefined-condition".to_owned()),
        };
        self.emit(Event::PluginIqResult { request, result });
    }

    pub(super) fn plugin_iq_error(&self, request: u64, error: &StanzaError) {
        self.emit(Event::PluginIqResult {
            request,
            result: Err(condition_name(&error.defined_condition)),
        });
    }

    /// Wiadomość z elementem wtyczki.
    pub(super) async fn plugin_message(
        &mut self,
        to: &str,
        chat: bool,
        body: &str,
        payload: &XmlElement,
    ) {
        let (Ok(to), Ok(el)) = (to.parse::<Jid>(), payload.build(&self.plugin_ns)) else {
            return;
        };
        if !self.online {
            return;
        }
        let mut m = Message::new(Some(to));
        m.type_ = if chat {
            MessageType::Chat
        } else {
            MessageType::Normal
        };
        m.id = Some(tokio_xmpp::parsers::message::Id(self.new_id()));
        let body = hejka_core::contact::clean_message(body).0;
        if !body.trim().is_empty() {
            m = m.with_body(Lang(String::new()), body);
        }
        m.payloads.push(el);
        self.send(m).await;
    }

    /// Elementy wtyczek w wiadomości albo obecności (do [`MAX_EXTENSIONS`] z jednej strofy).
    pub(super) fn plugin_extensions(
        &self,
        from: Option<&Jid>,
        payloads: &[Element],
        presence: bool,
    ) {
        if self.plugin_ns.is_empty() {
            return;
        }
        let from = from
            .map(|f| f.to_string())
            .unwrap_or_else(|| self.me.to_string());
        for p in payloads
            .iter()
            .filter(|p| self.plugin_owns(p))
            .take(MAX_EXTENSIONS)
        {
            if let Some(payload) = XmlElement::from_element(p) {
                self.emit(Event::PluginExtension {
                    from: from.clone(),
                    presence,
                    payload,
                });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn condition_names_follow_the_rfc() {
        assert_eq!(
            condition_name(&DefinedCondition::ServiceUnavailable),
            "service-unavailable"
        );
        assert_eq!(condition_name(&DefinedCondition::BadRequest), "bad-request");
        assert_eq!(
            condition_name(&DefinedCondition::Gone { new_address: None }),
            "gone"
        );
    }

    #[test]
    fn session_namespaces_drop_core_and_repeats() {
        let ns = session_namespaces(vec![
            "urn:example:b".into(),
            "jabber:iq:roster".into(),
            "urn:example:a".into(),
            "urn:example:b".into(),
            "zła".into(),
        ]);
        assert_eq!(ns, ["urn:example:a", "urn:example:b"]);
    }
}
