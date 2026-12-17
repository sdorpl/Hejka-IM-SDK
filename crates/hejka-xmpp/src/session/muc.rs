//! Pokoje rozmów (XEP-0045): wejście, wyjście, wiadomości, temat, uczestnicy, konfiguracja
//! (formularz XEP-0004), przynależności, zniszczenie i zaproszenia. Odczyt `muc#user`
//! i przekład formularzy – na podstawie AQQ-RS (`crates/aqq-xmpp/src/codec.rs`), MIT.
//! Strofy przyjmujemy tylko z pokoi, do których wchodzimy albo weszliśmy.

use hejka_core::account::Secret;
use hejka_core::contact::{self, Availability};
use hejka_core::room::{
    self, Affiliation, FieldKind, FieldOption, Form, FormField, MAX_AFFILIATIONS, MAX_OCCUPANTS,
    MAX_SUBJECT, Occupant, Role,
};
use tokio_xmpp::jid::{BareJid, Jid};
use tokio_xmpp::minidom::Element;
use tokio_xmpp::minidom::rxml::xml_ncname;
use tokio_xmpp::parsers::data_forms::{DataForm, DataFormType, Field, FieldType};
use tokio_xmpp::parsers::delay::Delay;
use tokio_xmpp::parsers::iq::Iq;
use tokio_xmpp::parsers::message::{Lang, Message, MessageType};
use tokio_xmpp::parsers::muc::Muc;
use tokio_xmpp::parsers::muc::muc::History;
use tokio_xmpp::parsers::presence::{Presence, Type as PresenceType};
use tokio_xmpp::parsers::stanza_error::{DefinedCondition, StanzaError};

use super::{Pending, Session, availability_of};
use crate::Event;

pub(crate) const NS_USER: &str = "http://jabber.org/protocol/muc#user";
pub(crate) const NS_OWNER: &str = "http://jabber.org/protocol/muc#owner";
pub(crate) const NS_ADMIN: &str = "http://jabber.org/protocol/muc#admin";
pub(crate) const NS_CONFERENCE: &str = "jabber:x:conference";
const ROOMCONFIG: &str = "http://jabber.org/protocol/muc#roomconfig";

/// Najwięcej pokoi naraz na konto.
pub(crate) const MAX_ROOMS: usize = 100;
/// Ile ostatnich wiadomości prosimy pokój przysłać przy wejściu.
const HISTORY: u32 = 20;

/// Pokój, do którego wchodzimy albo weszliśmy.
pub(super) struct Room {
    nick: String,
    password: Option<Secret>,
    joined: bool,
    /// Ostatnio pobrany formularz konfiguracji – odpowiedź sprawdzamy z nim.
    form: Option<Form>,
    /// Liczba uczestników (limit [`MAX_OCCUPANTS`]).
    occupants: usize,
    /// Uczestnicy zgłoszeni przed naszą obecnością (kod 110): serwer wysyła ich pierwszych
    /// (XEP-0045 §7.2.3), a okno poznaje pokój dopiero z [`Event::RoomJoined`].
    early: Vec<Event>,
    /// Ostatnia strofa od pokoju albo sprawdzenie obecności (XEP-0410).
    last_seen: std::time::Instant,
    /// Wysłano ping do własnego adresu w pokoju, czekamy na odpowiedź.
    pinging: bool,
}

/// Odczytany element `<x xmlns='…muc#user'>`.
struct MucUser {
    nick: Option<String>,
    jid: Option<String>,
    affiliation: Affiliation,
    role: Role,
    codes: Vec<u16>,
    /// Pokój zniszczony – powód.
    destroyed: Option<String>,
}

/// `<x xmlns='…muc#user'>` z tolerancją na brakujące atrybuty.
fn muc_user(el: &Element) -> Option<MucUser> {
    if !el.is("x", NS_USER) {
        return None;
    }
    let item = el.get_child("item", NS_USER);
    let attr = |name: &'static str| item.and_then(|i| i.attr(name));
    Some(MucUser {
        nick: attr("nick").and_then(room::clean_nick),
        jid: attr("jid")
            .and_then(|j| j.parse::<Jid>().ok())
            .map(|j| j.to_bare().to_string()),
        affiliation: attr("affiliation").map_or(Affiliation::None, Affiliation::parse),
        role: attr("role").map_or(Role::None, Role::parse),
        codes: el
            .children()
            .filter(|c| c.is("status", NS_USER))
            .filter_map(|c| c.attr("code")?.parse().ok())
            .take(32)
            .collect(),
        destroyed: el.get_child("destroy", NS_USER).map(|d| {
            d.get_child("reason", NS_USER)
                .map(|r| contact::clean_status(&r.text()))
                .unwrap_or_default()
        }),
    })
}

/// Tekst błędu pokoju dla okna.
fn error_text(e: &StanzaError) -> String {
    let base = match e.defined_condition {
        DefinedCondition::Conflict => "Ten pseudonim jest już zajęty w pokoju",
        DefinedCondition::NotAuthorized => "Pokój wymaga hasła albo hasło jest nieprawidłowe",
        DefinedCondition::Forbidden => "Brak uprawnień (albo zakaz wstępu do pokoju)",
        DefinedCondition::RegistrationRequired => "Pokój jest tylko dla członków",
        DefinedCondition::ServiceUnavailable => "Pokój jest pełny albo niedostępny",
        DefinedCondition::ItemNotFound => "Pokój nie istnieje albo jest zablokowany",
        DefinedCondition::NotAllowed => "Serwer nie pozwala na tę operację",
        DefinedCondition::JidMalformed => "Nieprawidłowy pseudonim",
        DefinedCondition::NotAcceptable => "Pokój nie przyjął pseudonimu",
        _ => "Pokój odmówił",
    };
    match e.texts.values().next() {
        Some(t) if !t.trim().is_empty() => {
            format!("{base}: {}", contact::clean_text(t, 256))
        }
        _ => base.into(),
    }
}

/// Czas wiadomości z `<delay>` (historia pokoju), w sekundach od 1970.
fn delay_time(m: &Message) -> Option<i64> {
    m.payloads
        .iter()
        .find_map(|p| Delay::try_from(p.clone()).ok())
        .map(|d| d.stamp.0.timestamp())
}

fn kind_of(t: &FieldType) -> FieldKind {
    match t {
        FieldType::Boolean => FieldKind::Boolean,
        FieldType::Fixed => FieldKind::Fixed,
        FieldType::Hidden => FieldKind::Hidden,
        FieldType::JidMulti => FieldKind::JidMulti,
        FieldType::JidSingle => FieldKind::JidSingle,
        FieldType::ListMulti => FieldKind::ListMulti,
        FieldType::ListSingle => FieldKind::ListSingle,
        FieldType::TextMulti => FieldKind::TextMulti,
        FieldType::TextPrivate => FieldKind::TextPrivate,
        FieldType::TextSingle => FieldKind::TextSingle,
    }
}

fn type_of(k: FieldKind) -> FieldType {
    match k {
        FieldKind::Boolean => FieldType::Boolean,
        FieldKind::Fixed => FieldType::Fixed,
        FieldKind::Hidden => FieldType::Hidden,
        FieldKind::JidMulti => FieldType::JidMulti,
        FieldKind::JidSingle => FieldType::JidSingle,
        FieldKind::ListMulti => FieldType::ListMulti,
        FieldKind::ListSingle => FieldType::ListSingle,
        FieldKind::TextMulti => FieldType::TextMulti,
        FieldKind::TextPrivate => FieldType::TextPrivate,
        FieldKind::TextSingle => FieldType::TextSingle,
    }
}

/// Formularz z serwera → [`Form`] (bez pola `FORM_TYPE`), oczyszczony.
pub(crate) fn form_of(df: DataForm) -> Form {
    Form {
        title: df.title.unwrap_or_default(),
        instructions: df.instructions.unwrap_or_default(),
        fields: df
            .fields
            .into_iter()
            .filter(|f| f.var.as_deref() != Some("FORM_TYPE"))
            .map(|f| FormField {
                label: f.label.unwrap_or_default(),
                var: f.var.unwrap_or_default(),
                kind: kind_of(&f.type_),
                desc: f.desc.unwrap_or_default(),
                required: f.required,
                values: f.values,
                options: f
                    .options
                    .into_iter()
                    .map(|o| FieldOption {
                        label: o.label.unwrap_or_default(),
                        value: o.value,
                    })
                    .collect(),
                media: None,
            })
            .collect(),
    }
    .clean()
}

/// Odpowiedź `submit` (pola i typy z formularza `form`).
pub(crate) fn submit_of(form: Option<&Form>, answer: &[(String, Vec<String>)]) -> DataForm {
    submit_typed(ROOMCONFIG, form, answer)
}

/// Odpowiedź `submit` z typem formularza `form_type`.
pub(crate) fn submit_typed(
    form_type: &str,
    form: Option<&Form>,
    answer: &[(String, Vec<String>)],
) -> DataForm {
    let fields = answer
        .iter()
        .map(|(var, values)| {
            let kind = form
                .and_then(|f| f.fields.iter().find(|x| x.var == *var))
                .map_or(FieldKind::TextSingle, |x| x.kind);
            let mut f = Field::new(var, type_of(kind));
            f.values = values.clone();
            f
        })
        .collect();
    DataForm::new(DataFormType::Submit, form_type, fields)
}

/// Zapytanie IQ do pokoju (`set` albo `get`).
fn room_iq(set: bool, id: String, payload: Element, room: BareJid) -> Iq {
    let to = Some(Jid::from(room));
    if set {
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
    }
}

impl Session {
    /// Adres pokoju z polecenia; komunikat, gdy nieprawidłowy.
    fn room_jid(&self, room: &str) -> Option<BareJid> {
        match room.trim().parse::<BareJid>() {
            Ok(j) if j.node().is_some() => Some(j),
            _ => {
                self.emit(Event::Error(format!(
                    "Nieprawidłowy adres pokoju: {}",
                    contact::clean_text(room, 128)
                )));
                None
            }
        }
    }

    fn is_room(&self, jid: &BareJid) -> bool {
        self.rooms.contains_key(jid)
    }

    /// Strofa od pokoju – pokój żyje, sprawdzanie obecności może poczekać.
    pub(super) fn room_seen(&mut self, from: &Jid) {
        if let Some(r) = self.rooms.get_mut(&from.to_bare()) {
            r.last_seen = std::time::Instant::now();
        }
    }

    /// Sprawdzanie obecności w pokojach (XEP-0410): po ciszy dłuższej niż `idle` ping do
    /// własnego adresu w pokoju. Serwer pokoju potrafi „zapomnieć” uczestnika (restart, zerwane
    /// połączenie między serwerami) bez słowa – wtedy wiadomości przestają przychodzić.
    pub(super) async fn room_self_ping(&mut self, idle: std::time::Duration) {
        if !self.online {
            return;
        }
        let now = std::time::Instant::now();
        let due: Vec<(BareJid, String)> = self
            .rooms
            .iter_mut()
            .filter(|(_, r)| r.joined && now.duration_since(r.last_seen) >= idle)
            .map(|(room, r)| {
                // Bez odpowiedzi przez kolejny okres – pytamy jeszcze raz.
                r.pinging = true;
                r.last_seen = now;
                (room.clone(), r.nick.clone())
            })
            .collect();
        for (room, nick) in due {
            let Ok(to) = format!("{room}/{nick}").parse::<Jid>() else {
                continue;
            };
            let id = self.track(Pending::SelfPing(room), Some(to.clone()));
            self.send(Iq::from_get(id, tokio_xmpp::parsers::ping::Ping).with_to(to))
                .await;
        }
    }

    /// Odpowiedź na sprawdzenie obecności: `None` – wynik (jesteśmy w pokoju).
    pub(super) async fn self_ping_result(&mut self, room: BareJid, error: Option<&StanzaError>) {
        let Some(r) = self.rooms.get_mut(&room) else {
            return;
        };
        r.pinging = false;
        r.last_seen = std::time::Instant::now();
        let gone = match error.map(|e| &e.defined_condition) {
            // Jesteśmy; serwer pokoju tylko nie obsługuje pingu do uczestników.
            None
            | Some(DefinedCondition::ServiceUnavailable)
            | Some(DefinedCondition::FeatureNotImplemented) => false,
            // Serwer pokoju chwilowo nieosiągalny – spróbujemy później.
            Some(DefinedCondition::RemoteServerNotFound)
            | Some(DefinedCondition::RemoteServerTimeout) => false,
            // `not-acceptable`, `item-not-found` (zmieniony pseudonim) i inne – nie ma nas.
            Some(_) => true,
        };
        if gone {
            r.joined = false;
            r.occupants = 0;
            r.early.clear();
            self.send_join(&room, false).await;
        }
    }

    async fn send_join(&self, room: &BareJid, history: bool) {
        let Some(r) = self.rooms.get(room) else {
            return;
        };
        let Ok(to) = format!("{room}/{}", r.nick).parse::<Jid>() else {
            return;
        };
        let mut muc = Muc::new();
        if let Some(pw) = r.password.as_ref().filter(|p| !p.is_empty()) {
            muc = muc.with_password(pw.expose().to_owned());
        }
        let max = if history { HISTORY } else { 0 };
        muc = muc.with_history(History::new().with_maxstanzas(max));
        let mut p = Presence::available().with_to(to).with_payload(muc);
        p.show = super::show_of(self.own.0);
        if !self.own.1.is_empty() {
            p.statuses.insert(Lang(String::new()), self.own.1.clone());
        }
        self.send(p).await;
    }

    pub(super) async fn join_room(
        &mut self,
        room: &str,
        nick: &str,
        password: Option<Secret>,
        history: bool,
    ) {
        let Some(room) = self.room_jid(room) else {
            return;
        };
        let Some(nick) = room::clean_nick(nick) else {
            return self.emit(Event::Error("Podaj pseudonim".into()));
        };
        if format!("{room}/{nick}").parse::<Jid>().is_err() {
            return self.emit(Event::Error("Nieprawidłowy pseudonim".into()));
        }
        if !self.rooms.contains_key(&room) && self.rooms.len() >= MAX_ROOMS {
            return self.emit(Event::Error("Za dużo otwartych pokoi".into()));
        }
        // Ponowne wejście z innym pseudonimem to zmiana pseudonimu (XEP-0045 §7.6).
        let entry = self.rooms.entry(room.clone()).or_insert(Room {
            nick: nick.clone(),
            password: None,
            joined: false,
            form: None,
            occupants: 0,
            early: Vec::new(),
            last_seen: std::time::Instant::now(),
            pinging: false,
        });
        entry.nick = nick;
        if password.is_some() {
            entry.password = password;
        }
        self.send_join(&room, history).await;
    }

    /// Po ponownym połączeniu: wejście do pokoi, w których byliśmy (bez historii).
    pub(super) async fn rejoin_rooms(&mut self) {
        let rooms: Vec<BareJid> = self.rooms.keys().cloned().collect();
        for room in rooms {
            if let Some(r) = self.rooms.get_mut(&room) {
                r.joined = false;
                r.occupants = 0;
                r.early.clear();
            }
            self.send_join(&room, false).await;
        }
    }

    /// Nowy własny stan do pokoi, w których jesteśmy.
    pub(super) async fn room_presence(&self) {
        for (room, r) in self.rooms.iter().filter(|(_, r)| r.joined) {
            let Ok(to) = format!("{room}/{}", r.nick).parse::<Jid>() else {
                continue;
            };
            let mut p = Presence::available().with_to(to);
            p.show = super::show_of(self.own.0);
            if !self.own.1.is_empty() {
                p.statuses.insert(Lang(String::new()), self.own.1.clone());
            }
            self.send(p).await;
        }
    }

    pub(super) async fn leave_room(&mut self, room: &str) {
        let Some(room) = self.room_jid(room) else {
            return;
        };
        let Some(r) = self.rooms.remove(&room) else {
            return;
        };
        if let Ok(to) = format!("{room}/{}", r.nick).parse::<Jid>() {
            self.send(Presence::new(PresenceType::Unavailable).with_to(to))
                .await;
        }
        self.emit(Event::RoomLeft {
            room: room.to_string(),
            reason: String::new(),
        });
    }

    /// Pokój z polecenia, w którym jesteśmy; komunikat, gdy nie.
    fn joined_room(&self, room: &str) -> Option<BareJid> {
        let room = self.room_jid(room)?;
        if !self.rooms.get(&room).is_some_and(|r| r.joined) {
            self.emit(Event::Error("Nie jesteś w tym pokoju".into()));
            return None;
        }
        Some(room)
    }

    pub(super) async fn send_room_message(&self, room: &str, body: &str) {
        let Some(room) = self.joined_room(room) else {
            return;
        };
        let (body, truncated) = contact::clean_message(body);
        if body.trim().is_empty() {
            return self.emit(Event::Error("Pusta wiadomość".into()));
        }
        if truncated {
            return self.emit(Event::Error("Wiadomość jest za długa".into()));
        }
        let mut m = Message::new_with_type(MessageType::Groupchat, Some(Jid::from(room)));
        m.bodies.insert(Lang(String::new()), body);
        self.send(m).await;
    }

    pub(super) async fn set_room_subject(&self, room: &str, subject: &str) {
        let Some(room) = self.joined_room(room) else {
            return;
        };
        let subject: String = contact::clean_status(subject)
            .chars()
            .take(MAX_SUBJECT)
            .collect();
        let mut m = Message::new_with_type(MessageType::Groupchat, Some(Jid::from(room)));
        m.subjects.insert(Lang(String::new()), subject);
        self.send(m).await;
    }

    pub(super) async fn request_room_config(&mut self, room: &str) {
        let Some(room) = self.joined_room(room) else {
            return;
        };
        let id = self.track(Pending::RoomConfig(room.clone()), Some(room.clone().into()));
        let query = Element::builder("query", NS_OWNER).build();
        self.send(room_iq(false, id, query, room)).await;
    }

    pub(super) async fn submit_room_config(
        &mut self,
        room: &str,
        answer: Vec<(String, Vec<String>)>,
    ) {
        let Some(room) = self.joined_room(room) else {
            return;
        };
        let form = self.rooms.get(&room).and_then(|r| r.form.clone());
        let answer = match &form {
            Some(f) => room::clean_answer(f, answer),
            None => Vec::new(),
        };
        let x: Element = submit_of(form.as_ref(), &answer).into();
        let query = Element::builder("query", NS_OWNER).append(x).build();
        let id = self.track(
            Pending::RoomConfigSet(room.clone()),
            Some(room.clone().into()),
        );
        self.send(room_iq(true, id, query, room)).await;
    }

    pub(super) async fn request_affiliations(&mut self, room: &str) {
        let Some(room) = self.joined_room(room) else {
            return;
        };
        for a in Affiliation::LISTED {
            let item = Element::builder("item", NS_ADMIN)
                .attr(xml_ncname!("affiliation").into(), a.as_str())
                .build();
            let query = Element::builder("query", NS_ADMIN).append(item).build();
            let id = self.track(
                Pending::Affiliations(room.clone(), a),
                Some(room.clone().into()),
            );
            self.send(room_iq(false, id, query, room.clone())).await;
        }
    }

    pub(super) async fn set_affiliation(&mut self, room: &str, jid: &str, a: Affiliation) {
        let Some(room) = self.joined_room(room) else {
            return;
        };
        let Ok(who) = jid.trim().parse::<BareJid>() else {
            return self.emit(Event::Error("Nieprawidłowy identyfikator".into()));
        };
        let item = Element::builder("item", NS_ADMIN)
            .attr(xml_ncname!("affiliation").into(), a.as_str())
            .attr(xml_ncname!("jid").into(), who.to_string())
            .build();
        let query = Element::builder("query", NS_ADMIN).append(item).build();
        let id = self.track(
            Pending::AffiliationSet(room.clone()),
            Some(room.clone().into()),
        );
        self.send(room_iq(true, id, query, room)).await;
    }

    pub(super) async fn destroy_room(&mut self, room: &str, reason: &str) {
        let Some(room) = self.joined_room(room) else {
            return;
        };
        let mut destroy = Element::builder("destroy", NS_OWNER).build();
        let reason = contact::clean_status(reason);
        if !reason.is_empty() {
            destroy.append_child(Element::builder("reason", NS_OWNER).append(reason).build());
        }
        let query = Element::builder("query", NS_OWNER).append(destroy).build();
        let id = self.track(Pending::Destroy(room.clone()), Some(room.clone().into()));
        self.send(room_iq(true, id, query, room)).await;
    }

    pub(super) async fn invite(&self, room: &str, jid: &str, reason: &str) {
        let Some(room) = self.joined_room(room) else {
            return;
        };
        let Ok(who) = jid.trim().parse::<BareJid>() else {
            return self.emit(Event::Error("Nieprawidłowy identyfikator".into()));
        };
        let mut invite = Element::builder("invite", NS_USER)
            .attr(xml_ncname!("to").into(), who.to_string())
            .build();
        let reason = contact::clean_status(reason);
        if !reason.is_empty() {
            invite.append_child(Element::builder("reason", NS_USER).append(reason).build());
        }
        let x = Element::builder("x", NS_USER).append(invite).build();
        let mut m = Message::new(Some(Jid::from(room)));
        m.payloads.push(x);
        self.send(m).await;
    }

    /// Odpowiedź IQ na zapytanie o pokój.
    pub(super) fn room_iq_result(&mut self, kind: Pending, payload: Option<Element>) {
        match kind {
            Pending::RoomConfig(room) => {
                let df = payload
                    .as_ref()
                    .filter(|p| p.is("query", NS_OWNER))
                    .and_then(|q| q.get_child("x", tokio_xmpp::parsers::ns::DATA_FORMS))
                    .and_then(|x| DataForm::try_from(x.clone()).ok());
                let Some(df) = df else {
                    return self.emit(Event::Error(
                        "Pokój przysłał błędny formularz konfiguracji".into(),
                    ));
                };
                let form = form_of(df);
                if let Some(r) = self.rooms.get_mut(&room) {
                    r.form = Some(form.clone());
                }
                self.emit(Event::RoomConfig {
                    room: room.to_string(),
                    form: Box::new(form),
                });
            }
            Pending::RoomConfigSet(room) => self.emit(Event::RoomConfigSaved {
                room: room.to_string(),
            }),
            Pending::Affiliations(room, affiliation) => {
                let mut jids = Vec::new();
                if let Some(q) = payload.as_ref().filter(|p| p.is("query", NS_ADMIN)) {
                    for item in q.children().filter(|c| c.is("item", NS_ADMIN)) {
                        if jids.len() >= MAX_AFFILIATIONS {
                            break;
                        }
                        if let Some(j) = item.attr("jid").and_then(|j| j.parse::<Jid>().ok()) {
                            let j = j.to_bare().to_string();
                            if !jids.contains(&j) {
                                jids.push(j);
                            }
                        }
                    }
                }
                self.emit(Event::RoomAffiliations {
                    room: room.to_string(),
                    affiliation,
                    jids,
                });
            }
            Pending::AffiliationSet(_) => {}
            Pending::Destroy(room) if self.rooms.remove(&room).is_some() => {
                self.emit(Event::RoomLeft {
                    room: room.to_string(),
                    reason: "Pokój został zniszczony".into(),
                });
            }
            _ => {}
        }
    }

    /// Odmowa pokoju na zapytanie IQ.
    pub(super) fn room_iq_error(&self, kind: Pending, error: &StanzaError) {
        let (room, what) = match &kind {
            Pending::RoomConfig(r) => (r, "Nie udało się pobrać konfiguracji pokoju"),
            Pending::RoomConfigSet(r) => (r, "Pokój nie przyjął konfiguracji"),
            // Lista niedostępna dla naszej przynależności – pusta, bez komunikatu.
            Pending::Affiliations(r, a) => {
                return self.emit(Event::RoomAffiliations {
                    room: r.to_string(),
                    affiliation: *a,
                    jids: Vec::new(),
                });
            }
            Pending::AffiliationSet(r) => (r, "Nie udało się zmienić przynależności"),
            Pending::Destroy(r) => (r, "Nie udało się zniszczyć pokoju"),
            _ => return,
        };
        self.emit(Event::RoomError {
            room: room.to_string(),
            text: format!("{what} ({})", error_text(error)),
        });
    }

    /// Obecność z pokoju; `false` – to nie jest pokój (zwykła obecność kontaktu).
    pub(super) fn room_presence_in(&mut self, p: &Presence) -> bool {
        let Some(from) = p.from.as_ref() else {
            return false;
        };
        let room = from.to_bare();
        if !self.is_room(&room) {
            return false;
        }
        let room_s = room.to_string();
        if p.type_ == PresenceType::Error {
            let error = p
                .payloads
                .iter()
                .find_map(|e| StanzaError::try_from(e.clone()).ok());
            let text = error
                .as_ref()
                .map(error_text)
                .unwrap_or_else(|| "Pokój odmówił".into());
            // Odmowa wejścia: zapominamy pokój, w którym jeszcze nas nie było.
            if let Some(r) = self.rooms.get(&room).filter(|r| !r.joined) {
                let nick = r.nick.clone();
                self.rooms.remove(&room);
                // Brak hasła albo złe hasło – okno pyta o nie (osobne zdarzenie, nie tekst błędu).
                if error
                    .as_ref()
                    .is_some_and(|e| e.defined_condition == DefinedCondition::NotAuthorized)
                {
                    self.emit(Event::RoomPasswordRequired {
                        room: room_s,
                        nick,
                        text,
                    });
                    return true;
                }
            }
            self.emit(Event::RoomError { room: room_s, text });
            return true;
        }
        let Some(nick) = from.resource().and_then(|r| room::clean_nick(r.as_str())) else {
            return true; // obecność samego pokoju – pomijamy
        };
        let user = p.payloads.iter().find_map(muc_user);
        let codes = user.as_ref().map(|u| u.codes.clone()).unwrap_or_default();
        let removed = p.type_ == PresenceType::Unavailable;
        let me = codes.contains(&110) || self.rooms.get(&room).is_some_and(|r| r.nick == nick);
        let new_nick = codes
            .contains(&303)
            .then(|| user.as_ref().and_then(|u| u.nick.clone()))
            .flatten();

        if me {
            if removed && new_nick.is_none() {
                self.rooms.remove(&room);
                let reason = if let Some(r) = user.as_ref().and_then(|u| u.destroyed.clone()) {
                    if r.is_empty() {
                        "Pokój został zniszczony".into()
                    } else {
                        format!("Pokój został zniszczony: {r}")
                    }
                } else if codes.contains(&301) {
                    "Masz zakaz wstępu do pokoju".into()
                } else if codes.contains(&307) {
                    "Wyrzucono cię z pokoju".into()
                } else if codes.contains(&321) || codes.contains(&322) {
                    "Pokój jest tylko dla członków".into()
                } else if codes.contains(&332) {
                    "Usługa pokoi została wyłączona".into()
                } else {
                    String::new()
                };
                self.emit(Event::RoomLeft {
                    room: room_s,
                    reason,
                });
                return true;
            }
            if let Some(r) = self.rooms.get_mut(&room) {
                if let Some(n) = &new_nick {
                    r.nick = n.clone();
                }
                if !r.joined && !removed {
                    r.joined = true;
                    let early = std::mem::take(&mut r.early);
                    self.emit(Event::RoomJoined {
                        room: room_s.clone(),
                        nick: nick.clone(),
                        created: codes.contains(&201),
                    });
                    for e in early {
                        self.emit(e);
                    }
                }
            }
        }
        if let Some(r) = self.rooms.get_mut(&room) {
            if removed {
                r.occupants = r.occupants.saturating_sub(1);
            } else if r.occupants >= MAX_OCCUPANTS {
                return true;
            } else {
                r.occupants += 1;
            }
        }
        let status = p
            .statuses
            .values()
            .next()
            .map(|s| contact::clean_status(s))
            .unwrap_or_default();
        let availability = if removed {
            Availability::Unavailable
        } else {
            availability_of(p.show.as_ref())
        };
        let (jid, affiliation, role) = user
            .map(|u| (u.jid, u.affiliation, u.role))
            .unwrap_or_default();
        let event = Event::Occupant {
            room: room_s,
            occupant: Occupant {
                nick: nick.clone(),
                jid,
                affiliation,
                role,
                availability,
                status,
            },
            removed,
            new_nick,
        };
        // Przed wejściem – do bufora (ostatni stan osoby), wyślemy go po `RoomJoined`.
        if let Some(r) = self.rooms.get_mut(&room).filter(|r| !r.joined) {
            r.early.retain(
                |e| !matches!(e, Event::Occupant { occupant, .. } if occupant.nick == nick),
            );
            if !removed {
                r.early.push(event);
            }
            return true;
        }
        self.emit(event);
        true
    }

    /// Wiadomość z pokoju albo zaproszenie; `false` – zwykła wiadomość.
    pub(super) fn room_message_in(&mut self, m: &Message) -> bool {
        let Some(from) = m.from.as_ref() else {
            return false;
        };
        let room = from.to_bare();
        // Zaproszenie przez pokój (XEP-0045) albo bezpośrednie (XEP-0249) – od kogokolwiek.
        if let Some(inv) = invitation(m) {
            self.emit(inv);
            return true;
        }
        if !self
            .rooms
            .get(&room)
            .is_some_and(|r| r.joined || m.type_ == MessageType::Error)
        {
            return false;
        }
        let room_s = room.to_string();
        match m.type_ {
            MessageType::Error => {
                let text = m
                    .payloads
                    .iter()
                    .find_map(|e| StanzaError::try_from(e.clone()).ok())
                    .map(|e| error_text(&e))
                    .unwrap_or_else(|| "Pokój odmówił".into());
                self.emit(Event::RoomError { room: room_s, text });
                true
            }
            MessageType::Groupchat => {
                let nick = from
                    .resource()
                    .map(|r| contact::clean_text(r.as_str(), room::MAX_NICK))
                    .unwrap_or_default();
                if let Some((_, body)) = m.get_best_body(vec!["pl", ""]) {
                    let (body, truncated) = contact::clean_message(body);
                    if !body.trim().is_empty() {
                        self.emit(Event::RoomMessage {
                            room: room_s,
                            nick,
                            body,
                            time: delay_time(m),
                            truncated,
                            ids: crate::MessageIds::default(),
                        });
                    }
                } else if let Some((_, subject)) = m.get_best_subject(vec!["pl", ""]) {
                    let subject = contact::clean_status(subject)
                        .chars()
                        .take(MAX_SUBJECT)
                        .collect();
                    self.emit(Event::RoomSubject {
                        room: room_s,
                        nick,
                        subject,
                    });
                }
                true
            }
            // Wiadomość prywatna od uczestnika – rozmowa z pełnym adresem „pokój/pseudonim”.
            _ => false,
        }
    }
}

/// Zaproszenie z wiadomości.
fn invitation(m: &Message) -> Option<Event> {
    let from = m.from.as_ref()?;
    if let Some(x) = m.payloads.iter().find(|p| p.is("x", NS_USER))
        && let Some(inv) = x.get_child("invite", NS_USER)
    {
        let inviter = inv
            .attr("from")
            .and_then(|j| j.parse::<Jid>().ok())
            .map(|j| j.to_bare().to_string())
            .unwrap_or_default();
        return Some(Event::RoomInvitation {
            room: from.to_bare().to_string(),
            from: inviter,
            reason: inv
                .get_child("reason", NS_USER)
                .map(|r| contact::clean_status(&r.text()))
                .unwrap_or_default(),
            password: x
                .get_child("password", NS_USER)
                .map(|p| contact::clean_text(&p.text(), 256)),
        });
    }
    let x = m.payloads.iter().find(|p| p.is("x", NS_CONFERENCE))?;
    let room = x.attr("jid")?.parse::<BareJid>().ok()?;
    room.node()?;
    Some(Event::RoomInvitation {
        room: room.to_string(),
        from: from.to_bare().to_string(),
        reason: x
            .attr("reason")
            .map(contact::clean_status)
            .unwrap_or_default(),
        password: x.attr("password").map(|p| contact::clean_text(p, 256)),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn muc_user_is_tolerant() {
        let el: Element = "<x xmlns='http://jabber.org/protocol/muc#user'>\
            <item affiliation='owner' role='moderator' jid='ola@x.pl/dom'/>\
            <status code='110'/><status code='201'/><status code='abc'/></x>"
            .parse()
            .unwrap();
        let u = muc_user(&el).unwrap();
        assert_eq!(u.affiliation, Affiliation::Owner);
        assert_eq!(u.role, Role::Moderator);
        assert_eq!(u.jid.as_deref(), Some("ola@x.pl"));
        assert_eq!(u.codes, [110, 201]);
        let el: Element = "<x xmlns='http://jabber.org/protocol/muc#user'/>"
            .parse()
            .unwrap();
        let u = muc_user(&el).unwrap();
        assert_eq!((u.affiliation, u.role), (Affiliation::None, Role::None));
    }

    #[test]
    fn form_round_trip() {
        let x: Element = "<x xmlns='jabber:x:data' type='form'><title>Konfiguracja</title>\
            <field var='FORM_TYPE' type='hidden'><value>http://jabber.org/protocol/muc#roomconfig</value></field>\
            <field var='muc#roomconfig_roomname' type='text-single' label='Nazwa'><value>Ogólny</value></field>\
            <field var='muc#roomconfig_persistentroom' type='boolean' label='Stały'><value>0</value></field>\
            <field var='muc#roomconfig_whois' type='list-single'><option label='Moderatorzy'><value>moderators</value></option>\
            <option><value>anyone</value></option><value>moderators</value></field></x>"
            .parse()
            .unwrap();
        let form = form_of(DataForm::try_from(x).unwrap());
        assert_eq!(form.title, "Konfiguracja");
        assert_eq!(form.fields.len(), 3);
        assert_eq!(form.fields[1].kind, FieldKind::Boolean);
        assert_eq!(form.fields[2].options[1].label, "");
        let answer = room::clean_answer(
            &form,
            vec![
                ("muc#roomconfig_persistentroom".into(), vec!["1".into()]),
                ("obce".into(), vec!["x".into()]),
            ],
        );
        let el: Element = submit_of(Some(&form), &answer).into();
        let back = DataForm::try_from(el).unwrap();
        assert_eq!(back.type_, DataFormType::Submit);
        assert_eq!(back.form_type(), Some(ROOMCONFIG));
        assert_eq!(back.fields.len(), 2);
        assert_eq!(back.fields[1].type_, FieldType::Boolean);
        assert_eq!(back.fields[1].values, ["1"]);
    }

    #[test]
    fn invitations_are_read() {
        let m: Element = "<message xmlns='jabber:client' from='pokoj@muc.x'>\
            <x xmlns='http://jabber.org/protocol/muc#user'><invite from='ola@x/dom'><reason>chodź</reason></invite>\
            <password>tajne</password></x></message>"
            .parse()
            .unwrap();
        let m = Message::try_from(m).unwrap();
        assert_eq!(
            invitation(&m),
            Some(Event::RoomInvitation {
                room: "pokoj@muc.x".into(),
                from: "ola@x".into(),
                reason: "chodź".into(),
                password: Some("tajne".into()),
            })
        );
        let m: Element = "<message xmlns='jabber:client' from='ola@x/dom'>\
            <x xmlns='jabber:x:conference' jid='muc.x'/></message>"
            .parse()
            .unwrap();
        assert_eq!(invitation(&Message::try_from(m).unwrap()), None);
    }
}
