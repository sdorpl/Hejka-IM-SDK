//! Komendy Ad-Hoc (XEP-0050): wykonanie komendy usługi albo klienta, kolejne kroki formularza
//! i wynik. Listę komend daje zwykłe `disco#items` z węzłem [`NODE`]. Odpowiedź (stan, akcje,
//! uwagi, formularz) jest obcą daną – limity i oczyszczanie jak przy innych formularzach.

use hejka_core::contact::clean_text;
use hejka_core::room::Form;
use tokio_xmpp::jid::Jid;
use tokio_xmpp::minidom::Element;
use tokio_xmpp::minidom::rxml::{Namespace, xml_ncname};
use tokio_xmpp::parsers::data_forms::DataForm;
use tokio_xmpp::parsers::stanza_error::StanzaError;

use super::muc::{form_of, submit_typed};
use super::services::error_text;
use super::{Pending, Session};
use crate::{AdHocAction, AdHocNote, AdHocStatus, Event};

/// Przestrzeń nazw i węzeł listy komend.
pub(crate) const NODE: &str = "http://jabber.org/protocol/commands";
const NS_DATA: &str = "jabber:x:data";
/// Najwięcej uwag w jednej odpowiedzi i najdłuższa uwaga.
const MAX_NOTES: usize = 20;
const MAX_NOTE: usize = 2000;
/// Najdłuższy węzeł komendy i identyfikator sesji.
const MAX_NODE: usize = 1024;
const MAX_SESSION: usize = 256;

fn action_name(a: AdHocAction) -> &'static str {
    match a {
        AdHocAction::Execute => "execute",
        AdHocAction::Next => "next",
        AdHocAction::Prev => "prev",
        AdHocAction::Complete => "complete",
        AdHocAction::Cancel => "cancel",
    }
}

fn action_of(name: &str) -> Option<AdHocAction> {
    Some(match name {
        "execute" => AdHocAction::Execute,
        "next" => AdHocAction::Next,
        "prev" => AdHocAction::Prev,
        "complete" => AdHocAction::Complete,
        "cancel" => AdHocAction::Cancel,
        _ => return None,
    })
}

/// Odpowiedź `<command/>` → zdarzenie dla aplikacji i `FORM_TYPE` formularza (pusty – brak).
fn result_of(jid: String, node: String, c: &Element) -> (Event, String) {
    let status = match c.attr("status") {
        Some("completed") => AdHocStatus::Completed,
        Some("canceled") => AdHocStatus::Canceled,
        _ => AdHocStatus::Executing,
    };
    let session = c
        .attr("sessionid")
        .filter(|s| !s.is_empty() && s.len() <= MAX_SESSION)
        .map(|s| clean_text(s, MAX_SESSION));
    let (actions, default) = match c.get_child("actions", NODE) {
        Some(a) => {
            let mut list: Vec<AdHocAction> = a
                .children()
                .filter_map(|x| action_of(x.name()))
                .filter(|x| !matches!(x, AdHocAction::Execute | AdHocAction::Cancel))
                .collect();
            list.dedup();
            let default = a.attr("execute").and_then(action_of);
            (list, default)
        }
        None => (Vec::new(), None),
    };
    let notes = c
        .children()
        .filter(|x| x.is("note", NODE))
        .take(MAX_NOTES)
        .map(|n| AdHocNote {
            kind: match n.attr("type") {
                Some("warn") => "warn",
                Some("error") => "error",
                _ => "info",
            }
            .into(),
            text: clean_text(&n.text(), MAX_NOTE),
        })
        .collect();
    let df = c
        .get_child("x", NS_DATA)
        .and_then(|x| DataForm::try_from(x.clone()).ok());
    let form_type = df
        .as_ref()
        .and_then(DataForm::form_type)
        .filter(|t| t.len() <= MAX_NODE)
        .unwrap_or_default()
        .to_owned();
    let form = df.map(|df| Box::new(form_of(df)));
    let ev = Event::AdHoc {
        jid,
        node,
        session,
        status,
        actions,
        default,
        notes,
        form,
    };
    (ev, form_type)
}

impl Session {
    /// Wykonanie komendy albo kolejny krok sesji (`session`); `answer` – wypełniony formularz.
    pub(super) async fn adhoc(
        &mut self,
        jid: &str,
        node: &str,
        session: Option<String>,
        action: AdHocAction,
        answer: Option<Vec<(String, Vec<String>)>>,
    ) {
        let Ok(to) = jid.trim().parse::<Jid>() else {
            return self.emit(Event::Error("Nieprawidłowy adres".into()));
        };
        let node = node.trim();
        if node.is_empty() || node.len() > MAX_NODE || node.chars().any(char::is_control) {
            return self.emit(Event::Error("Nieprawidłowa komenda".into()));
        }
        let mut cmd = Element::builder("command", NODE)
            .attr(xml_ncname!("node").into(), node.to_owned())
            .attr(xml_ncname!("action").into(), action_name(action))
            .build();
        if let Some(s) = session.filter(|s| !s.is_empty() && s.len() <= MAX_SESSION) {
            cmd.set_attr(Namespace::NONE, xml_ncname!("sessionid").into(), s);
        }
        if let Some(answer) = answer.filter(|_| action != AdHocAction::Cancel) {
            let known = self.adhoc_forms.get(&(to.to_string(), node.to_owned()));
            let form_type = known.map_or("", |(_, t)| t.as_str());
            let mut df = submit_typed(form_type, known.map(|(f, _)| f), &answer);
            if form_type.is_empty() {
                df.fields.retain(|f| f.var.as_deref() != Some("FORM_TYPE"));
            }
            cmd.append_child(df.into());
        }
        let pending = Pending::AdHoc(to.clone(), node.to_owned());
        self.iq_to(true, Some(to), pending, cmd).await;
    }

    pub(super) fn adhoc_result(&mut self, jid: Jid, node: String, payload: Option<Element>) {
        let Some(c) = payload.filter(|p| p.is("command", NODE)) else {
            return self.emit(Event::AdHocFailed {
                jid: jid.to_string(),
                node,
                reason: "usługa przysłała pustą odpowiedź".into(),
            });
        };
        let (ev, form_type) = result_of(jid.to_string(), node.clone(), &c);
        // Formularz zapamiętany – typy pól przy wysyłaniu kolejnego kroku.
        let key = (jid.to_string(), node);
        match &ev {
            Event::AdHoc {
                form: Some(f),
                status: AdHocStatus::Executing,
                ..
            } => {
                if self.adhoc_forms.len() >= 32 {
                    self.adhoc_forms.clear();
                }
                self.adhoc_forms.insert(key, ((**f).clone(), form_type));
            }
            _ => {
                self.adhoc_forms.remove(&key);
            }
        }
        self.emit(ev);
    }

    pub(super) fn adhoc_error(&mut self, jid: Jid, node: String, error: &StanzaError) {
        self.adhoc_forms.remove(&(jid.to_string(), node.clone()));
        self.emit(Event::AdHocFailed {
            jid: jid.to_string(),
            node,
            reason: error_text(error),
        });
    }
}

/// Formularz i jego `FORM_TYPE` zapamiętane dla (adres, węzeł).
pub(crate) type Forms = std::collections::HashMap<(String, String), (Form, String)>;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn command_response_is_parsed_and_limited() {
        let el: Element = format!(
            "<command xmlns='{NODE}' node='n' sessionid='s1' status='executing'>\
             <actions execute='complete'><prev/><complete/><bogus/></actions>\
             <note type='warn'>uwaga{}</note>\
             <x xmlns='jabber:x:data' type='form'><title>T</title>\
             <field var='a' type='text-single' label='A'><value>1</value></field></x></command>",
            "x".repeat(3000)
        )
        .parse()
        .unwrap();
        let (
            Event::AdHoc {
                session,
                status,
                actions,
                default,
                notes,
                form,
                ..
            },
            _,
        ) = result_of("j".into(), "n".into(), &el)
        else {
            panic!()
        };
        assert_eq!(session.as_deref(), Some("s1"));
        assert_eq!(status, AdHocStatus::Executing);
        assert_eq!(actions, [AdHocAction::Prev, AdHocAction::Complete]);
        assert_eq!(default, Some(AdHocAction::Complete));
        assert_eq!(notes[0].kind, "warn");
        assert!(notes[0].text.chars().count() <= MAX_NOTE);
        assert_eq!(form.unwrap().fields[0].var, "a");

        let done: Element = format!("<command xmlns='{NODE}' node='n' status='completed'/>")
            .parse()
            .unwrap();
        assert!(matches!(
            result_of("j".into(), "n".into(), &done).0,
            Event::AdHoc {
                status: AdHocStatus::Completed,
                form: None,
                ..
            }
        ));
    }
}
