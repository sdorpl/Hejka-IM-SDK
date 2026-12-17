//! Rozmowy głosowe i wideo (etap 10; wzór: okno „Rozmowa audio/video” `frmVOIP` – media AQQ szły
//! jego własnym połączeniem p2p, niezgodnym z innymi klientami). Hejka: dzwonienie na wszystkie
//! urządzenia rozmówcy (Jingle Message Initiation, XEP-0353), sesja Jingle RTP (XEP-0167) z ICE-UDP
//! (XEP-0176) i DTLS-SRTP (XEP-0320), serwery STUN/TURN z serwera konta (XEP-0215). Media – WebRTC
//! w oknie rozmowy; rdzeń przekłada sygnalizację (SDP ↔ Jingle – [`crate::sdp`]).
//!
//! Serwer konta bez STUN (np. bez XEP-0215): bez niego program zna tylko swoje adresy w sieci
//! lokalnej i rozmowa z kimś za innym routerem się nie zestawia. Wtedy STUN z rekordu DNS
//! `_stun._udp` (RFC 5389 §9) domeny konta, a gdy jej brak – domeny rozmówcy (jego serwer i tak
//! uczestniczy w rozmowie); bez publicznych serwerów firm trzecich.
//!
//! Granice danych: wiadomości dzwonienia tylko od rozmówcy rozmowy (adres bez zasobu, po
//! przyjęciu – pełny), identyfikatory sprawdzone, SDP i kandydaci – przez [`crate::sdp`] (limity,
//! bez znaków sterujących), najwięcej [`MAX_CALLS`] rozmów naraz (obce zaproszenia ponad limit –
//! odrzucone jako „zajęty”).

use std::collections::HashMap;
use std::time::Duration;

use tokio_xmpp::jid::{BareJid, Jid};
use tokio_xmpp::minidom::Element;
use tokio_xmpp::minidom::rxml::xml_ncname;
use tokio_xmpp::parsers::message::{Message, MessageType};
use tokio_xmpp::parsers::stanza_error::StanzaError;

use super::jingle::{ident, jingle_el, random_id, reason_el};
use super::{Pending, Session};
use crate::sdp::{self, NS_ICE, NS_JINGLE, NS_RTP, Role};
use crate::{Event, IceServer};

pub(crate) const NS_JMI: &str = "urn:xmpp:jingle-message:0";
pub(crate) const NS_EXTDISCO: &str = "urn:xmpp:extdisco:2";
const NS_HINTS: &str = "urn:xmpp:hints";
/// Najwięcej rozmów naraz na koncie.
pub const MAX_CALLS: usize = 4;
/// Najwięcej serwerów STUN/TURN przekazanych do okna.
const MAX_SERVERS: usize = 8;
/// Najwięcej serwerów STUN z jednego rekordu DNS.
const MAX_DNS_SERVERS: usize = 2;
/// Najdłuższy odczyt rekordu DNS serwera STUN.
const DNS_TIMEOUT: Duration = Duration::from_secs(4);

/// Nazwa albo adres serwera STUN/TURN: bez znaków, które dałyby się dopisać do adresu URL.
fn valid_host(h: &str) -> bool {
    !h.is_empty()
        && h.len() <= 255
        && h.chars()
            .all(|ch| ch.is_ascii_alphanumeric() || ".-:[]".contains(ch))
}

/// Serwery STUN z rekordu DNS `_stun._udp.<domena>` (RFC 5389 §9), wg priorytetu. Pusto, gdy
/// rekordu nie ma, odczyt trwa za długo albo konfiguracja DNS systemu jest nieznana (Android przed
/// ustaleniem – [`crate::dns`]).
async fn stun_from_dns(domain: &str) -> Vec<IceServer> {
    use hickory_resolver::TokioResolver;
    use hickory_resolver::proto::rr::RData;
    if crate::dns::mode() != crate::dns::Mode::System || !valid_host(domain) {
        return Vec::new();
    }
    let Ok(resolver) = TokioResolver::builder_tokio().and_then(|b| b.build()) else {
        return Vec::new();
    };
    let name = format!("_stun._udp.{}.", domain.trim_end_matches('.'));
    let Ok(Ok(lookup)) = tokio::time::timeout(DNS_TIMEOUT, resolver.srv_lookup(name)).await else {
        return Vec::new();
    };
    let records = lookup.answers().iter().filter_map(|r| match &r.data {
        RData::SRV(srv) => Some((srv.priority, srv.target.to_ascii(), srv.port)),
        _ => None,
    });
    stun_servers(records)
}

/// Rekordy SRV (priorytet, nazwa, port) → serwery STUN: poprawne nazwy, port niezerowy, wg
/// priorytetu, bez powtórzeń, najwyżej [`MAX_DNS_SERVERS`].
fn stun_servers(records: impl Iterator<Item = (u16, String, u16)>) -> Vec<IceServer> {
    let mut records: Vec<(u16, String, u16)> = records
        .take(32)
        .map(|(prio, host, port)| (prio, host.trim_end_matches('.').to_owned(), port))
        .filter(|(_, host, port)| *port != 0 && valid_host(host))
        .collect();
    records.sort();
    records.dedup_by(|a, b| a.1 == b.1 && a.2 == b.2);
    records
        .into_iter()
        .take(MAX_DNS_SERVERS)
        .map(|(_, host, port)| IceServer {
            kind: "stun".into(),
            host,
            port: Some(port),
            transport: Some("udp".into()),
            username: None,
            password: None,
        })
        .collect()
}

/// Lista serwerów ma STUN albo TURN (inaczej rozmowa przez dwa routery się nie zestawi).
fn has_stun(servers: &[IceServer]) -> bool {
    servers
        .iter()
        .any(|s| matches!(s.kind.as_str(), "stun" | "turn" | "turns"))
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Stage {
    /// Wychodząca: zaproszenie wysłane, czekamy na odbiór. Przychodząca: dzwoni.
    Ringing,
    /// Wychodząca: rozmówca odebrał, czekamy na ofertę z okna. Przychodząca: odebrana, czekamy na
    /// `session-initiate`.
    Proceeded,
    /// Sesja Jingle trwa.
    Session,
}

struct Call {
    sid: String,
    bare: BareJid,
    /// Pełny adres urządzenia rozmówcy (po odebraniu albo z `session-initiate`).
    peer: Option<Jid>,
    incoming: bool,
    /// Rozmowa zaczęła się od zaproszenia XEP-0353 (inaczej – od samego `session-initiate`).
    jmi: bool,
    stage: Stage,
    /// Oferta rozmówcy czekająca na odebranie (sesja bez zaproszenia XEP-0353).
    offer: Option<String>,
    /// Własne `ufrag`/`pwd` każdej treści (do `transport-info` z kandydatami).
    ice: HashMap<String, (String, String)>,
}

/// Rozmowy konta.
pub(crate) struct Calls {
    map: HashMap<u32, Call>,
    next: u32,
}

impl Calls {
    pub fn new() -> Self {
        Self {
            map: HashMap::new(),
            next: 0,
        }
    }

    fn new_number(&mut self) -> u32 {
        self.next = (self.next % 0x7fff_fff0) + 1;
        self.next
    }

    fn by_sid(&self, sid: &str) -> Option<u32> {
        self.map.iter().find(|(_, c)| c.sid == sid).map(|(k, _)| *k)
    }
}

/// Element zaproszenia XEP-0353 z danym identyfikatorem.
fn jmi(name: &str, id: &str) -> tokio_xmpp::minidom::ElementBuilder {
    Element::builder(name, NS_JMI).attr(xml_ncname!("id").into(), id)
}

impl Session {
    fn call_end(&mut self, call: u32, reason: &str) {
        if self.calls.map.remove(&call).is_some() {
            self.emit(Event::CallEnded {
                call,
                reason: reason.to_owned(),
            });
        }
    }

    /// Koniec połączenia z serwerem – wszystkie rozmowy się kończą.
    pub(super) fn calls_fail_all(&mut self, reason: &str) {
        let all: Vec<u32> = self.calls.map.keys().copied().collect();
        for c in all {
            self.call_end(c, reason);
        }
    }

    async fn jmi_send(&mut self, to: Jid, payload: Element) {
        let mut m = Message::new(Some(to));
        m.type_ = MessageType::Chat;
        m.id = Some(tokio_xmpp::parsers::message::Id(self.new_id()));
        m.payloads.push(payload);
        m.payloads.push(Element::builder("store", NS_HINTS).build());
        self.send(m).await;
    }

    // ------------------------------------------------------------ polecenia z aplikacji

    /// Zaproszenie do rozmowy (XEP-0353): do wszystkich urządzeń rozmówcy.
    pub(super) async fn call_start(&mut self, call: u32, to: &str, video: bool) {
        let fail = |s: &mut Self, why: &str| {
            s.emit(Event::CallEnded {
                call,
                reason: why.to_owned(),
            })
        };
        if !self.online {
            return fail(self, "Brak połączenia z serwerem");
        }
        let Ok(bare) = to.trim().parse::<BareJid>() else {
            return fail(self, "Nieprawidłowy adres rozmówcy");
        };
        if self.calls.map.len() >= MAX_CALLS || self.calls.map.contains_key(&call) {
            return fail(self, "Zbyt wiele rozmów naraz");
        }
        let sid = random_id();
        let mut propose = jmi("propose", &sid).append(
            Element::builder("description", NS_RTP).attr(xml_ncname!("media").into(), "audio"),
        );
        if video {
            propose = propose.append(
                Element::builder("description", NS_RTP).attr(xml_ncname!("media").into(), "video"),
            );
        }
        self.calls.map.insert(
            call,
            Call {
                sid,
                bare: bare.clone(),
                peer: None,
                incoming: false,
                jmi: true,
                stage: Stage::Ringing,
                offer: None,
                ice: HashMap::new(),
            },
        );
        self.jmi_send(Jid::from(bare), propose.build()).await;
    }

    /// Odebranie rozmowy.
    pub(super) async fn call_accept(&mut self, call: u32) {
        let Some(c) = self.calls.map.get_mut(&call) else {
            return;
        };
        if !c.incoming || c.stage != Stage::Ringing {
            return;
        }
        c.stage = Stage::Proceeded;
        if let Some(sdp) = c.offer.take() {
            // Sesja bez zaproszenia – oferta już jest.
            c.stage = Stage::Session;
            self.emit(Event::CallRemoteSdp {
                call,
                sdp,
                offer: true,
            });
            return;
        }
        let (Some(peer), sid) = (c.peer.clone(), c.sid.clone()) else {
            return;
        };
        self.jmi_send(peer, jmi("proceed", &sid).build()).await;
    }

    /// Odrzucenie rozmowy przychodzącej albo rozłączenie trwającej.
    pub(super) async fn call_hangup(&mut self, call: u32, reject: bool) {
        let Some(c) = self.calls.map.get(&call) else {
            return;
        };
        let (sid, peer, bare) = (c.sid.clone(), c.peer.clone(), c.bare.clone());
        match (c.incoming, c.stage, c.jmi) {
            // Wychodząca, jeszcze nieodebrana – wycofanie zaproszenia.
            (false, Stage::Ringing, _) => {
                self.jmi_send(
                    Jid::from(bare),
                    jmi("retract", &sid).append(reason_el("cancel")).build(),
                )
                .await;
            }
            // Przychodząca, dzwoni – odrzucenie.
            (true, Stage::Ringing, true) => {
                if let Some(p) = peer {
                    self.jmi_send(p, jmi("reject", &sid).append(reason_el("decline")).build())
                        .await;
                }
            }
            _ => {
                if let Some(p) = peer {
                    let reason = if reject { "decline" } else { "success" };
                    let term = jingle_el("session-terminate", &sid)
                        .append(reason_el(reason))
                        .build();
                    self.iq_to(true, Some(p), Pending::CallIq(call), term).await;
                }
            }
        }
        self.calls.map.remove(&call);
    }

    /// Opis sesji z okna: oferta (wychodząca, po odebraniu) albo odpowiedź (przychodząca).
    pub(super) async fn call_sdp(&mut self, call: u32, sdp_text: &str) {
        let Some(c) = self.calls.map.get_mut(&call) else {
            return;
        };
        let Some(peer) = c.peer.clone() else { return };
        let role = if c.incoming {
            Role::Responder
        } else {
            Role::Initiator
        };
        let Some((contents, group)) = sdp::sdp_to_jingle(sdp_text, role) else {
            return self.call_end(call, "Błąd przygotowania rozmowy (opis mediów)");
        };
        for content in &contents {
            if let (Some(name), Some(tr)) =
                (content.attr("name"), content.get_child("transport", NS_ICE))
                && let (Some(u), Some(p)) = (tr.attr("ufrag"), tr.attr("pwd"))
            {
                c.ice.insert(name.to_owned(), (u.to_owned(), p.to_owned()));
            }
        }
        let (action, who) = if c.incoming {
            ("session-accept", xml_ncname!("responder"))
        } else {
            ("session-initiate", xml_ncname!("initiator"))
        };
        c.stage = Stage::Session;
        let mut j = jingle_el(action, &c.sid).attr(who.into(), self.bound.as_str());
        if let Some(g) = group {
            j = j.append(g);
        }
        for content in contents {
            j = j.append(content);
        }
        self.iq_to(true, Some(peer), Pending::CallIq(call), j.build())
            .await;
    }

    /// Kandydat ICE z okna (trickle) – `transport-info`.
    pub(super) async fn call_candidate(&mut self, call: u32, mid: &str, line: &str) {
        let Some(c) = self.calls.map.get(&call) else {
            return;
        };
        let (Some(peer), Some(mid)) = (c.peer.clone(), ident(Some(mid))) else {
            return;
        };
        let Some(cand) = sdp::candidate_to_jingle(line, &random_id()) else {
            return; // koniec kandydatów albo zapis, którego nie przekładamy
        };
        let mut tr = Element::builder("transport", NS_ICE);
        if let Some((u, p)) = c.ice.get(&mid).or_else(|| c.ice.values().next()) {
            tr = tr
                .attr(xml_ncname!("ufrag").into(), u.as_str())
                .attr(xml_ncname!("pwd").into(), p.as_str());
        }
        let content = Element::builder("content", NS_JINGLE)
            .attr(xml_ncname!("creator").into(), "initiator")
            .attr(xml_ncname!("name").into(), mid)
            .append(tr.append(cand));
        let info = jingle_el("transport-info", &c.sid).append(content).build();
        self.iq_to(true, Some(peer), Pending::CallIq(call), info)
            .await;
    }

    /// Serwery STUN/TURN z serwera konta (XEP-0215).
    pub(super) async fn call_servers(&mut self, call: u32) {
        if !self.online {
            return self.emit(Event::CallServers {
                call,
                servers: Vec::new(),
            });
        }
        let to = Some(Jid::from(BareJid::from_parts(None, self.me.domain())));
        let q = Element::builder("services", NS_EXTDISCO).build();
        self.iq_to(false, to, Pending::ExtDisco(call), q).await;
    }

    pub(super) fn extdisco_result(&mut self, call: u32, payload: Option<&Element>) {
        let servers: Vec<IceServer> = payload
            .filter(|p| p.is("services", NS_EXTDISCO))
            .map(|p| {
                p.children()
                    .filter(|c| c.is("service", NS_EXTDISCO))
                    .filter_map(|c| {
                        let kind = match c.attr("type")? {
                            k @ ("stun" | "turn" | "turns") => k,
                            _ => return None,
                        };
                        let host = c.attr("host").filter(|h| valid_host(h))?;
                        let field = |n: &str| {
                            c.attr(n)
                                .filter(|v| v.len() <= 512 && !v.chars().any(char::is_control))
                                .map(str::to_owned)
                        };
                        Some(IceServer {
                            kind: kind.to_owned(),
                            host: host.to_owned(),
                            port: c
                                .attr("port")
                                .and_then(|p| p.parse().ok())
                                .filter(|p| *p != 0),
                            transport: field("transport").filter(|t| t == "udp" || t == "tcp"),
                            username: field("username"),
                            password: field("password"),
                        })
                    })
                    .take(MAX_SERVERS)
                    .collect()
            })
            .unwrap_or_default();
        if has_stun(&servers) {
            return self.emit(Event::CallServers { call, servers });
        }
        // Bez STUN z serwera konta – z DNS domeny konta, potem rozmówcy (w tle: sesja nie czeka).
        let mut domains = vec![self.me.domain().to_string()];
        if let Some(c) = self.calls.map.get(&call) {
            let peer = c.bare.domain().to_string();
            if !domains.contains(&peer) {
                domains.push(peer);
            }
        }
        let ev = self.ev.clone();
        tokio::spawn(async move {
            let mut servers = servers;
            for d in domains {
                let found = stun_from_dns(&d).await;
                if !found.is_empty() {
                    servers.extend(found);
                    break;
                }
            }
            servers.truncate(MAX_SERVERS);
            let _ = ev.send(Event::CallServers { call, servers });
        });
    }

    pub(super) fn call_iq_error(&mut self, kind: Pending, error: &StanzaError) {
        match kind {
            Pending::CallIq(call) => {
                let _ = error;
                if self
                    .calls
                    .map
                    .get(&call)
                    .is_some_and(|c| c.stage == Stage::Session)
                {
                    self.call_end(call, "Błąd połączenia. Rozmowa nie mogła zostać nawiązana.");
                }
            }
            Pending::ExtDisco(call) => self.extdisco_result(call, None),
            _ => {}
        }
    }

    // ------------------------------------------------------------ z sieci

    /// Wiadomość dzwonienia (XEP-0353); `carbon` – kopia (`Some(true)` – wysłana przez inne nasze
    /// urządzenie). `true` – obsłużona.
    pub(super) async fn jmi_in(&mut self, m: &Message, carbon: Option<bool>) -> bool {
        let Some(el) = m.payloads.iter().find(|p| p.ns() == NS_JMI) else {
            return false;
        };
        let Some(id) = ident(el.attr("id")) else {
            return true;
        };
        // Nasze inne urządzenie odebrało albo odrzuciło – tu przestaje dzwonić.
        if carbon == Some(true) {
            if matches!(el.name(), "proceed" | "reject" | "accept")
                && let Some(call) = self.calls.by_sid(&id)
                && self.calls.map[&call].incoming
            {
                self.call_end(call, "Odebrano na innym urządzeniu");
            }
            return true;
        }
        let Some(from) = m.from.clone() else {
            return true;
        };
        if from.to_bare() == self.me {
            // Własne „accept” (starsze klienty) – jak wyżej.
            if matches!(el.name(), "proceed" | "reject" | "accept")
                && let Some(call) = self.calls.by_sid(&id)
                && self.calls.map[&call].incoming
                && from.resource().map(|r| r.as_str()) != self.resource.as_deref()
            {
                self.call_end(call, "Odebrano na innym urządzeniu");
            }
            return true;
        }
        let known = self.calls.by_sid(&id);
        match (el.name(), known) {
            ("propose", None) => {
                let (audio, video) = sdp::media_of(el);
                if !(audio || video) {
                    return true;
                }
                if self.calls.map.len() >= MAX_CALLS {
                    if from.resource().is_some() {
                        self.jmi_send(from, jmi("reject", &id).append(reason_el("busy")).build())
                            .await;
                    }
                    return true;
                }
                let call = self.calls.new_number();
                self.calls.map.insert(
                    call,
                    Call {
                        sid: id,
                        bare: from.to_bare(),
                        peer: from.resource().is_some().then_some(from.clone()),
                        incoming: true,
                        jmi: true,
                        stage: Stage::Ringing,
                        offer: None,
                        ice: HashMap::new(),
                    },
                );
                self.emit(Event::CallIncoming {
                    call,
                    from: from.to_bare().to_string(),
                    video,
                });
            }
            (name, Some(call)) => {
                let c = &self.calls.map[&call];
                if c.bare != from.to_bare() {
                    return true;
                }
                match (name, c.incoming, c.stage) {
                    ("retract", true, Stage::Ringing | Stage::Proceeded) => {
                        self.call_end(call, "Rozmówca wycofał zaproszenie do rozmowy.");
                    }
                    ("proceed", false, Stage::Ringing) if from.resource().is_some() => {
                        if let Some(c) = self.calls.map.get_mut(&call) {
                            c.peer = Some(from);
                            c.stage = Stage::Proceeded;
                        }
                        self.emit(Event::CallProceed { call });
                    }
                    ("reject", false, Stage::Ringing) => {
                        let busy = el
                            .get_child("reason", NS_JINGLE)
                            .is_some_and(|r| r.get_child("busy", NS_JINGLE).is_some());
                        self.call_end(
                            call,
                            if busy {
                                "Rozmówca jest zajęty."
                            } else {
                                "Rozmowa głosowa została odrzucona."
                            },
                        );
                    }
                    _ => {}
                }
            }
            _ => {}
        }
        true
    }

    /// IQ Jingle należące do rozmowy (znana sesja albo opis RTP); `true` – obsłużone.
    pub(super) async fn call_jingle(&mut self, from: &Jid, id: &str, j: &Element) -> bool {
        let Some(sid) = ident(j.attr("sid")) else {
            return false;
        };
        let action = j.attr("action").unwrap_or_default();
        let known = self.calls.by_sid(&sid);
        let rtp = sdp::media_of(j) != (false, false);
        if known.is_none() && !(action == "session-initiate" && rtp) {
            return false;
        }
        // Sesja innej osoby pod tym samym identyfikatorem – nie nasza.
        if let Some(call) = known
            && self.calls.map[&call].bare != from.to_bare()
        {
            return false;
        }
        let ack = tokio_xmpp::parsers::iq::Iq::Result {
            from: None,
            to: Some(from.clone()),
            id: id.to_owned(),
            payload: None,
        };
        self.send(ack).await;
        match (action, known) {
            ("session-initiate", known) => {
                let Some(offer) = sdp::jingle_to_sdp(j, Role::Initiator) else {
                    let term = jingle_el("session-terminate", &sid)
                        .append(reason_el("failed-application"))
                        .build();
                    self.iq_to(true, Some(from.clone()), Pending::JingleOther, term)
                        .await;
                    if let Some(call) = known {
                        self.call_end(call, "Rozmówca wysłał nieobsługiwany opis mediów");
                    }
                    return true;
                };
                match known {
                    // Po odebraniu zaproszenia – oferta do okna.
                    Some(call) => {
                        let ok = self
                            .calls
                            .map
                            .get(&call)
                            .is_some_and(|c| c.incoming && c.stage == Stage::Proceeded);
                        if !ok {
                            return true;
                        }
                        if let Some(c) = self.calls.map.get_mut(&call) {
                            c.peer = Some(from.clone());
                            c.stage = Stage::Session;
                        }
                        self.emit(Event::CallRemoteSdp {
                            call,
                            sdp: offer,
                            offer: true,
                        });
                    }
                    // Bez zaproszenia (starsze klienty) – dzwoni, oferta czeka na odebranie.
                    None => {
                        if self.calls.map.len() >= MAX_CALLS {
                            let term = jingle_el("session-terminate", &sid)
                                .append(reason_el("busy"))
                                .build();
                            self.iq_to(true, Some(from.clone()), Pending::JingleOther, term)
                                .await;
                            return true;
                        }
                        let video = sdp::media_of(j).1;
                        let call = self.calls.new_number();
                        self.calls.map.insert(
                            call,
                            Call {
                                sid,
                                bare: from.to_bare(),
                                peer: Some(from.clone()),
                                incoming: true,
                                jmi: false,
                                stage: Stage::Ringing,
                                offer: Some(offer),
                                ice: HashMap::new(),
                            },
                        );
                        self.emit(Event::CallIncoming {
                            call,
                            from: from.to_bare().to_string(),
                            video,
                        });
                    }
                }
            }
            ("session-accept", Some(call)) => {
                let ok = self
                    .calls
                    .map
                    .get(&call)
                    .is_some_and(|c| !c.incoming && c.peer.as_ref() == Some(from));
                if !ok {
                    return true;
                }
                match sdp::jingle_to_sdp(j, Role::Responder) {
                    Some(answer) => self.emit(Event::CallRemoteSdp {
                        call,
                        sdp: answer,
                        offer: false,
                    }),
                    None => {
                        self.call_hangup(call, true).await;
                        self.emit(Event::CallEnded {
                            call,
                            reason: "Rozmówca wysłał nieobsługiwany opis mediów".into(),
                        });
                    }
                }
            }
            ("transport-info", Some(call)) => {
                for content in j.children().filter(|c| c.is("content", NS_JINGLE)).take(8) {
                    let Some(mid) = ident(content.attr("name")) else {
                        continue;
                    };
                    let Some(tr) = content.get_child("transport", NS_ICE) else {
                        continue;
                    };
                    for c in tr.children().filter(|c| c.is("candidate", NS_ICE)).take(32) {
                        if let Some(line) = sdp::candidate_to_sdp(c) {
                            self.emit(Event::CallCandidate {
                                call,
                                mid: mid.clone(),
                                candidate: line,
                            });
                        }
                    }
                }
            }
            ("session-terminate", Some(call)) => {
                let reason = j
                    .get_child("reason", NS_JINGLE)
                    .and_then(|r| r.children().find(|c| c.name() != "text"))
                    .map(|r| r.name().to_owned())
                    .unwrap_or_default();
                let text = match reason.as_str() {
                    "success" | "" => "Rozmowa głosowa została zakończona.",
                    "decline" => "Rozmowa głosowa została odrzucona.",
                    "busy" => "Rozmówca jest zajęty.",
                    "cancel" | "gone" => "Rozmówca zakończył rozmowę.",
                    "connectivity-error" | "failed-transport" => {
                        "Błąd połączenia. Rozmowa głosowa nie mogła zostać nawiązana."
                    }
                    "failed-application"
                    | "unsupported-applications"
                    | "incompatible-parameters" => "Rozmówca nie obsługuje tego rodzaju rozmowy.",
                    _ => "Rozmowa głosowa została zakończona.",
                };
                self.call_end(call, text);
            }
            // Dzwoni u rozmówcy, wyciszenie, aktywność – nic do zrobienia.
            _ => {}
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Rekordy `_stun._udp` (jak jix.im: dwa wpisy tego samego serwera, zapasowy na 443).
    #[test]
    fn stun_from_srv_records_is_checked() {
        let records = [
            (20, "xmpp.jix.im.".to_owned(), 443),
            (10, "xmpp.jix.im.".to_owned(), 3478),
            (10, "xmpp.jix.im.".to_owned(), 3478),
            (5, "zły host/?x".to_owned(), 3478),
            (1, "zero.example".to_owned(), 0),
            (0, String::new(), 3478),
        ];
        let s = stun_servers(records.into_iter());
        let got: Vec<_> = s
            .iter()
            .map(|s| (s.kind.as_str(), s.host.as_str(), s.port))
            .collect();
        assert_eq!(
            got,
            [
                ("stun", "xmpp.jix.im", Some(3478)),
                ("stun", "xmpp.jix.im", Some(443))
            ]
        );
        assert!(stun_servers(std::iter::empty()).is_empty());
    }

    #[test]
    fn servers_without_stun_need_fallback() {
        let s = |kind: &str| IceServer {
            kind: kind.into(),
            host: "h".into(),
            port: None,
            transport: None,
            username: None,
            password: None,
        };
        assert!(!has_stun(&[]));
        assert!(!has_stun(&[s("stuns")]));
        assert!(has_stun(&[s("turns")]));
        assert!(has_stun(&[s("stun")]));
    }
}
