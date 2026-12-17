//! Usługa pokoi rozmów serwera testowego (`muc.<domena>`, XEP-0045 w zakresie potrzebnym
//! klientowi): wejście (z hasłem, zakazem, zajętym pseudonimem), nowy pokój zablokowany do
//! konfiguracji, wyjście, zmiana pseudonimu, wiadomości z historią, temat, wiadomości prywatne,
//! zaproszenia, formularz konfiguracji, przynależności i zniszczenie pokoju; odkrywanie usługi
//! i pokoi (XEP-0030, dane pokoju XEP-0128: stały, z hasłem, liczba osób).

use std::collections::{BTreeMap, HashMap, VecDeque};

use tokio_xmpp::jid::{BareJid, FullJid, Jid};
use tokio_xmpp::minidom::Element;
use tokio_xmpp::minidom::rxml::{self, xml_ncname};
use tokio_xmpp::parsers::data_forms::{DataForm, DataFormType, Field, FieldType};
use tokio_xmpp::parsers::iq::Iq;
use tokio_xmpp::parsers::message::{Lang, Message, MessageType};
use tokio_xmpp::parsers::muc::Muc;
use tokio_xmpp::parsers::ns;
use tokio_xmpp::parsers::presence::{Presence, Type as PresenceType};
use tokio_xmpp::parsers::stanza_error::{DefinedCondition, ErrorType, StanzaError};

use super::Shared;

const NS_USER: &str = "http://jabber.org/protocol/muc#user";
const NS_OWNER: &str = "http://jabber.org/protocol/muc#owner";
const NS_ADMIN: &str = "http://jabber.org/protocol/muc#admin";
const NS_DISCO_INFO: &str = "http://jabber.org/protocol/disco#info";
const NS_DISCO_ITEMS: &str = "http://jabber.org/protocol/disco#items";
const HISTORY: usize = 50;

struct Occupant {
    jid: FullJid,
    role: &'static str,
}

#[derive(Default)]
pub(super) struct Room {
    /// Pokój czeka na konfigurację właściciela (nikt inny nie wejdzie).
    locked: bool,
    /// Pokój stały (z `add_room`); utworzony przez klienta – tymczasowy.
    persistent: bool,
    subject: String,
    subject_by: String,
    password: Option<String>,
    name: String,
    occupants: BTreeMap<String, Occupant>,
    /// Przynależności według adresu bez zasobu.
    affiliations: HashMap<BareJid, &'static str>,
    history: VecDeque<(String, String, u64)>,
}

impl Room {
    pub(super) fn occupants(&self) -> usize {
        self.occupants.len()
    }

    fn affiliation(&self, jid: &BareJid) -> &'static str {
        self.affiliations.get(jid).copied().unwrap_or("none")
    }

    fn nick_of(&self, jid: &FullJid) -> Option<String> {
        self.occupants
            .iter()
            .find(|(_, o)| o.jid == *jid)
            .map(|(n, _)| n.clone())
    }
}

/// Pokój po cichu zapomina uczestników konta `local` (jak po restarcie usługi pokojów).
pub(super) fn forget_occupants(st: &mut Shared, node: &str, local: &str) -> usize {
    let Ok(room) = format!("{node}@muc.{}", st.domain).parse::<BareJid>() else {
        return 0;
    };
    let Some(r) = st.rooms.get_mut(&room) else {
        return 0;
    };
    let before = r.occupants.len();
    r.occupants
        .retain(|_, o| o.jid.node().is_none_or(|l| l.as_str() != local));
    before - r.occupants.len()
}

/// Stały pokój bez właściciela (do testów i pokazu), np. „ogolny”.
pub(super) fn add_room(st: &mut Shared, node: &str, name: &str) {
    let Ok(jid) = format!("{node}@muc.{}", st.domain).parse::<BareJid>() else {
        return;
    };
    st.rooms.insert(
        jid,
        Room {
            name: name.to_owned(),
            persistent: true,
            ..Default::default()
        },
    );
}

pub(super) fn is_service(st: &Shared, to: &Jid) -> bool {
    to.domain().as_str() == format!("muc.{}", st.domain)
}

fn send(st: &Shared, to: &FullJid, el: Element) {
    if let Some(s) = st.sessions.get(to) {
        let _ = s.tx.send(el);
    }
}

fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Znacznik czasu XEP-0082 (UTC) z sekund od 1970.
fn stamp(secs: u64) -> String {
    let days = (secs / 86_400) as i64;
    let rem = secs % 86_400;
    // Algorytm „civil from days” (H. Hinnant).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z",
        rem / 3600,
        rem / 60 % 60,
        rem % 60
    )
}

fn user_x(affiliation: &str, role: &str, jid: Option<&FullJid>, codes: &[u16]) -> Element {
    let mut item = Element::builder("item", NS_USER)
        .attr(xml_ncname!("affiliation").into(), affiliation)
        .attr(xml_ncname!("role").into(), role);
    if let Some(j) = jid {
        item = item.attr(xml_ncname!("jid").into(), j.to_string());
    }
    let mut x = Element::builder("x", NS_USER).append(item.build()).build();
    for c in codes {
        x.append_child(
            Element::builder("status", NS_USER)
                .attr(xml_ncname!("code").into(), c.to_string())
                .build(),
        );
    }
    x
}

fn presence_error(to: &FullJid, from: Jid, condition: DefinedCondition) -> Element {
    let mut p = Presence::new(PresenceType::Error);
    p.to = Some(Jid::from(to.clone()));
    p.from = Some(from);
    p.payloads
        .push(StanzaError::new(ErrorType::Cancel, condition, "pl", "").into());
    p.into()
}

fn occupant_jid(room: &BareJid, nick: &str) -> Option<FullJid> {
    format!("{room}/{nick}").parse().ok()
}

/// Obecność uczestnika `nick` do wszystkich (sobie – z kodem 110 i `extra_self`).
fn broadcast_occupant(
    st: &Shared,
    room_jid: &BareJid,
    nick: &str,
    available: Option<&Presence>,
    codes: &[u16],
    extra_self: &[u16],
) {
    let Some(room) = st.rooms.get(room_jid) else {
        return;
    };
    let Some(o) = room.occupants.get(nick) else {
        return;
    };
    let Some(from) = occupant_jid(room_jid, nick) else {
        return;
    };
    let aff = room.affiliation(&o.jid.to_bare());
    for other in room.occupants.values() {
        let mut p = available
            .cloned()
            .unwrap_or_else(|| Presence::new(PresenceType::Unavailable));
        p.payloads.retain(|e| !e.has_ns(ns::MUC));
        p.from = Some(Jid::from(from.clone()));
        p.to = Some(Jid::from(other.jid.clone()));
        let mut all = codes.to_vec();
        if other.jid == o.jid {
            all.push(110);
            all.extend_from_slice(extra_self);
        }
        let role = if available.is_some() { o.role } else { "none" };
        p.payloads.push(user_x(aff, role, Some(&o.jid), &all));
        send(st, &other.jid, p.into());
    }
}

pub(super) fn presence(st: &mut Shared, me: &FullJid, p: Presence) {
    let Some(to) = p.to.clone() else { return };
    let room_jid = to.to_bare();
    let Some(nick) = to.resource().map(|r| r.as_str().to_owned()) else {
        return;
    };
    if p.type_ == PresenceType::Unavailable {
        leave(st, me, &room_jid, None);
        return;
    }
    if p.type_ != PresenceType::None {
        return;
    }
    let me_bare = me.to_bare();
    let created = !st.rooms.contains_key(&room_jid);
    if created {
        let mut room = Room {
            locked: true,
            name: room_jid.node().map(|n| n.to_string()).unwrap_or_default(),
            ..Default::default()
        };
        room.affiliations.insert(me_bare.clone(), "owner");
        st.rooms.insert(room_jid.clone(), room);
    }
    let Some(room) = st.rooms.get_mut(&room_jid) else {
        return;
    };
    // Już w pokoju: zmiana stanu albo pseudonimu.
    if let Some(old) = room.nick_of(me) {
        if old == nick {
            broadcast_occupant(st, &room_jid, &nick, Some(&p), &[], &[]);
            return;
        }
        if room.occupants.contains_key(&nick) {
            let err = presence_error(me, to, DefinedCondition::Conflict);
            return send(st, me, err);
        }
        // Najpierw „niedostępny” starego pseudonimu z kodem 303 i nowym pseudonimem.
        let aff = room.affiliation(&me_bare);
        let o = room.occupants.remove(&old);
        let role = o.as_ref().map_or("participant", |o| o.role);
        let Some(old_jid) = occupant_jid(&room_jid, &old) else {
            return;
        };
        let others: Vec<FullJid> = room
            .occupants
            .values()
            .map(|o| o.jid.clone())
            .chain([me.clone()])
            .collect();
        let mut out = Vec::new();
        for other in others {
            let mut up = Presence::new(PresenceType::Unavailable);
            up.from = Some(Jid::from(old_jid.clone()));
            up.to = Some(Jid::from(other.clone()));
            let mut codes = vec![303];
            if other == *me {
                codes.push(110);
            }
            let mut x = user_x(aff, role, Some(me), &codes);
            if let Some(item) = x.get_child_mut("item", NS_USER) {
                item.set_attr(
                    tokio_xmpp::minidom::rxml::Namespace::NONE,
                    xml_ncname!("nick").into(),
                    nick.clone(),
                );
            }
            up.payloads.push(x);
            out.push((other, Element::from(up)));
        }
        for (to, el) in out {
            send(st, &to, el);
        }
        if let Some(room) = st.rooms.get_mut(&room_jid) {
            room.occupants.insert(
                nick.clone(),
                Occupant {
                    jid: me.clone(),
                    role,
                },
            );
        }
        broadcast_occupant(st, &room_jid, &nick, Some(&p), &[], &[]);
        return;
    }
    let aff = room.affiliation(&me_bare);
    let condition = if aff == "outcast" {
        Some(DefinedCondition::Forbidden)
    } else if room.locked && aff != "owner" {
        Some(DefinedCondition::ItemNotFound)
    } else if room.occupants.contains_key(&nick) {
        Some(DefinedCondition::Conflict)
    } else if room.password.as_ref().is_some_and(|pw| {
        p.payloads
            .iter()
            .find_map(|e| Muc::try_from(e.clone()).ok())
            .and_then(|m| m.password)
            .as_ref()
            != Some(pw)
    }) {
        Some(DefinedCondition::NotAuthorized)
    } else {
        None
    };
    if let Some(c) = condition {
        let err = presence_error(me, to, c);
        return send(st, me, err);
    }
    let max = p
        .payloads
        .iter()
        .find_map(|e| Muc::try_from(e.clone()).ok())
        .and_then(|m| m.history)
        .and_then(|h| h.maxstanzas)
        .map_or(HISTORY, |m| m as usize);
    let role = if matches!(aff, "owner" | "admin") {
        "moderator"
    } else {
        "participant"
    };
    // Obecni uczestnicy do nowego.
    let present: Vec<String> = room.occupants.keys().cloned().collect();
    room.occupants.insert(
        nick.clone(),
        Occupant {
            jid: me.clone(),
            role,
        },
    );
    let mut out = Vec::new();
    for other in present {
        let Some(o) = room.occupants.get(&other) else {
            continue;
        };
        let Some(from) = occupant_jid(&room_jid, &other) else {
            continue;
        };
        let mut op = Presence::available();
        op.from = Some(Jid::from(from));
        op.to = Some(Jid::from(me.clone()));
        op.payloads.push(user_x(
            room.affiliation(&o.jid.to_bare()),
            o.role,
            Some(&o.jid),
            &[],
        ));
        out.push(Element::from(op));
    }
    for el in out {
        send(st, me, el);
    }
    let extra: &[u16] = if created { &[201] } else { &[] };
    broadcast_occupant(st, &room_jid, &nick, Some(&p), &[], extra);
    let Some(room) = st.rooms.get(&room_jid) else {
        return;
    };
    let skip = room.history.len().saturating_sub(max);
    for (who, body, time) in room.history.iter().skip(skip) {
        let Some(from) = occupant_jid(&room_jid, who) else {
            continue;
        };
        let mut m = Message::new_with_type(MessageType::Groupchat, Some(Jid::from(me.clone())));
        m.from = Some(Jid::from(from));
        m.bodies.insert(Lang(String::new()), body.clone());
        m.payloads.push(
            Element::builder("delay", ns::DELAY)
                .attr(xml_ncname!("stamp").into(), stamp(*time))
                .build(),
        );
        send(st, me, m.into());
    }
    let mut m = Message::new_with_type(MessageType::Groupchat, Some(Jid::from(me.clone())));
    m.from = Some(match occupant_jid(&room_jid, &room.subject_by) {
        Some(j) => Jid::from(j),
        None => Jid::from(room_jid.clone()),
    });
    m.subjects.insert(Lang(String::new()), room.subject.clone());
    send(st, me, m.into());
}

/// Wyjście z pokoju (także po rozłączeniu sesji); `codes` – dla wyrzuconego.
fn leave(st: &mut Shared, me: &FullJid, room_jid: &BareJid, codes: Option<&[u16]>) {
    let Some(nick) = st.rooms.get(room_jid).and_then(|r| r.nick_of(me)) else {
        return;
    };
    broadcast_occupant(st, room_jid, &nick, None, codes.unwrap_or(&[]), &[]);
    if let Some(room) = st.rooms.get_mut(room_jid) {
        room.occupants.remove(&nick);
    }
}

/// Sesja się zakończyła – wychodzi ze wszystkich pokoi.
pub(super) fn session_gone(st: &mut Shared, me: &FullJid) {
    let rooms: Vec<BareJid> = st.rooms.keys().cloned().collect();
    for r in rooms {
        leave(st, me, &r, None);
    }
}

pub(super) fn message(st: &mut Shared, me: &FullJid, mut m: Message) {
    let Some(to) = m.to.clone() else { return };
    let room_jid = to.to_bare();
    let Some(room) = st.rooms.get_mut(&room_jid) else {
        return;
    };
    let Some(nick) = room.nick_of(me) else {
        let mut err = Message::new_with_type(MessageType::Error, Some(Jid::from(me.clone())));
        err.from = Some(to);
        err.payloads.push(
            StanzaError::new(ErrorType::Cancel, DefinedCondition::NotAcceptable, "pl", "").into(),
        );
        return send(st, me, err.into());
    };
    // Zaproszenie przez pokój.
    if let Some(x) = m.payloads.iter().find(|e| e.is("x", NS_USER))
        && let Some(inv) = x.get_child("invite", NS_USER)
        && let Some(target) = inv.attr("to").and_then(|j| j.parse::<BareJid>().ok())
    {
        let mut out = Message::new(Some(Jid::from(target.clone())));
        out.from = Some(Jid::from(room_jid.clone()));
        let mut invite = Element::builder("invite", NS_USER)
            .attr(xml_ncname!("from").into(), me.to_bare().to_string())
            .build();
        if let Some(r) = inv.get_child("reason", NS_USER) {
            invite.append_child(r.clone());
        }
        let mut x = Element::builder("x", NS_USER).append(invite).build();
        if let Some(pw) = &room.password {
            x.append_child(
                Element::builder("password", NS_USER)
                    .append(pw.clone())
                    .build(),
            );
        }
        out.payloads.push(x);
        let el: Element = out.into();
        for (jid, s) in &st.sessions {
            if jid.to_bare() == target {
                let _ = s.tx.send(el.clone());
            }
        }
        return;
    }
    match m.type_ {
        MessageType::Groupchat => {
            let Some(from) = occupant_jid(&room_jid, &nick) else {
                return;
            };
            if m.bodies.is_empty() {
                let Some(subject) = m.subjects.values().next().cloned() else {
                    return;
                };
                room.subject = subject;
                room.subject_by = nick.clone();
            } else if let Some(body) = m.bodies.values().next() {
                room.history.push_back((nick.clone(), body.clone(), now()));
                if room.history.len() > HISTORY {
                    room.history.pop_front();
                }
            }
            m.from = Some(Jid::from(from));
            let targets: Vec<FullJid> = room.occupants.values().map(|o| o.jid.clone()).collect();
            for t in targets {
                let mut out = m.clone();
                out.to = Some(Jid::from(t.clone()));
                send(st, &t, out.into());
            }
        }
        _ => {
            // Wiadomość prywatna do uczestnika.
            let Some(target) = to.resource().and_then(|r| room.occupants.get(r.as_str())) else {
                return;
            };
            let target = target.jid.clone();
            m.from = occupant_jid(&room_jid, &nick).map(Jid::from);
            m.to = Some(Jid::from(target.clone()));
            send(st, &target, m.into());
        }
    }
}

fn config_form(room: &Room) -> DataForm {
    let field = |var: &str, kind: FieldType, label: &str, value: String| {
        let mut f = Field::new(var, kind);
        f.label = Some(label.to_owned());
        f.values = vec![value];
        f
    };
    let mut form = DataForm::new(
        DataFormType::Form,
        "http://jabber.org/protocol/muc#roomconfig",
        vec![
            field(
                "muc#roomconfig_roomname",
                FieldType::TextSingle,
                "Nazwa pokoju",
                room.name.clone(),
            ),
            field(
                "muc#roomconfig_persistentroom",
                FieldType::Boolean,
                "Pokój stały",
                if room.persistent { "1" } else { "0" }.into(),
            ),
            field(
                "muc#roomconfig_passwordprotectedroom",
                FieldType::Boolean,
                "Pokój chroniony hasłem",
                if room.password.is_some() { "1" } else { "0" }.into(),
            ),
            field(
                "muc#roomconfig_roomsecret",
                FieldType::TextPrivate,
                "Hasło",
                room.password.clone().unwrap_or_default(),
            ),
        ],
    );
    form.title = Some("Konfiguracja pokoju".into());
    form
}

fn reply(st: &Shared, me: &FullJid, room_jid: &BareJid, id: String, payload: Option<Element>) {
    let iq = Iq::Result {
        from: Some(Jid::from(room_jid.clone())),
        to: Some(Jid::from(me.clone())),
        id,
        payload,
    };
    send(st, me, iq.into());
}

fn refuse(st: &Shared, me: &FullJid, room_jid: &BareJid, id: String, c: DefinedCondition) {
    let iq = Iq::Error {
        from: Some(Jid::from(room_jid.clone())),
        to: Some(Jid::from(me.clone())),
        id,
        error: StanzaError::new(ErrorType::Cancel, c, "pl", ""),
        payload: None,
    };
    send(st, me, iq.into());
}

fn disco_el(name: &str, attrs: &[(&str, &str)]) -> Element {
    let mut e = Element::builder(name, NS_DISCO_INFO).build();
    for (k, v) in attrs {
        if let Ok(k) = rxml::NcName::try_from(*k) {
            e.set_attr(rxml::Namespace::NONE, k, (*v).to_owned());
        }
    }
    e
}

/// Odkrywanie usługi pokoi (`muc.<domena>`: tożsamość, lista otwartych pokoi) i pokoju
/// (nazwa, stały/tymczasowy, hasło, liczba osób); `None` – nie zapytanie disco albo brak pokoju.
fn disco(st: &Shared, jid: &BareJid, payload: &Element) -> Option<Element> {
    let info = payload.is("query", NS_DISCO_INFO);
    if !info && !payload.is("query", NS_DISCO_ITEMS) || payload.attr("node").is_some() {
        return None;
    }
    if jid.node().is_none() {
        if info {
            let q = Element::builder("query", NS_DISCO_INFO)
                .append(disco_el(
                    "identity",
                    &[
                        ("category", "conference"),
                        ("type", "text"),
                        ("name", "Pokoje rozmów"),
                    ],
                ))
                .append(disco_el("feature", &[("var", ns::MUC)]))
                .append(disco_el("feature", &[("var", NS_DISCO_INFO)]))
                .append(disco_el("feature", &[("var", NS_DISCO_ITEMS)]))
                .build();
            return Some(q);
        }
        let mut q = Element::builder("query", NS_DISCO_ITEMS).build();
        for (room_jid, room) in st.rooms.iter().filter(|(_, r)| !r.locked) {
            q.append_child(
                Element::builder("item", NS_DISCO_ITEMS)
                    .attr(xml_ncname!("jid").into(), room_jid.to_string())
                    .attr(xml_ncname!("name").into(), room.name.clone())
                    .build(),
            );
        }
        return Some(q);
    }
    let room = st.rooms.get(jid).filter(|r| !r.locked)?;
    if !info {
        return Some(Element::builder("query", NS_DISCO_ITEMS).build());
    }
    let mut q = Element::builder("query", NS_DISCO_INFO)
        .append(disco_el(
            "identity",
            &[
                ("category", "conference"),
                ("type", "text"),
                ("name", &room.name),
            ],
        ))
        .append(disco_el("feature", &[("var", ns::MUC)]))
        .build();
    for f in [
        if room.persistent {
            "muc_persistent"
        } else {
            "muc_temporary"
        },
        if room.password.is_some() {
            "muc_passwordprotected"
        } else {
            "muc_unsecured"
        },
    ] {
        q.append_child(disco_el("feature", &[("var", f)]));
    }
    let form = DataForm::new(
        DataFormType::Result_,
        "http://jabber.org/protocol/muc#roominfo",
        vec![
            Field::new("muc#roominfo_occupants", FieldType::TextSingle)
                .with_value(&room.occupants.len().to_string()),
        ],
    );
    q.append_child(form.into());
    Some(q)
}

pub(super) fn iq(st: &mut Shared, me: &FullJid, iq: Iq) {
    let (set, to, id, payload) = match iq {
        Iq::Get {
            to: Some(to),
            id,
            payload,
            ..
        } => (false, to, id, payload),
        Iq::Set {
            to: Some(to),
            id,
            payload,
            ..
        } => (true, to, id, payload),
        _ => return,
    };
    let room_jid = to.to_bare();
    // Sprawdzenie obecności (XEP-0410): ping do własnego adresu w pokoju.
    if !set
        && payload.is("ping", ns::PING)
        && let Some(nick) = to.resource()
    {
        let mine = st
            .rooms
            .get(&room_jid)
            .and_then(|r| r.nick_of(me))
            .is_some_and(|n| n == nick.as_str());
        if mine {
            let el = Element::from(Iq::Result {
                from: Some(to.clone()),
                to: Some(me.clone().into()),
                id,
                payload: None,
            });
            return send(st, me, el);
        }
        let error = StanzaError::new(ErrorType::Cancel, DefinedCondition::NotAcceptable, "pl", "");
        let el = Element::from(Iq::Error {
            from: Some(to.clone()),
            to: Some(me.clone().into()),
            id,
            error,
            payload: None,
        });
        return send(st, me, el);
    }
    if !set && let Some(answer) = disco(st, &room_jid, &payload) {
        return reply(st, me, &room_jid, id, Some(answer));
    }
    let Some(room) = st.rooms.get_mut(&room_jid) else {
        return refuse(st, me, &room_jid, id, DefinedCondition::ItemNotFound);
    };
    let aff = room.affiliation(&me.to_bare());
    if !matches!(aff, "owner" | "admin") {
        return refuse(st, me, &room_jid, id, DefinedCondition::Forbidden);
    }
    if payload.is("query", NS_OWNER) && aff == "owner" {
        if !set {
            let x: Element = config_form(room).into();
            let q = Element::builder("query", NS_OWNER).append(x).build();
            return reply(st, me, &room_jid, id, Some(q));
        }
        if payload.get_child("destroy", NS_OWNER).is_some() {
            let reason = payload
                .get_child("destroy", NS_OWNER)
                .and_then(|d| d.get_child("reason", NS_OWNER))
                .map(Element::text)
                .unwrap_or_default();
            let Some(room) = st.rooms.remove(&room_jid) else {
                return;
            };
            for (nick, o) in &room.occupants {
                let Some(from) = occupant_jid(&room_jid, nick) else {
                    continue;
                };
                let mut p = Presence::new(PresenceType::Unavailable);
                p.from = Some(Jid::from(from));
                p.to = Some(Jid::from(o.jid.clone()));
                let mut x = user_x(
                    "none",
                    "none",
                    None,
                    if o.jid == *me { &[110] } else { &[] },
                );
                x.append_child(
                    Element::builder("destroy", NS_USER)
                        .append(
                            Element::builder("reason", NS_USER)
                                .append(reason.clone())
                                .build(),
                        )
                        .build(),
                );
                p.payloads.push(x);
                send(st, &o.jid, p.into());
            }
            return reply(st, me, &room_jid, id, None);
        }
        if let Some(form) = payload
            .get_child("x", ns::DATA_FORMS)
            .and_then(|x| DataForm::try_from(x.clone()).ok())
        {
            for f in form.fields {
                let v = f.values.first().cloned().unwrap_or_default();
                match f.var.as_deref() {
                    Some("muc#roomconfig_roomname") => room.name = v,
                    Some("muc#roomconfig_persistentroom") => {
                        room.persistent = matches!(v.as_str(), "1" | "true")
                    }
                    Some("muc#roomconfig_roomsecret") => {
                        room.password = (!v.is_empty()).then_some(v)
                    }
                    _ => {}
                }
            }
            room.locked = false;
            return reply(st, me, &room_jid, id, None);
        }
        return refuse(st, me, &room_jid, id, DefinedCondition::BadRequest);
    }
    if payload.is("query", NS_ADMIN) {
        let Some(item) = payload.get_child("item", NS_ADMIN) else {
            return refuse(st, me, &room_jid, id, DefinedCondition::BadRequest);
        };
        let wanted = match item.attr("affiliation") {
            Some("owner") => "owner",
            Some("admin") => "admin",
            Some("member") => "member",
            Some("outcast") => "outcast",
            Some("none") => "none",
            _ => return refuse(st, me, &room_jid, id, DefinedCondition::BadRequest),
        };
        if !set {
            let mut q = Element::builder("query", NS_ADMIN).build();
            for (jid, a) in &room.affiliations {
                if *a == wanted {
                    q.append_child(
                        Element::builder("item", NS_ADMIN)
                            .attr(xml_ncname!("affiliation").into(), wanted)
                            .attr(xml_ncname!("jid").into(), jid.to_string())
                            .build(),
                    );
                }
            }
            return reply(st, me, &room_jid, id, Some(q));
        }
        let Some(target) = item.attr("jid").and_then(|j| j.parse::<BareJid>().ok()) else {
            return refuse(st, me, &room_jid, id, DefinedCondition::BadRequest);
        };
        if wanted == "none" {
            room.affiliations.remove(&target);
        } else {
            room.affiliations.insert(target.clone(), wanted);
        }
        let banned: Vec<FullJid> = room
            .occupants
            .values()
            .filter(|o| wanted == "outcast" && o.jid.to_bare() == target)
            .map(|o| o.jid.clone())
            .collect();
        reply(st, me, &room_jid, id, None);
        for j in banned {
            leave(st, &j, &room_jid, Some(&[301]));
        }
        return;
    }
    refuse(st, me, &room_jid, id, DefinedCondition::ServiceUnavailable);
}

#[cfg(test)]
mod tests {
    #[test]
    fn stamp_is_utc_date() {
        assert_eq!(super::stamp(0), "1970-01-01T00:00:00Z");
        assert_eq!(super::stamp(951_782_400 + 3661), "2000-02-29T01:01:01Z");
    }
}
