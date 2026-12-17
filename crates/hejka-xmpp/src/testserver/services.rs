//! Usługi serwera testowego: przekazywanie IQ między sesjami (wersja, aktywność, możliwości
//! klientów), przeglądarka usług domeny (XEP-0030), wersja serwera (XEP-0092), zmiana hasła
//! (XEP-0077), ostatnia aktywność użytkowników (XEP-0012), katalog `search.<domena>` (XEP-0055, starszy formularz) i transport
//! `gg.<domena>` (rejestracja formularzem `jabber:x:data`).

use tokio_xmpp::jid::{FullJid, Jid};
use tokio_xmpp::minidom::Element;
use tokio_xmpp::minidom::rxml::xml_ncname;
use tokio_xmpp::parsers::iq::Iq;
use tokio_xmpp::parsers::stanza_error::DefinedCondition;

use tokio_xmpp::parsers::stanza_error::{ErrorType, StanzaError};

use super::Shared;

const NS_INFO: &str = "http://jabber.org/protocol/disco#info";
const NS_ITEMS: &str = "http://jabber.org/protocol/disco#items";
const NS_VERSION: &str = "jabber:iq:version";
const NS_REGISTER: &str = "jabber:iq:register";
const NS_SEARCH: &str = "jabber:iq:search";
const NS_DATA: &str = "jabber:x:data";
const NS_LAST: &str = "jabber:iq:last";
const NS_COMMANDS: &str = "http://jabber.org/protocol/commands";
/// Komenda Ad-Hoc serwera testowego: ustawienie wiadomości dnia (formularz w jednym kroku).
const MOTD_NODE: &str = "motd";

fn el(name: &str, ns: &str, text: &str) -> Element {
    Element::builder(name, ns).append(text.to_owned()).build()
}

pub(super) fn result(id: String, to: &FullJid, from: &str, payload: Option<Element>) -> Element {
    Element::from(Iq::Result {
        from: from.parse::<Jid>().ok(),
        to: Some(to.clone().into()),
        id,
        payload,
    })
}

/// Błąd od adresata `from` (klient przyjmuje odpowiedź tylko od adresata).
pub(super) fn error_from(
    id: String,
    to: &FullJid,
    from: &Jid,
    condition: DefinedCondition,
) -> Element {
    Element::from(Iq::Error {
        from: Some(from.clone()),
        to: Some(to.clone().into()),
        id,
        error: StanzaError::new(ErrorType::Cancel, condition, "pl", ""),
        payload: None,
    })
}

pub(super) fn identity(category: &str, kind: &str, name: &str) -> Element {
    Element::builder("identity", NS_INFO)
        .attr(xml_ncname!("category").into(), category)
        .attr(xml_ncname!("type").into(), kind)
        .attr(xml_ncname!("name").into(), name)
        .build()
}

pub(super) fn feature(var: &str) -> Element {
    Element::builder("feature", NS_INFO)
        .attr(xml_ncname!("var").into(), var)
        .build()
}

fn field(var: &str, kind: &str, label: &str, value: &str) -> Element {
    Element::builder("field", NS_DATA)
        .attr(xml_ncname!("var").into(), var)
        .attr(xml_ncname!("type").into(), kind)
        .attr(xml_ncname!("label").into(), label)
        .append(el("value", NS_DATA, value))
        .build()
}

/// Wartość pola formularza `jabber:x:data` albo starszego pola `<var>`.
fn value(query: &Element, var: &str) -> Option<String> {
    if let Some(x) = query.get_child("x", NS_DATA) {
        return x
            .children()
            .find(|f| f.name() == "field" && f.attr("var") == Some(var))
            .and_then(|f| f.children().find(|v| v.name() == "value"))
            .map(|v| v.text());
    }
    query.children().find(|c| c.name() == var).map(|c| c.text())
}

/// Krok komendy Ad-Hoc „wiadomość dnia”: wykonanie daje formularz, wysłanie – zapis i uwagę,
/// anulowanie – stan `canceled`.
fn command(st: &mut Shared, c: &Element) -> Result<Element, DefinedCondition> {
    if c.attr("node") != Some(MOTD_NODE) {
        return Err(DefinedCondition::ItemNotFound);
    }
    let reply = |status: &str, session: &str| {
        Element::builder("command", NS_COMMANDS)
            .attr(xml_ncname!("node").into(), MOTD_NODE)
            .attr(xml_ncname!("sessionid").into(), session)
            .attr(xml_ncname!("status").into(), status)
    };
    match (c.attr("action").unwrap_or("execute"), c.attr("sessionid")) {
        ("execute", None) => {
            st.next_command += 1;
            let session = format!("s{}", st.next_command);
            let x = Element::builder("x", NS_DATA)
                .attr(xml_ncname!("type").into(), "form")
                .append(el("title", NS_DATA, "Wiadomość dnia"))
                .append(el("instructions", NS_DATA, "Podaj treść wiadomości dnia."))
                .append(field("motd", "text-multi", "Treść", &st.motd))
                .build();
            let actions = Element::builder("actions", NS_COMMANDS)
                .attr(xml_ncname!("execute").into(), "complete")
                .append(Element::builder("complete", NS_COMMANDS).build())
                .build();
            Ok(reply("executing", &session)
                .append(actions)
                .append(x)
                .build())
        }
        ("cancel", Some(session)) => Ok(reply("canceled", session).build()),
        ("complete" | "execute", Some(session)) => {
            let x = c
                .get_child("x", NS_DATA)
                .ok_or(DefinedCondition::BadRequest)?;
            st.motd = value(&Element::builder("q", "").append(x.clone()).build(), "motd")
                .unwrap_or_default();
            let note = Element::builder("note", NS_COMMANDS)
                .attr(xml_ncname!("type").into(), "info")
                .append("Zapisano wiadomość dnia.")
                .build();
            Ok(reply("completed", session).append(note).build())
        }
        _ => Err(DefinedCondition::BadRequest),
    }
}

/// Obsługa IQ przez usługi; `None` – nie dotyczy usług. Odpowiedzi do innych sesji
/// wysyłane od razu, do nadawcy – w wyniku.
pub(super) fn iq(st: &mut Shared, me: &FullJid, iq: &Iq) -> Option<Option<Element>> {
    let (to, id, payload, set) = match iq {
        Iq::Get {
            to: Some(to),
            id,
            payload,
            ..
        } => (to, id.clone(), payload, false),
        Iq::Set {
            to: Some(to),
            id,
            payload,
            ..
        } => (to, id.clone(), payload, true),
        Iq::Result { to: Some(to), .. } | Iq::Error { to: Some(to), .. } => {
            return forward(st, me, to, iq).then_some(None);
        }
        _ => return None,
    };
    // Do innego klienta (pełny adres) – przekazanie z adresem nadawcy.
    if to.resource().is_some() && to.to_bare() != me.to_bare() {
        if forward(st, me, to, iq) {
            return Some(None);
        }
        return Some(Some(error_from(
            id,
            me,
            to,
            DefinedCondition::ServiceUnavailable,
        )));
    }
    let domain = st.domain.clone();
    let target = to.as_str();
    // Ostatnia aktywność użytkownika serwera (XEP-0012 na adres bez zasobu): połączony – 0,
    // niepołączony – godzina (serwer testowy nie zapamiętuje chwili rozłączenia).
    if !set
        && payload.is("query", NS_LAST)
        && to.resource().is_none()
        && to.domain().as_str() == domain
        && let Some(node) = to.node()
        && st.users.contains_key(node.as_str())
    {
        let online = st.sessions.keys().any(|j| j.to_bare() == to.to_bare());
        let q = Element::builder("query", NS_LAST)
            .attr(
                xml_ncname!("seconds").into(),
                if online { "0" } else { "3600" },
            )
            .build();
        return Some(Some(result(id, me, target, Some(q))));
    }
    let user = me.node().map(|n| n.as_str().to_owned()).unwrap_or_default();
    let (search, gg) = (format!("search.{domain}"), format!("gg.{domain}"));
    let reply = |payload: Element| Some(Some(result(id.clone(), me, target, Some(payload))));
    if target == domain {
        if !set && payload.is("query", NS_ITEMS) && payload.attr("node") == Some(NS_COMMANDS) {
            let q = Element::builder("query", NS_ITEMS)
                .attr(xml_ncname!("node").into(), NS_COMMANDS)
                .append(
                    Element::builder("item", NS_ITEMS)
                        .attr(xml_ncname!("jid").into(), domain.clone())
                        .attr(xml_ncname!("node").into(), MOTD_NODE)
                        .attr(xml_ncname!("name").into(), "Wiadomość dnia")
                        .build(),
                )
                .build();
            return reply(q);
        }
        if set && payload.is("command", NS_COMMANDS) {
            return Some(Some(match command(st, payload) {
                Ok(c) => result(id, me, target, Some(c)),
                Err(e) => error_from(id, me, to, e),
            }));
        }
        if !set && payload.is("query", NS_ITEMS) {
            let mut q = Element::builder("query", NS_ITEMS).build();
            for (jid, name) in [
                (format!("muc.{domain}"), "Pokoje rozmów"),
                (search.clone(), "Katalog użytkowników"),
                (gg.clone(), "Transport Gadu-Gadu"),
                (format!("upload.{domain}"), "Wysyłanie plików"),
            ] {
                q.append_child(
                    Element::builder("item", NS_ITEMS)
                        .attr(xml_ncname!("jid").into(), jid)
                        .attr(xml_ncname!("name").into(), name)
                        .build(),
                );
            }
            return reply(q);
        }
        if !set && payload.is("query", NS_INFO) {
            let q = Element::builder("query", NS_INFO)
                .append(identity("server", "im", "Serwer testowy"))
                .append(feature(NS_INFO))
                .append(feature(NS_ITEMS))
                .append(feature(NS_VERSION))
                .append(feature(NS_REGISTER))
                .append(feature(NS_COMMANDS))
                .build();
            return reply(q);
        }
        if !set && payload.is("query", NS_VERSION) {
            let q = Element::builder("query", NS_VERSION)
                .append(el("name", NS_VERSION, "hejka-testserver"))
                .append(el("version", NS_VERSION, "1.0"))
                .build();
            return reply(q);
        }
        if set && payload.is("query", NS_REGISTER) {
            // Usunięcie konta z serwera (XEP-0077 §3.2): konto i jego lista znikają.
            if payload.get_child("remove", NS_REGISTER).is_some() {
                st.users.remove(&user);
                st.rosters.remove(&user);
                return Some(Some(result(id, me, target, None)));
            }
            let password = value(payload, "password").unwrap_or_default();
            if password.is_empty() || value(payload, "username").as_deref() != Some(&user) {
                return Some(Some(error_from(id, me, to, DefinedCondition::BadRequest)));
            }
            st.users.insert(user, password);
            return Some(Some(result(id, me, target, None)));
        }
        return None;
    }
    if target == search {
        if payload.is("query", NS_INFO) {
            let q = Element::builder("query", NS_INFO)
                .append(identity("directory", "user", "Katalog użytkowników"))
                .append(feature(NS_SEARCH))
                .build();
            return reply(q);
        }
        if !set && payload.is("query", NS_SEARCH) {
            let q = Element::builder("query", NS_SEARCH)
                .append(el(
                    "instructions",
                    NS_SEARCH,
                    "Podaj pseudonim albo jego część.",
                ))
                .append(el("nick", NS_SEARCH, ""))
                .append(el("email", NS_SEARCH, ""))
                .build();
            return reply(q);
        }
        if set && payload.is("query", NS_SEARCH) {
            let wanted = value(payload, "nick").unwrap_or_default().to_lowercase();
            let mut names: Vec<&String> = st
                .users
                .keys()
                .filter(|u| !wanted.is_empty() && u.contains(&wanted))
                .collect();
            names.sort();
            let mut q = Element::builder("query", NS_SEARCH).build();
            for n in names {
                q.append_child(
                    Element::builder("item", NS_SEARCH)
                        .attr(xml_ncname!("jid").into(), format!("{n}@{domain}"))
                        .append(el("nick", NS_SEARCH, n))
                        .build(),
                );
            }
            return reply(q);
        }
    }
    if target == gg {
        let registered = st.registrations.get(&user).is_some_and(|r| r.contains(&gg));
        if payload.is("query", NS_INFO) {
            let q = Element::builder("query", NS_INFO)
                .append(identity("gateway", "gadu-gadu", "Transport Gadu-Gadu"))
                .append(feature(NS_REGISTER))
                .build();
            return reply(q);
        }
        if !set && payload.is("query", NS_REGISTER) {
            let mut q =
                super::register::form("Podaj numer i hasło Gadu-Gadu.", "Numer GG", st.captcha);
            if registered {
                q.append_child(Element::builder("registered", NS_REGISTER).build());
            }
            return reply(q);
        }
        if set && payload.is("query", NS_REGISTER) {
            if payload.get_child("remove", NS_REGISTER).is_none()
                && let Err(c) = super::register::check_captcha(payload, st.captcha)
            {
                return Some(Some(error_from(id, me, to, c)));
            }
            let list = st.registrations.entry(user).or_default();
            if payload.get_child("remove", NS_REGISTER).is_some() {
                list.retain(|s| *s != gg);
            } else if value(payload, "username").is_some_and(|u| !u.is_empty()) {
                if !list.contains(&gg) {
                    list.push(gg.clone());
                }
            } else {
                return Some(Some(error_from(
                    id,
                    me,
                    to,
                    DefinedCondition::NotAcceptable,
                )));
            }
            return Some(Some(result(id, me, target, None)));
        }
        return Some(Some(error_from(
            id,
            me,
            to,
            DefinedCondition::ServiceUnavailable,
        )));
    }
    // Nieznana domena (nie usługa serwera) – jak serwer bez połączeń z innymi.
    if to.node().is_none() && target != format!("muc.{domain}") {
        return Some(Some(error_from(
            id,
            me,
            to,
            DefinedCondition::RemoteServerNotFound,
        )));
    }
    None
}

/// Przekazuje IQ do sesji `to` z adresem nadawcy; `false`, gdy nie ma takiej sesji.
fn forward(st: &Shared, me: &FullJid, to: &Jid, iq: &Iq) -> bool {
    let Ok(full) = to.clone().try_into_full() else {
        return false;
    };
    let Some(s) = st.sessions.get(&full) else {
        return false;
    };
    let mut iq = iq.clone();
    let from = Some(Jid::from(me.clone()));
    match &mut iq {
        Iq::Get { from: f, .. }
        | Iq::Set { from: f, .. }
        | Iq::Result { from: f, .. }
        | Iq::Error { from: f, .. } => *f = from,
    }
    let _ = s.tx.send(Element::from(iq));
    true
}
