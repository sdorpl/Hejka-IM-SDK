//! Konferencje (pokoje) sieci wtyczki – API 3, funkcja `rooms` w `protocol.features`.
//!
//! Pokój wtyczki to dla programu zwykły pokój pod adresem `<pokój>@rooms.<domena>`: sesja
//! tłumaczy akcje wtyczki (`room-joined`, `room-participant`, `room-message`, `room-left`,
//! `room-invitation`) na zdarzenia pokojów połączenia XMPP, a polecenia okien pokoju (wiadomość,
//! zaproszenie, wyjście) – na zdarzenia wtyczki. Uczestnik to login w sieci (pseudonim
//! w pokoju), własny – login konta. Sieci zwykle nie odsyłają własnej wiadomości do pokoju,
//! więc wysłaną wiadomość sesja od razu pokazuje jako własną.
//!
//! Pseudonim uczestnika (API 3, od 0.9.2): `nick` w `room-joined` (własny), `room-participant`
//! i `room-message` – nazwa wyświetlana zamiast loginu (np. nazwa na serwerze Discorda); powtórzony
//! u innej osoby – z loginem w nawiasie. Bez `nick` – login.
//!
//! Granica danych: identyfikatory pokojów i uczestników jak loginy ([`valid_id`]), do
//! [`MAX_ROOMS`] pokojów i [`MAX_INVITES`] zaproszeń naraz, do [`MAX_PARTICIPANTS`] osób w akcji;
//! zdarzenia z pokojów, w których sesja nie jest – odrzucane.

use hejka_core::contact::{self, Availability, clean_message};
use hejka_core::room::{Affiliation, Occupant, Role};
use hejka_xmpp::{Command, Event};
use serde_json::{Value, json};

use super::{Session, reason, sent_time, str_id, valid_id};

/// Najwięcej pokojów sesji naraz.
pub const MAX_ROOMS: usize = 32;
/// Najwięcej zaproszeń czekających na odpowiedź.
pub const MAX_INVITES: usize = 32;
/// Najwięcej uczestników w `room-joined` i w `room-create`.
pub const MAX_PARTICIPANTS: usize = 100;
/// Najdłuższy tytuł pokoju (znaki).
const MAX_TITLE: usize = 200;
/// Najdłuższy temat konferencji (`room-subject`, od 0.9.6) – jak temat pokoju w oknie.
pub const MAX_SUBJECT: usize = 1024;
/// Najdłuższy pseudonim uczestnika (znaki).
const MAX_NICK: usize = 64;

/// Pseudonim z akcji (`nick`, przycięty); brak albo pusty – `None`.
pub(super) fn nick_arg(args: &Value) -> Option<String> {
    let n = contact::clean_text(args.get("nick")?.as_str()?, MAX_NICK);
    let n = n.trim();
    (!n.is_empty()).then(|| n.to_owned())
}

impl Session {
    pub(super) fn rooms_on(&self) -> bool {
        self.v3() && self.cfg.features.iter().any(|f| f == "rooms")
    }

    pub(super) fn room_jid(&self, id: &str) -> String {
        format!("{id}@rooms.{}", self.cfg.domain)
    }

    /// Identyfikator pokoju z adresu `<pokój>@rooms.<domena>`.
    pub(super) fn room_local<'a>(&self, jid: &'a str) -> Option<&'a str> {
        let bare = jid.split('/').next().unwrap_or(jid);
        let (local, domain) = bare.split_once('@')?;
        let rest = domain.strip_prefix("rooms.")?;
        (rest.eq_ignore_ascii_case(&self.cfg.domain) && valid_id(local)).then_some(local)
    }

    /// Odbiorca pliku albo obrazka z okna rozmowy: `("to", login)` kontaktu sieci albo – od 0.9.4 –
    /// `("room", pokój)` konferencji, w której sesja jest (funkcja `rooms`).
    pub(super) fn send_target(&self, jid: &str) -> Option<(&'static str, String)> {
        if let Some(room) = self.room_local(jid) {
            return (self.rooms_on() && self.rooms.contains(room))
                .then(|| ("room", room.to_owned()));
        }
        self.local(jid).map(|id| ("to", id.to_owned()))
    }

    /// Pseudonim uczestnika `id` w pokoju `room` (własny – klucz pusty).
    pub(super) fn nick_of(&self, room: &str, id: &str) -> String {
        let key = if id == self.cfg.login { "" } else { id };
        self.room_nicks
            .get(room)
            .and_then(|m| m.get(key))
            .cloned()
            .unwrap_or_else(|| id.to_owned())
    }

    /// Zapamiętuje pseudonim; zwraca poprzedni, gdy się zmienił. Powtórzony u innej osoby –
    /// z loginem w nawiasie.
    fn set_nick(&mut self, room: &str, id: &str, nick: String) -> Option<String> {
        let own = id == self.cfg.login;
        let old = self.nick_of(room, id);
        let map = self.room_nicks.entry(room.to_owned()).or_default();
        let key = if own { String::new() } else { id.to_owned() };
        let taken = map.iter().any(|(k, v)| *k != key && *v == nick);
        let nick = if taken {
            format!("{nick} ({id})")
        } else {
            nick
        };
        if map.len() >= 5000 && !map.contains_key(&key) {
            return None;
        }
        map.insert(key, nick.clone());
        (old != nick).then_some(old)
    }

    fn occupant(&self, room: &str, id: &str) -> Occupant {
        Occupant {
            nick: self.nick_of(room, id),
            jid: Some(self.jid(id)),
            affiliation: Affiliation::None,
            role: Role::Participant,
            availability: Availability::Available,
            status: String::new(),
        }
    }

    /// Nowy pseudonim uczestnika: stary wpis znika z listy, nowy się pojawia.
    /// Zwraca, czy wpis się zmienił (nowy już wysłany).
    fn rename(&mut self, id: &str, room: &str, who: &str, nick: Option<String>) -> bool {
        let Some(nick) = nick else { return false };
        if who == self.cfg.login {
            return false;
        }
        if let Some(old) = self.set_nick(id, who, nick) {
            // Poprzedni wpis (pod loginem albo starym pseudonimem) – usunięcie nieznanego nic nie robi.
            let mut gone = self.occupant(id, who);
            gone.nick = old;
            self.emit(Event::Occupant {
                room: room.to_owned(),
                occupant: gone,
                removed: true,
                new_nick: None,
            });
            self.emit(Event::Occupant {
                room: room.to_owned(),
                occupant: self.occupant(id, who),
                removed: false,
                new_nick: None,
            });
            return true;
        }
        false
    }

    fn room_error(&self, room: &str, text: &str) {
        self.emit(Event::RoomError {
            room: room.to_owned(),
            text: text.to_owned(),
        });
    }

    /// Polecenia okien pokoju dla pokoju sieci wtyczki; `None` – polecenie nie dotyczy pokoju
    /// wtyczki (obsługuje je reszta sesji), `Some(None)` – obsłużone bez zdarzenia dla wtyczki.
    pub(super) fn room_command(&mut self, cmd: &Command) -> Option<Option<Value>> {
        let room = match cmd {
            Command::JoinRoom { room, .. }
            | Command::LeaveRoom { room }
            | Command::SendRoomMessage { room, .. }
            | Command::SetRoomSubject { room, .. }
            | Command::RequestRoomConfig { room }
            | Command::SubmitRoomConfig { room, .. }
            | Command::RequestAffiliations { room }
            | Command::SetAffiliation { room, .. }
            | Command::DestroyRoom { room, .. }
            | Command::InviteToRoom { room, .. } => room.clone(),
            _ => return None,
        };
        let id = self.room_local(&room)?.to_owned();
        if !self.rooms_on() {
            self.room_error(&room, &format!("Sieć {} nie ma konferencji", self.cfg.name));
            return Some(None);
        }
        let joined = self.rooms.contains(&id);
        Some(match cmd {
            Command::JoinRoom { .. } if joined => None,
            // Do konferencji sieci wtyczki wchodzi się z zaproszenia albo tworząc nową.
            Command::JoinRoom { .. } if self.invites.remove(&id) => {
                Some(self.event("room-invite-reply", json!({ "room": id, "accept": true })))
            }
            // Pokój z listy w widoku „Czaty” (API 3 `room-list`, od 0.9.3).
            Command::JoinRoom { .. } if self.room_list_on() => {
                Some(self.event("room-join", json!({ "room": id })))
            }
            Command::JoinRoom { .. } => {
                self.room_error(&room, "Do tej konferencji można wrócić tylko z zaproszenia");
                None
            }
            _ if !joined => {
                self.room_error(&room, "Nie jesteś w tej konferencji");
                None
            }
            Command::LeaveRoom { .. } => {
                self.rooms.remove(&id);
                self.emit(Event::RoomLeft {
                    room: room.clone(),
                    reason: String::new(),
                });
                Some(self.event("room-leave", json!({ "room": id })))
            }
            Command::SendRoomMessage { body, .. } => {
                // Identyfikator własnej wiadomości (API 3): wtyczka wiąże go z numerem z sieci,
                // a poprawki, wycofania i reakcje z okna pokoju go podają.
                let mid = super::changes::new_message_id();
                self.emit(Event::RoomMessage {
                    room: room.clone(),
                    nick: self.nick_of(&id, &self.cfg.login),
                    body: body.clone(),
                    time: None,
                    truncated: false,
                    ids: hejka_xmpp::MessageIds {
                        sid: mid.clone(),
                        mid: mid.clone(),
                    },
                });
                Some(self.event("room-send", json!({ "room": id, "body": body, "id": mid })))
            }
            // Temat z okna pokoju (od 0.9.6) – sieć z funkcją `subject`; zmianę potwierdza
            // akcja `room-subject` sieci.
            Command::SetRoomSubject { subject, .. } if self.has("subject") => Some(self.event(
                "room-subject",
                json!({ "room": id, "subject": contact::clean_text(subject, MAX_SUBJECT) }),
            )),
            Command::InviteToRoom { jid, .. } => {
                let Some(who) = self.target(jid) else {
                    return Some(None);
                };
                Some(self.event("room-invite", json!({ "room": id, "id": who })))
            }
            _ => {
                self.room_error(
                    &room,
                    &format!("W konferencjach sieci {} tej funkcji nie ma", self.cfg.name),
                );
                None
            }
        })
    }

    /// `room-create` z okna programu: `participants` – adresy kontaktów tej sieci.
    pub(super) fn room_create(&self, data: &Value) -> Result<Value, String> {
        if !self.rooms_on() {
            return Err(format!("Sieć {} nie ma konferencji", self.cfg.name));
        }
        let list = data
            .get("participants")
            .and_then(Value::as_array)
            .ok_or("brak „participants”")?;
        if list.is_empty() || list.len() > MAX_PARTICIPANTS {
            return Err(format!("od 1 do {MAX_PARTICIPANTS} uczestników"));
        }
        let mut ids: Vec<&str> = Vec::new();
        for p in list {
            let id = p
                .as_str()
                .and_then(|j| self.local(j))
                .ok_or("uczestnik spoza sieci konta")?;
            if id != self.cfg.login && !ids.contains(&id) {
                ids.push(id);
            }
        }
        if ids.is_empty() {
            return Err("brak uczestników".into());
        }
        Ok(self.event("room-create", json!({ "participants": ids })))
    }

    /// Odmowa zaproszenia z okna programu (zgoda idzie jak wejście do pokoju – `JoinRoom`).
    pub(super) fn room_decline(&mut self, data: &Value) -> Option<Value> {
        let room = data.get("room").and_then(Value::as_str)?;
        let id = self.room_local(room)?.to_owned();
        self.invites
            .remove(&id)
            .then(|| self.event("room-invite-reply", json!({ "room": id, "accept": false })))
    }

    /// Akcje konferencji (API 3).
    pub(super) fn room_action(&mut self, name: &str, args: &Value) -> Result<(), String> {
        if !self.rooms_on() {
            return Err("sieć bez funkcji „rooms” w protocol.features".into());
        }
        let id = str_id(args, "room")?.to_owned();
        let room = self.room_jid(&id);
        match name {
            "room-joined" => {
                let fresh = !self.rooms.contains(&id);
                if fresh && self.rooms.len() >= MAX_ROOMS {
                    return Err(format!("najwięcej {MAX_ROOMS} konferencji naraz"));
                }
                let participants = match args.get("participants") {
                    None | Some(Value::Null) => Vec::new(),
                    Some(Value::Array(a)) if a.len() <= MAX_PARTICIPANTS => a.clone(),
                    Some(_) => {
                        return Err(format!(
                            "„participants”: lista do {MAX_PARTICIPANTS} loginów"
                        ));
                    }
                };
                self.invites.remove(&id);
                self.rooms.insert(id.clone());
                if fresh {
                    if let Some(n) = nick_arg(args) {
                        let login = self.cfg.login.clone();
                        self.set_nick(&id, &login, n);
                    }
                    self.emit(Event::RoomJoined {
                        room: room.clone(),
                        nick: self.nick_of(&id, &self.cfg.login),
                        created: false,
                    });
                    self.emit(Event::Occupant {
                        room: room.clone(),
                        occupant: self.occupant(&id, &self.cfg.login),
                        removed: false,
                        new_nick: None,
                    });
                }
                for p in participants.iter().filter_map(Value::as_str) {
                    if valid_id(p) && p != self.cfg.login {
                        self.emit(Event::Occupant {
                            room: room.clone(),
                            occupant: self.occupant(&id, p),
                            removed: false,
                            new_nick: None,
                        });
                    }
                }
                let title = args
                    .get("title")
                    .and_then(Value::as_str)
                    .map(|t| contact::clean_text(t, MAX_TITLE))
                    .unwrap_or_default();
                if !title.is_empty() {
                    self.emit(Event::RoomSubject {
                        room,
                        nick: String::new(),
                        subject: title,
                    });
                }
            }
            _ if !self.rooms.contains(&id) && name != "room-invitation" => {
                return Err(format!("sesja nie jest w konferencji „{id}”"));
            }
            "room-participant" => {
                let who = str_id(args, "id")?;
                if who == self.cfg.login {
                    return Ok(());
                }
                let present = args
                    .get("present")
                    .and_then(Value::as_bool)
                    .ok_or("brak „present”")?;
                let who = who.to_owned();
                if present && self.rename(&id, &room, &who, nick_arg(args)) {
                    return Ok(());
                }
                self.emit(Event::Occupant {
                    room,
                    occupant: self.occupant(&id, &who),
                    removed: !present,
                    new_nick: None,
                });
            }
            "room-message" => {
                let body = args
                    .get("body")
                    .and_then(Value::as_str)
                    .ok_or("brak „body”")?;
                let (body, truncated) = clean_message(body);
                let body = self.with_images(args, &body)?;
                if body.trim().is_empty() {
                    return Ok(());
                }
                let ids = self.message_ids(args)?;
                // `sent: true` – własna wiadomość wysłana z innego programu na tym koncie.
                let nick = if args.get("sent").and_then(Value::as_bool) == Some(true) {
                    self.nick_of(&id, &self.cfg.login)
                } else {
                    let from = str_id(args, "from")?.to_owned();
                    self.rename(&id, &room, &from, nick_arg(args));
                    self.nick_of(&id, &from)
                };
                self.emit(Event::RoomMessage {
                    room,
                    nick,
                    body,
                    time: sent_time(args)?,
                    truncated,
                    ids,
                });
            }
            // Temat konferencji z sieci (od 0.9.6): `subject` (pusty – bez tematu), `from` – kto
            // zmienił (bez – sama sieć).
            "room-subject" => {
                let subject = args
                    .get("subject")
                    .and_then(Value::as_str)
                    .ok_or("brak „subject”")?;
                let nick = match args.get("from") {
                    None | Some(Value::Null) => String::new(),
                    Some(_) => self.nick_of(&id, str_id(args, "from")?),
                };
                self.emit(Event::RoomSubject {
                    room,
                    nick,
                    subject: contact::clean_text(subject, MAX_SUBJECT),
                });
            }
            "room-left" => {
                self.rooms.remove(&id);
                self.room_nicks.remove(&id);
                self.emit(Event::RoomLeft {
                    room,
                    reason: reason(args, "reason"),
                });
            }
            "room-invitation" => {
                let from = str_id(args, "from")?;
                if self.rooms.contains(&id) {
                    return Ok(());
                }
                if !self.invites.contains(&id) && self.invites.len() >= MAX_INVITES {
                    return Err(format!("najwięcej {MAX_INVITES} zaproszeń naraz"));
                }
                self.invites.insert(id);
                self.emit(Event::RoomInvitation {
                    room,
                    from: self.jid(from),
                    reason: reason(args, "text"),
                    password: None,
                });
            }
            other => return Err(format!("nieznana akcja „{other}”")),
        }
        Ok(())
    }
}
