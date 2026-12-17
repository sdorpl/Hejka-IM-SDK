//! Usługi XMPP: zmiana hasła (XEP-0077), wersja programu (XEP-0092), ostatnia aktywność
//! (XEP-0012), przeglądarka usług (XEP-0030), wyszukiwanie (XEP-0055) i rejestracja
//! w transportach (XEP-0077/0100), a także odpowiedzi programu na pytania innych o wersję,
//! aktywność i możliwości. Odpowiedzi z sieci są obce – czyszczone i ograniczane.

use hejka_core::account::Secret;
use hejka_core::contact::clean_text;
use hejka_core::room::{FieldKind, Form, FormField};
use tokio_xmpp::jid::{BareJid, Jid};
use tokio_xmpp::minidom::Element;
use tokio_xmpp::minidom::rxml::{Namespace, xml_ncname};
use tokio_xmpp::parsers::data_forms::DataForm;
use tokio_xmpp::parsers::iq::Iq;
use tokio_xmpp::parsers::stanza_error::{DefinedCondition, StanzaError};
use tokio_xmpp::parsers::time::TimeResult;

use super::muc::{form_of, submit_typed};
use super::{Pending, Session};
use crate::{DiscoItem, Event, Identity, Query, SearchResults, captcha};

pub(crate) const NS_REGISTER: &str = "jabber:iq:register";
pub(crate) const NS_VERSION: &str = "jabber:iq:version";
pub(crate) const NS_LAST: &str = "jabber:iq:last";
pub(crate) const NS_TIME: &str = "urn:xmpp:time";
pub(crate) const NS_SEARCH: &str = "jabber:iq:search";
pub(crate) const NS_DISCO_INFO: &str = "http://jabber.org/protocol/disco#info";
pub(crate) const NS_DISCO_ITEMS: &str = "http://jabber.org/protocol/disco#items";
const NS_DATA: &str = "jabber:x:data";

/// Najwięcej pozycji przeglądarki usług, możliwości, wyników wyszukiwania i kolumn.
pub const MAX_ITEMS: usize = 1000;
pub const MAX_FEATURES: usize = 500;
pub const MAX_ROWS: usize = 500;
pub const MAX_COLUMNS: usize = 30;
/// Najwięcej pól danych rozszerzonych `disco#info` (XEP-0128).
pub const MAX_EXTENDED: usize = 100;
const MAX_TEXT: usize = 1024;

/// Pola formularza bez `jabber:x:data` (starsze wyszukiwanie i rejestracja) – nazwy dla okna.
const LEGACY_FIELDS: &[(&str, &str)] = &[
    ("username", "Nazwa użytkownika"),
    ("nick", "Pseudonim"),
    ("password", "Hasło"),
    ("name", "Imię i nazwisko"),
    ("first", "Imię"),
    ("last", "Nazwisko"),
    ("email", "E-mail"),
    ("address", "Adres"),
    ("city", "Miasto"),
    ("state", "Województwo"),
    ("zip", "Kod pocztowy"),
    ("phone", "Telefon"),
    ("url", "Strona WWW"),
    ("date", "Data"),
    ("misc", "Inne"),
    ("text", "Tekst"),
    ("key", "Klucz"),
];

fn text(s: &str) -> String {
    clean_text(s, MAX_TEXT)
}

/// Dane rozszerzone `disco#info` (XEP-0128): pola formularzy wyników jako (pole, pierwsza
/// wartość), bez pustych nazw, najwyżej [`MAX_EXTENDED`].
fn extended_info(q: &Element) -> Vec<(String, String)> {
    q.children()
        .filter(|x| x.is("x", NS_DATA) && x.attr("type") == Some("result"))
        .flat_map(|x| x.children().filter(|f| f.name() == "field"))
        .filter_map(|f| {
            let var = text(f.attr("var")?);
            let value = f
                .children()
                .find(|v| v.name() == "value")
                .map(|v| text(&v.text()))
                .unwrap_or_default();
            (!var.is_empty()).then_some((var, value))
        })
        .take(MAX_EXTENDED)
        .collect()
}

/// Opis błędu IQ dla użytkownika.
pub(crate) fn error_text(e: &StanzaError) -> String {
    let t = e
        .texts
        .values()
        .next()
        .map(|t| clean_text(t, 300))
        .unwrap_or_default();
    let base = match e.defined_condition {
        DefinedCondition::ServiceUnavailable | DefinedCondition::FeatureNotImplemented => {
            "usługa niedostępna"
        }
        DefinedCondition::ItemNotFound | DefinedCondition::RemoteServerNotFound => {
            "nie ma takiego adresu"
        }
        DefinedCondition::NotAuthorized | DefinedCondition::Forbidden => "brak uprawnień",
        DefinedCondition::NotAllowed => "niedozwolone",
        DefinedCondition::NotAcceptable | DefinedCondition::BadRequest => {
            "serwer nie przyjął danych"
        }
        DefinedCondition::Conflict => "konflikt (nazwa zajęta)",
        DefinedCondition::RemoteServerTimeout => "serwer nie odpowiada",
        _ => "błąd serwera",
    };
    if t.is_empty() {
        base.to_owned()
    } else {
        format!("{base}: {t}")
    }
}

/// Formularz rejestracji albo wyszukiwania z `<query>`: `jabber:x:data` albo starsze pola.
/// Zwraca formularz i `true`, gdy starszy.
/// Formularz z odpowiedzi: pola, `true` – starsze pola bez `jabber:x:data`, typ formularza
/// (`FORM_TYPE`, odsyłany przy CAPTCHA).
pub(crate) fn query_form(query: &Element) -> (Form, bool, Option<String>) {
    let instructions = query
        .get_child("instructions", query.ns().as_str())
        .map(|i| i.text())
        .unwrap_or_default();
    if let Some(x) = query.get_child("x", NS_DATA)
        && let Ok(df) = DataForm::try_from(x.clone())
    {
        // Instrukcja bywa tylko poza formularzem (XEP-0077 §8).
        let mut form = form_of(df);
        if form.instructions.is_empty() {
            form.instructions = clean_text(&instructions, hejka_core::room::MAX_FIELD_TEXT);
        }
        captcha::attach_media(x, &[query], &mut form);
        return (form, false, captcha::form_type(x));
    }
    let mut fields = Vec::new();
    for (var, label) in LEGACY_FIELDS {
        if let Some(el) = query.children().find(|c| c.name() == *var) {
            fields.push(FormField {
                var: (*var).to_owned(),
                label: (*label).to_owned(),
                kind: if *var == "password" {
                    FieldKind::TextPrivate
                } else {
                    FieldKind::TextSingle
                },
                desc: String::new(),
                required: false,
                values: vec![el.text()],
                options: Vec::new(),
                media: None,
            });
        }
    }
    (
        Form {
            title: String::new(),
            instructions,
            fields,
        }
        .clean(),
        true,
        None,
    )
}

/// Odpowiedź starszym formularzem: pola znane ze specyfikacji, pierwsza wartość.
pub(crate) fn legacy_query(ns: &str, answer: &[(String, Vec<String>)]) -> Element {
    let mut q = Element::builder("query", ns).build();
    for (var, values) in answer {
        if LEGACY_FIELDS.iter().any(|(v, _)| v == var) {
            q.append_child(
                Element::builder(var.as_str(), ns)
                    .append(values.first().cloned().unwrap_or_default())
                    .build(),
            );
        }
    }
    q
}

fn query(ns: &str) -> Element {
    Element::builder("query", ns).build()
}

/// Nazwa systemu dla odpowiedzi o wersję.
fn os_name() -> &'static str {
    match std::env::consts::OS {
        "linux" => "Linux",
        "windows" => "Windows",
        "android" => "Android",
        "macos" => "macOS",
        other => other,
    }
}

/// Rodzaj klienta w tożsamości disco (`phone` na Androidzie).
pub(crate) fn client_type() -> &'static str {
    if os_name() == "Android" {
        "phone"
    } else {
        "pc"
    }
}

/// Możliwości programu (odpowiedź disco#info i skrót XEP-0115).
pub(crate) const FEATURES: &[&str] = &[
    NS_DISCO_INFO,
    NS_VERSION,
    NS_LAST,
    NS_TIME,
    "urn:xmpp:ping",
    "http://jabber.org/protocol/chatstates",
    "urn:xmpp:attention:0",
    "urn:xmpp:sid:0",
    "urn:xmpp:receipts",
    "http://jabber.org/protocol/muc",
    "jabber:x:conference",
    "vcard-temp",
    "http://jabber.org/protocol/caps",
    "urn:xmpp:avatar:metadata+notify",
    "urn:xmpp:bookmarks:1+notify",
    "http://jabber.org/protocol/nick",
    "http://jabber.org/protocol/nick+notify",
    "http://jabber.org/protocol/tune+notify",
    "jabber:x:oob",
    // Bezpośrednie przesyłanie plików (etap 6).
    "urn:xmpp:jingle:1",
    "urn:xmpp:jingle:apps:file-transfer:5",
    "urn:xmpp:jingle:transports:ibb:1",
    "urn:xmpp:jingle:transports:s5b:1",
    "http://jabber.org/protocol/ibb",
    "http://jabber.org/protocol/si",
    "http://jabber.org/protocol/si/profile/file-transfer",
    // Rozmowy głosowe i wideo (etap 10).
    "urn:xmpp:jingle:apps:rtp:1",
    "urn:xmpp:jingle:apps:rtp:audio",
    "urn:xmpp:jingle:apps:rtp:video",
    "urn:xmpp:jingle:transports:ice-udp:1",
    "urn:xmpp:jingle:apps:dtls:0",
    "urn:xmpp:jingle:apps:grouping:0",
    "urn:xmpp:jingle-message:0",
];

impl Session {
    fn target(&self, jid: &str) -> Option<Jid> {
        match jid.trim().parse::<Jid>() {
            Ok(j) => Some(j),
            Err(_) => {
                self.emit(Event::Error("Nieprawidłowy adres".into()));
                None
            }
        }
    }

    pub(super) async fn iq_to(
        &mut self,
        set: bool,
        to: Option<Jid>,
        kind: Pending,
        payload: Element,
    ) {
        let id = self.track(kind, to.clone());
        let iq = if set {
            Iq::Set {
                from: None,
                to,
                id,
                payload,
            }
        } else {
            Iq::Get {
                from: None,
                to,
                id,
                payload,
            }
        };
        self.send(iq).await;
    }

    /// Zmiana hasła konta na serwerze (XEP-0077 §3.3).
    pub(super) async fn change_password(&mut self, password: Secret) {
        if password.is_empty() {
            return self.emit(Event::Error("Hasło nie może być puste".into()));
        }
        let node = self
            .me
            .node()
            .map(|n| n.as_str().to_owned())
            .unwrap_or_default();
        let q = Element::builder("query", NS_REGISTER)
            .append(Element::builder("username", NS_REGISTER).append(node))
            .append(Element::builder("password", NS_REGISTER).append(password.expose()))
            .build();
        let to = Some(Jid::from(BareJid::from_parts(None, self.me.domain())));
        self.iq_to(true, to, Pending::PasswordChange, q).await;
    }

    pub(super) async fn query(&mut self, kind: Query, jid: &str, node: Option<String>) {
        let Some(to) = self.target(jid) else { return };
        let node = node.map(|n| clean_text(&n, 1024)).filter(|n| !n.is_empty());
        let (set, payload) = match kind {
            Query::Version => (false, query(NS_VERSION)),
            Query::LastActivity => (false, query(NS_LAST)),
            Query::Time => (false, Element::builder("time", NS_TIME).build()),
            Query::DiscoInfo | Query::DiscoItems => {
                let ns = if kind == Query::DiscoInfo {
                    NS_DISCO_INFO
                } else {
                    NS_DISCO_ITEMS
                };
                let mut q = query(ns);
                if let Some(n) = &node {
                    q.set_attr(Namespace::NONE, xml_ncname!("node").into(), n.clone());
                }
                (false, q)
            }
            Query::Search | Query::Register => (
                false,
                query(if kind == Query::Search {
                    NS_SEARCH
                } else {
                    NS_REGISTER
                }),
            ),
            Query::Unregister => (
                true,
                Element::builder("query", NS_REGISTER)
                    .append(Element::builder("remove", NS_REGISTER))
                    .build(),
            ),
        };
        let pending = Pending::Service(kind, to.clone(), node);
        self.iq_to(set, Some(to), pending, payload).await;
    }

    /// Wysłanie formularza wyszukiwania albo rejestracji.
    pub(super) async fn submit(
        &mut self,
        kind: Query,
        jid: &str,
        answer: Vec<(String, Vec<String>)>,
        legacy: bool,
    ) {
        let Some(to) = self.target(jid) else { return };
        if answer.len() > hejka_core::room::MAX_FIELDS {
            return self.emit(Event::Error("Za dużo pól formularza".into()));
        }
        let ns = match kind {
            Query::Search => NS_SEARCH,
            Query::Register => NS_REGISTER,
            _ => return,
        };
        let answer: Vec<(String, Vec<String>)> = answer
            .into_iter()
            .map(|(var, values)| {
                (
                    text(&var),
                    values
                        .iter()
                        .take(hejka_core::room::MAX_VALUES)
                        .map(|v| text(v))
                        .collect(),
                )
            })
            .filter(|(var, _)| !var.is_empty())
            .collect();
        let payload = if legacy {
            legacy_query(ns, &answer)
        } else {
            // Formularz CAPTCHA odsyłamy z jego typem (XEP-0158 §5), inne – z przestrzenią zapytania.
            let form_type = match kind {
                Query::Register => self
                    .register_forms
                    .get(&to.to_string())
                    .and_then(|(t, _)| t.clone()),
                _ => None,
            };
            let mut q = query(ns);
            q.append_child(submit_typed(form_type.as_deref().unwrap_or(ns), None, &answer).into());
            q
        };
        let pending = Pending::Submit(kind, to.clone());
        self.iq_to(true, Some(to), pending, payload).await;
    }

    /// Wynik zapytania usługi.
    pub(super) fn service_result(&mut self, pending: Pending, payload: Option<Element>) {
        match pending {
            Pending::PasswordChange => self.emit(Event::PasswordChanged),
            Pending::Service(kind, jid, node) => {
                let jid_s = jid.to_string();
                let q = payload.unwrap_or_else(|| query(""));
                let ev = match kind {
                    Query::Version => {
                        let get = |n: &str| {
                            q.children()
                                .find(|c| c.name() == n)
                                .map(|c| text(&c.text()))
                        };
                        Event::SoftwareVersion {
                            jid: jid_s,
                            name: get("name").unwrap_or_default(),
                            version: get("version").unwrap_or_default(),
                            os: get("os").unwrap_or_default(),
                        }
                    }
                    Query::Time => match TimeResult::try_from(q.clone()) {
                        Ok(t) => Event::EntityTime {
                            jid: jid_s,
                            utc: t.utc.timestamp(),
                            // Strefy na Ziemi mieszczą się w ±14 h; inne – jako UTC.
                            offset: Some(t.tz_offset.local_minus_utc())
                                .filter(|o| o.abs() <= 14 * 3600)
                                .unwrap_or(0),
                        },
                        Err(_) => {
                            Event::Error(format!("{jid_s}: nieprawidłowa odpowiedź z czasem"))
                        }
                    },
                    Query::LastActivity => Event::LastActivity {
                        jid: jid_s,
                        seconds: q.attr("seconds").and_then(|s| s.parse::<u64>().ok()),
                        status: text(&q.text()),
                    },
                    Query::DiscoInfo => Event::DiscoInfo {
                        jid: jid_s,
                        node,
                        identities: q
                            .children()
                            .filter(|c| c.name() == "identity")
                            .take(MAX_ITEMS)
                            .map(|c| Identity {
                                category: text(c.attr("category").unwrap_or("")),
                                kind: text(c.attr("type").unwrap_or("")),
                                name: text(c.attr("name").unwrap_or("")),
                            })
                            .collect(),
                        features: q
                            .children()
                            .filter(|c| c.name() == "feature")
                            .filter_map(|c| c.attr("var").map(text))
                            .filter(|f| !f.is_empty())
                            .take(MAX_FEATURES)
                            .collect(),
                        extended: extended_info(&q),
                    },
                    Query::DiscoItems => Event::DiscoItems {
                        jid: jid_s,
                        node,
                        items: q
                            .children()
                            .filter(|c| c.name() == "item")
                            .filter_map(|c| {
                                let jid = c.attr("jid")?.parse::<Jid>().ok()?;
                                Some(DiscoItem {
                                    jid: jid.to_string(),
                                    node: c.attr("node").map(text).filter(|n| !n.is_empty()),
                                    name: text(c.attr("name").unwrap_or("")),
                                })
                            })
                            .take(MAX_ITEMS)
                            .collect(),
                    },
                    Query::Search | Query::Register => {
                        let (form, legacy, form_type) = query_form(&q);
                        if kind == Query::Register {
                            if self.register_forms.len() >= 32 {
                                self.register_forms.clear();
                            }
                            self.register_forms
                                .insert(jid_s.clone(), (form_type, captcha::has_captcha(&form)));
                        }
                        if kind == Query::Search {
                            Event::SearchForm {
                                service: jid_s,
                                form: Box::new(form),
                                legacy,
                            }
                        } else {
                            Event::RegistrationForm {
                                service: jid_s,
                                registered: q.get_child("registered", NS_REGISTER).is_some(),
                                form: Box::new(form),
                                legacy,
                            }
                        }
                    }
                    Query::Unregister => Event::Unregistered { service: jid_s },
                };
                self.emit(ev);
            }
            Pending::Submit(Query::Search, jid) => {
                let results = payload.as_ref().map(search_results).unwrap_or_default();
                self.emit(Event::SearchResults {
                    service: jid.to_string(),
                    results: Box::new(results),
                });
            }
            Pending::Submit(_, jid) => self.emit(Event::Registered {
                service: jid.to_string(),
            }),
            _ => {}
        }
    }

    pub(super) fn service_error(&mut self, pending: Pending, error: &StanzaError) {
        match pending {
            Pending::PasswordChange => self.emit(Event::Error(format!(
                "Serwer nie zmienił hasła – {}",
                error_text(error)
            ))),
            Pending::Submit(Query::Register, jid) => {
                let captcha = self
                    .register_forms
                    .get(&jid.to_string())
                    .is_some_and(|(_, c)| *c);
                self.emit(Event::QueryFailed {
                    jid: jid.to_string(),
                    query: Query::Register,
                    reason: captcha::register_error(error, captcha),
                })
            }
            Pending::Service(query, jid, _) | Pending::Submit(query, jid) => {
                self.emit(Event::QueryFailed {
                    jid: jid.to_string(),
                    query,
                    reason: error_text(error),
                })
            }
            _ => {}
        }
    }

    /// Odpowiedź na pytanie innego klienta; `true`, gdy obsłużone.
    pub(super) async fn answer_query(
        &self,
        from: Option<Jid>,
        id: &str,
        payload: &Element,
    ) -> bool {
        let reply = if payload.is("query", NS_VERSION) {
            Element::builder("query", NS_VERSION)
                .append(Element::builder("name", NS_VERSION).append("Hejka IM"))
                .append(Element::builder("version", NS_VERSION).append(env!("CARGO_PKG_VERSION")))
                .append(Element::builder("os", NS_VERSION).append(os_name()))
                .build()
        } else if payload.is("time", NS_TIME) {
            let now = chrono::Local::now();
            Element::from(TimeResult {
                tz_offset: *now.offset(),
                utc: now.with_timezone(&chrono::Utc),
            })
        } else if payload.is("query", NS_LAST) {
            // Program jest połączony – „aktywny teraz” (bezczynność zna tylko aplikacja).
            Element::builder("query", NS_LAST)
                .attr(xml_ncname!("seconds").into(), "0")
                .build()
        } else if payload.is("query", NS_DISCO_INFO)
            && payload
                .attr("node")
                .is_none_or(|n| n == format!("{}#{}", super::files::CAPS_NODE, self.caps_ver))
        {
            let mut q = Element::builder("query", NS_DISCO_INFO)
                .append(
                    Element::builder("identity", NS_DISCO_INFO)
                        .attr(xml_ncname!("category").into(), "client")
                        .attr(xml_ncname!("type").into(), client_type())
                        .attr(xml_ncname!("name").into(), "Hejka IM"),
                )
                .build();
            if let Some(n) = payload.attr("node") {
                q.set_attr(Namespace::NONE, xml_ncname!("node").into(), n.to_owned());
            }
            for f in self.features() {
                q.append_child(
                    Element::builder("feature", NS_DISCO_INFO)
                        .attr(xml_ncname!("var").into(), f)
                        .build(),
                );
            }
            q
        } else {
            return false;
        };
        self.send(Iq::Result {
            from: None,
            to: from,
            id: id.to_owned(),
            payload: Some(reply),
        })
        .await;
        true
    }
}

/// Wyniki wyszukiwania: `jabber:x:data` (kolumny z `<reported>`) albo starsze `<item>`.
fn search_results(q: &Element) -> SearchResults {
    if let Some(x) = q.get_child("x", NS_DATA) {
        let mut columns: Vec<(String, String)> = x
            .get_child("reported", NS_DATA)
            .map(|r| {
                r.children()
                    .filter(|f| f.name() == "field")
                    .filter_map(|f| {
                        let var = text(f.attr("var")?);
                        (var != "FORM_TYPE" && !var.is_empty()).then(|| {
                            let label = text(f.attr("label").unwrap_or(&var));
                            (var, label)
                        })
                    })
                    .take(MAX_COLUMNS)
                    .collect()
            })
            .unwrap_or_default();
        let items: Vec<&Element> = x
            .children()
            .filter(|c| c.name() == "item")
            .take(MAX_ROWS)
            .collect();
        if columns.is_empty() {
            // Bez <reported> – kolumny z pierwszego wyniku.
            if let Some(first) = items.first() {
                columns = first
                    .children()
                    .filter_map(|f| f.attr("var").map(text))
                    .filter(|v| v != "FORM_TYPE" && !v.is_empty())
                    .take(MAX_COLUMNS)
                    .map(|v| (v.clone(), v))
                    .collect();
            }
        }
        let rows = items
            .iter()
            .map(|item| {
                columns
                    .iter()
                    .map(|(var, _)| {
                        item.children()
                            .find(|f| f.name() == "field" && f.attr("var") == Some(var.as_str()))
                            .and_then(|f| f.children().find(|v| v.name() == "value"))
                            .map(|v| text(&v.text()))
                            .unwrap_or_default()
                    })
                    .collect()
            })
            .collect();
        return SearchResults { columns, rows };
    }
    let mut columns = vec![("jid".to_owned(), "Identyfikator".to_owned())];
    for (var, label) in LEGACY_FIELDS {
        if q.children()
            .filter(|i| i.name() == "item")
            .any(|i| i.children().any(|c| c.name() == *var))
        {
            columns.push(((*var).to_owned(), (*label).to_owned()));
        }
    }
    let rows = q
        .children()
        .filter(|i| i.name() == "item")
        .take(MAX_ROWS)
        .map(|i| {
            columns
                .iter()
                .map(|(var, _)| {
                    if var == "jid" {
                        text(i.attr("jid").unwrap_or(""))
                    } else {
                        i.children()
                            .find(|c| c.name() == var)
                            .map(|c| text(&c.text()))
                            .unwrap_or_default()
                    }
                })
                .collect()
        })
        .collect();
    SearchResults { columns, rows }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(xml: &str) -> Element {
        xml.parse().unwrap()
    }

    #[test]
    fn legacy_form_and_results() {
        let q = parse(
            "<query xmlns='jabber:iq:search'><instructions>Podaj dane</instructions>\
             <first/><nick>x</nick><cos/></query>",
        );
        let (form, legacy, _) = query_form(&q);
        assert!(legacy);
        assert_eq!(form.instructions, "Podaj dane");
        let vars: Vec<&str> = form.fields.iter().map(|f| f.var.as_str()).collect();
        assert_eq!(vars, ["nick", "first"]);
        let r = parse(
            "<query xmlns='jabber:iq:search'><item jid='ola@x'><nick>Ola</nick></item>\
             <item jid='jan@x'><first>Jan</first></item></query>",
        );
        let res = search_results(&r);
        assert_eq!(res.columns.len(), 3);
        assert_eq!(res.rows[0], ["ola@x", "Ola", ""]);
        assert_eq!(res.rows[1], ["jan@x", "", "Jan"]);
    }

    #[test]
    fn data_form_results() {
        let r = parse(
            "<query xmlns='jabber:iq:search'><x xmlns='jabber:x:data' type='result'>\
             <reported><field var='jid' label='JID'/><field var='nick'/></reported>\
             <item><field var='jid'><value>ola@x</value></field><field var='nick'><value> Ola </value></field></item>\
             </x></query>",
        );
        let res = search_results(&r);
        assert_eq!(
            res.columns,
            [("jid".into(), "JID".into()), ("nick".into(), "nick".into())]
        );
        assert_eq!(res.rows, [vec!["ola@x".to_owned(), "Ola".to_owned()]]);
    }

    #[test]
    fn legacy_answer_skips_unknown_fields() {
        let q = legacy_query(
            NS_REGISTER,
            &[
                ("username".into(), vec!["jan".into()]),
                ("<zle>".into(), vec!["x".into()]),
            ],
        );
        assert_eq!(q.children().count(), 1);
        assert!(q.get_child("username", NS_REGISTER).is_some());
    }
}
