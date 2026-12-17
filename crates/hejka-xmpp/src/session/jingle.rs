//! Bezpośrednie przesyłanie plików (etap 6; wzór: okno zgody `frmTransferAuth`, lista `frmTransfers`):
//! Jingle File Transfer (XEP-0234) przez In-Band Bytestreams (XEP-0261, XEP-0047), przy odbiorze
//! także SOCKS5 Bytestreams (XEP-0260, XEP-0065 – łączymy się z kandydatami nadawcy, także z jego
//! pośrednikiem), oraz odbiór starszym Stream Initiation (XEP-0096) przez IBB.
//!
//! Sesja nie dotyka plików: przyjmowane porcje idą do aplikacji ([`Event::FileData`]), wysyłane
//! aplikacja podaje na prośbę ([`Event::FileNext`] → [`crate::Command::FileChunk`]) – ten sam obieg
//! co pliki sieci z wtyczek. Granice danych: nadawca (tylko rozmówca transferu), nazwa (oczyszczona,
//! do 255 znaków), rozmiar (do [`MAX_FILE`]), porcja (do rozmiaru bloku i do zapowiedzianego
//! rozmiaru), kolejność porcji (`seq`), skrót pliku (SHA-256 / SHA-1 – sprawdzany), kandydaci
//! SOCKS5 (do 8, nazwa do 255 znaków, port różny od 0), najwięcej [`MAX_TRANSFERS`] transferów naraz.

use std::collections::{HashMap, VecDeque};
use std::time::Duration;

use base64::Engine;
use hejka_core::contact::clean_text;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::sync::mpsc;
use tokio_xmpp::jid::{BareJid, Jid};
use tokio_xmpp::minidom::Element;
use tokio_xmpp::minidom::rxml::xml_ncname;
use tokio_xmpp::parsers::iq::Iq;
use tokio_xmpp::parsers::stanza_error::{DefinedCondition, ErrorType, StanzaError};

use super::{Pending, Session};
use crate::Event;

pub(crate) const NS_JINGLE: &str = "urn:xmpp:jingle:1";
pub(crate) const NS_FT: &str = "urn:xmpp:jingle:apps:file-transfer:5";
pub(crate) const NS_JIBB: &str = "urn:xmpp:jingle:transports:ibb:1";
pub(crate) const NS_S5B: &str = "urn:xmpp:jingle:transports:s5b:1";
pub(crate) const NS_IBB: &str = "http://jabber.org/protocol/ibb";
pub(crate) const NS_SI: &str = "http://jabber.org/protocol/si";
pub(crate) const NS_SI_FT: &str = "http://jabber.org/protocol/si/profile/file-transfer";
const NS_FEATURE_NEG: &str = "http://jabber.org/protocol/feature-neg";
const NS_DATA: &str = "jabber:x:data";
const NS_HASHES: &str = "urn:xmpp:hashes:2";

/// Największy przyjmowany plik.
pub const MAX_FILE: u64 = 1024 * 1024 * 1024;
/// Porcja IBB wysyłana przez program (zalecana w XEP-0047).
pub const BLOCK: u16 = 4096;
/// Porcje w drodze naraz przy wysyłaniu (bez czekania na każde potwierdzenie).
const WINDOW: usize = 8;
/// Najwięcej transferów naraz na koncie (obce oferty ponad limit – odrzucone).
pub const MAX_TRANSFERS: usize = 32;
const MAX_CANDIDATES: usize = 8;
/// Czas na połączenie z jednym kandydatem SOCKS5 i na odpowiedź na powitanie.
const CONNECT: Duration = Duration::from_secs(8);
/// Najdłuższy identyfikator (sesji, strumienia, kandydata) przyjmowany z sieci.
const MAX_ID: usize = 128;
/// Najwięcej zasobów kontaktu zapamiętanych do wyboru adresata.
const MAX_RESOURCES: usize = 16;
/// Najwięcej kontaktów z zapamiętanymi zasobami.
const MAX_PEERS: usize = 5000;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Kind {
    Jingle,
    /// Stream Initiation (XEP-0096) – tylko odbiór.
    Si,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Stage {
    /// Oferta czeka na decyzję (odbiór) albo na przyjęcie przez rozmówcę (wysyłanie).
    Offered,
    /// Przyjęta, strumień jeszcze nie otwarty.
    Accepted,
    /// Dane płyną.
    Open,
    /// Wysłane wszystko, czekamy na zamknięcie strumienia.
    Closing,
}

/// Kandydat SOCKS5 nadawcy.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Candidate {
    cid: String,
    host: String,
    port: u16,
    priority: u32,
}

struct Transfer {
    peer: Jid,
    outgoing: bool,
    kind: Kind,
    stage: Stage,
    /// Sesja Jingle albo identyfikator SI.
    sid: String,
    content: String,
    creator: String,
    /// Strumień IBB (gdy uzgodniony).
    ibb_sid: Option<String>,
    block: u16,
    /// Zapowiedziany rozmiar; 0 – nieznany (tylko odbiór).
    size: u64,
    /// Odebrane albo potwierdzone wysłane bajty.
    done: u64,
    /// Wysyłanie: bajty, o które poprosiliśmy aplikację.
    requested: u64,
    /// Wysyłanie: długości porcji w drodze (prośba albo wysłane bez potwierdzenia).
    flight: VecDeque<usize>,
    seq: u16,
    /// Zapytanie SI czekające na odpowiedź (decyzję użytkownika).
    si_iq: Option<String>,
    /// Zapowiedziany skrót pliku i liczony skrót odebranych bajtów.
    hash: Option<(&'static ring::digest::Algorithm, Vec<u8>)>,
    digest: Option<ring::digest::Context>,
    /// Odbiór SOCKS5: kandydaci nadawcy, adres celu i zadanie łączenia.
    s5b: Option<S5b>,
}

struct S5b {
    sid: String,
    candidates: Vec<Candidate>,
    task: Option<tokio::task::AbortHandle>,
}

impl Drop for S5b {
    fn drop(&mut self) {
        if let Some(t) = self.task.take() {
            t.abort();
        }
    }
}

/// Wynik zadania SOCKS5 do pętli sesji.
pub(crate) enum Io {
    Used { transfer: u32, cid: String },
    Failed { transfer: u32 },
    Data { transfer: u32, data: Vec<u8> },
    Eof { transfer: u32 },
}

/// Transfery konta.
pub(crate) struct Transfers {
    map: HashMap<u32, Transfer>,
    next: u32,
    io: mpsc::UnboundedSender<Io>,
    /// Zasoby kontaktów i ich priorytet (z obecności) – adresat oferty Jingle musi mieć zasób.
    peers: HashMap<BareJid, Vec<(String, i8)>>,
}

impl Transfers {
    pub fn new(io: mpsc::UnboundedSender<Io>) -> Self {
        Self {
            map: HashMap::new(),
            next: 0,
            io,
            peers: HashMap::new(),
        }
    }

    fn new_number(&mut self) -> u32 {
        // Numery odbieranych transferów – poniżej numerów wysyłanych z aplikacji (bit 31).
        self.next = (self.next % 0x7fff_fff0) + 1;
        self.next
    }

    /// Obecność kontaktu: zapamiętuje albo usuwa jego zasób.
    pub fn presence(&mut self, from: &Jid, priority: i8, available: bool) {
        let Some(res) = from.resource() else { return };
        let bare = from.to_bare();
        let list = self.peers.entry(bare.clone()).or_default();
        list.retain(|(r, _)| r != res.as_str());
        if available && list.len() < MAX_RESOURCES {
            list.push((res.as_str().to_owned(), priority));
        }
        if list.is_empty() {
            self.peers.remove(&bare);
        } else if self.peers.len() > MAX_PEERS {
            self.peers.clear();
        }
    }

    /// Pełny adres rozmówcy: podany z zasobem albo zasób o najwyższym priorytecie.
    fn resolve(&self, to: &Jid) -> Option<Jid> {
        if to.resource().is_some() {
            return Some(to.clone());
        }
        let bare = to.to_bare();
        let (res, _) = self.peers.get(&bare)?.iter().max_by_key(|(_, p)| *p)?;
        format!("{bare}/{res}").parse().ok()
    }
}

/// Identyfikator z sieci: niepusty, do [`MAX_ID`] znaków, bez znaków sterujących.
pub(crate) fn ident(s: Option<&str>) -> Option<String> {
    let s = s?;
    (!s.is_empty() && s.len() <= MAX_ID && !s.chars().any(char::is_control)).then(|| s.to_owned())
}

pub(crate) fn random_id() -> String {
    use ring::rand::SecureRandom;
    let mut b = [0u8; 12];
    if ring::rand::SystemRandom::new().fill(&mut b).is_err() {
        // Bez losowości systemu – czas jako ostatnia deska (identyfikator nie jest tajny).
        let t = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or_default();
        b[..12].copy_from_slice(&t.to_le_bytes()[..12]);
    }
    b.iter().map(|x| format!("{x:02x}")).collect()
}

fn hash_algo(name: &str) -> Option<&'static ring::digest::Algorithm> {
    match name {
        "sha-256" => Some(&ring::digest::SHA256),
        "sha-1" => Some(&ring::digest::SHA1_FOR_LEGACY_USE_ONLY),
        _ => None,
    }
}

/// Adres celu SOCKS5 (XEP-0260 §2.2): SHA-1 z sesji, inicjatora i odbiorcy, szesnastkowo.
pub fn dstaddr(sid: &str, initiator: &str, responder: &str) -> String {
    let d = ring::digest::digest(
        &ring::digest::SHA1_FOR_LEGACY_USE_ONLY,
        format!("{sid}{initiator}{responder}").as_bytes(),
    );
    d.as_ref().iter().map(|b| format!("{b:02x}")).collect()
}

/// Kandydat SOCKS5 z oferty: identyfikator, adres, port, priorytet.
pub(crate) type OfferCandidate = (String, String, u16, u32);

/// Oferta pliku z `session-initiate` albo SI.
#[derive(Debug, Default, PartialEq)]
pub(crate) struct Offer {
    pub name: String,
    pub size: u64,
    pub content: String,
    pub creator: String,
    pub ibb: Option<(String, u16)>,
    pub s5b: Option<(String, Vec<OfferCandidate>)>,
    pub hash: Option<(String, Vec<u8>)>,
}

fn file_of(file: &Element, ns: &str) -> (String, u64, Option<(String, Vec<u8>)>) {
    let name = file
        .get_child("name", ns)
        .map(|n| n.text())
        .unwrap_or_default();
    let size = file
        .get_child("size", ns)
        .and_then(|s| s.text().trim().parse().ok())
        .unwrap_or(0);
    let hash = file
        .children()
        .filter(|c| c.is("hash", NS_HASHES))
        .find_map(|h| {
            let algo = h.attr("algo")?;
            hash_algo(algo)?;
            let bytes = base64::engine::general_purpose::STANDARD
                .decode(h.text().trim())
                .ok()?;
            Some((algo.to_owned(), bytes))
        });
    (name, size, hash)
}

/// Rozbiór oferty Jingle (XEP-0234) – `None`, gdy to nie plik albo nie ma znanego transportu.
pub(crate) fn parse_jingle_offer(j: &Element) -> Option<Offer> {
    let content = j.get_child("content", NS_JINGLE)?;
    let desc = content.get_child("description", NS_FT)?;
    let file = desc.get_child("file", NS_FT)?;
    let (name, size, hash) = file_of(file, NS_FT);
    let mut offer = Offer {
        name,
        size,
        hash,
        content: ident(content.attr("name"))?,
        creator: content.attr("creator").unwrap_or("initiator").to_owned(),
        ..Default::default()
    };
    for t in content.children().filter(|c| c.name() == "transport") {
        if t.ns() == NS_JIBB {
            let block = t
                .attr("block-size")
                .and_then(|b| b.parse::<u16>().ok())
                .filter(|b| *b > 0)?;
            offer.ibb = Some((ident(t.attr("sid"))?, block));
        } else if t.ns() == NS_S5B {
            let cands = t
                .children()
                .filter(|c| c.is("candidate", NS_S5B))
                .filter_map(|c| {
                    let host = c.attr("host").filter(|h| !h.is_empty() && h.len() <= 255)?;
                    let port = c
                        .attr("port")
                        .map(|p| p.parse::<u16>().ok())
                        .unwrap_or(Some(1080))
                        .filter(|p| *p != 0)?;
                    Some((
                        ident(c.attr("cid"))?,
                        host.to_owned(),
                        port,
                        c.attr("priority").and_then(|p| p.parse().ok()).unwrap_or(0),
                    ))
                })
                .take(MAX_CANDIDATES)
                .collect();
            offer.s5b = Some((ident(t.attr("sid"))?, cands));
        }
    }
    (offer.ibb.is_some() || offer.s5b.is_some()).then_some(offer)
}

/// Rozbiór oferty SI (XEP-0096) – tylko, gdy nadawca proponuje IBB.
pub(crate) fn parse_si_offer(si: &Element) -> Option<Offer> {
    if si.attr("profile") != Some(NS_SI_FT) {
        return None;
    }
    let id = ident(si.attr("id"))?;
    let file = si.get_child("file", NS_SI_FT)?;
    let name = file.attr("name").unwrap_or_default().to_owned();
    let size = file.attr("size").and_then(|s| s.parse().ok()).unwrap_or(0);
    let ibb = si
        .get_child("feature", NS_FEATURE_NEG)?
        .get_child("x", NS_DATA)?
        .children()
        .filter(|f| f.is("field", NS_DATA) && f.attr("var") == Some("stream-method"))
        .flat_map(|f| f.children())
        .filter(|o| o.is("option", NS_DATA))
        .filter_map(|o| o.get_child("value", NS_DATA))
        .any(|v| v.text().trim() == NS_IBB);
    ibb.then(|| Offer {
        name,
        size,
        content: id.clone(),
        creator: "initiator".into(),
        ibb: Some((id, BLOCK)),
        ..Default::default()
    })
}

fn el(name: &str, ns: &str) -> tokio_xmpp::minidom::ElementBuilder {
    Element::builder(name, ns)
}

pub(crate) fn jingle_el(action: &str, sid: &str) -> tokio_xmpp::minidom::ElementBuilder {
    el("jingle", NS_JINGLE)
        .attr(xml_ncname!("action").into(), action)
        .attr(xml_ncname!("sid").into(), sid)
}

pub(crate) fn reason_el(reason: &str) -> Element {
    el("reason", NS_JINGLE)
        .append(Element::builder(reason, NS_JINGLE))
        .build()
}

fn ibb_transport(sid: &str, block: u16) -> Element {
    el("transport", NS_JIBB)
        .attr(xml_ncname!("block-size").into(), block.to_string())
        .attr(xml_ncname!("sid").into(), sid)
        .build()
}

/// Połączenie SOCKS5 (RFC 1928, bez uwierzytelnienia, cel jako nazwa – XEP-0065).
pub async fn socks5_connect(host: &str, port: u16, dst: &str) -> std::io::Result<TcpStream> {
    let mut s = tokio::time::timeout(CONNECT, TcpStream::connect((host, port)))
        .await
        .map_err(|_| std::io::ErrorKind::TimedOut)??;
    let hello = async {
        s.write_all(&[5, 1, 0]).await?;
        let mut r = [0u8; 2];
        s.read_exact(&mut r).await?;
        if r != [5, 0] {
            return Err(std::io::Error::other("SOCKS5: odmowa"));
        }
        let mut req = vec![5, 1, 0, 3, dst.len() as u8];
        req.extend_from_slice(dst.as_bytes());
        req.extend_from_slice(&[0, 0]);
        s.write_all(&req).await?;
        let mut head = [0u8; 5];
        s.read_exact(&mut head).await?;
        if head[0] != 5 || head[1] != 0 {
            return Err(std::io::Error::other("SOCKS5: brak połączenia"));
        }
        // Reszta odpowiedzi: adres (rodzaj w head[3]) i port.
        let rest = match head[3] {
            1 => 4 + 2 - 1,
            4 => 16 + 2 - 1,
            3 => head[4] as usize + 2,
            _ => return Err(std::io::Error::other("SOCKS5: zła odpowiedź")),
        };
        let mut skip = vec![0u8; rest];
        s.read_exact(&mut skip).await?;
        Ok(())
    };
    tokio::time::timeout(CONNECT, hello)
        .await
        .map_err(|_| std::io::ErrorKind::TimedOut)??;
    Ok(s)
}

/// Zadanie odbioru SOCKS5: kandydaci po kolei (najwyższy priorytet pierwszy), potem czytanie.
fn spawn_s5b(
    io: mpsc::UnboundedSender<Io>,
    transfer: u32,
    mut candidates: Vec<Candidate>,
    dst: String,
) -> tokio::task::AbortHandle {
    candidates.sort_by_key(|c| std::cmp::Reverse(c.priority));
    tokio::spawn(async move {
        for c in candidates {
            let Ok(mut s) = socks5_connect(&c.host, c.port, &dst).await else {
                continue;
            };
            let _ = io.send(Io::Used {
                transfer,
                cid: c.cid.clone(),
            });
            let mut buf = vec![0u8; 32 * 1024];
            loop {
                match s.read(&mut buf).await {
                    Ok(0) | Err(_) => {
                        let _ = io.send(Io::Eof { transfer });
                        return;
                    }
                    Ok(n) => {
                        if io
                            .send(Io::Data {
                                transfer,
                                data: buf[..n].to_vec(),
                            })
                            .is_err()
                        {
                            return;
                        }
                    }
                }
            }
        }
        let _ = io.send(Io::Failed { transfer });
    })
    .abort_handle()
}

impl Session {
    async fn ack(&self, to: Jid, id: String) {
        self.send(Iq::Result {
            from: None,
            to: Some(to),
            id,
            payload: None,
        })
        .await;
    }

    async fn iq_error(&self, to: Jid, id: String, condition: DefinedCondition) {
        self.send(Iq::Error {
            from: None,
            to: Some(to),
            id,
            error: StanzaError::new(ErrorType::Cancel, condition, "pl", ""),
            payload: None,
        })
        .await;
    }

    /// Obecność kontaktu – zasób do wyboru adresata pliku.
    pub(super) fn jingle_presence(&mut self, from: &Jid, priority: i8, available: bool) {
        self.jingle.presence(from, priority, available);
    }

    fn file_end(&mut self, transfer: u32, result: Result<(), String>) {
        if self.jingle.map.remove(&transfer).is_some() {
            self.emit(Event::FileEnd { transfer, result });
        }
    }

    /// Zerwane połączenie (nowa sesja) albo koniec: wszystkie transfery kończą się błędem.
    pub(super) fn jingle_fail_all(&mut self, reason: &str) {
        let all: Vec<u32> = self.jingle.map.keys().copied().collect();
        for t in all {
            self.file_end(t, Err(reason.to_owned()));
        }
    }

    fn find(&self, peer: &Jid, f: impl Fn(&Transfer) -> bool) -> Option<u32> {
        self.jingle
            .map
            .iter()
            .find(|(_, t)| t.peer == *peer && f(t))
            .map(|(k, _)| *k)
    }

    /// IQ `set` z Jingle, IBB albo SI; `true` – obsłużone.
    pub(super) async fn jingle_iq(
        &mut self,
        from: Option<Jid>,
        id: &str,
        payload: &Element,
    ) -> bool {
        let Some(from) = from else {
            return false;
        };
        let id = id.to_owned();
        if payload.is("jingle", NS_JINGLE) && self.call_jingle(&from, &id, payload).await {
            // Rozmowa głosowa albo wideo – `calls.rs`.
        } else if payload.is("jingle", NS_JINGLE) {
            self.jingle_in(from, id, payload).await;
        } else if payload.is("open", NS_IBB) {
            self.ibb_open_in(from, id, payload).await;
        } else if payload.is("data", NS_IBB) {
            self.ibb_data_in(from, id, payload).await;
        } else if payload.is("close", NS_IBB) {
            self.ibb_close_in(from, id, payload).await;
        } else if payload.is("si", NS_SI) {
            self.si_in(from, id, payload).await;
        } else {
            return false;
        }
        true
    }

    async fn jingle_in(&mut self, from: Jid, id: String, j: &Element) {
        let Some(sid) = ident(j.attr("sid")) else {
            return self.iq_error(from, id, DefinedCondition::BadRequest).await;
        };
        let action = j.attr("action").unwrap_or_default();
        let found = self.find(&from, |t| t.kind == Kind::Jingle && t.sid == sid);
        match (action, found) {
            ("session-initiate", None) => self.offer_in(from, id, sid, j).await,
            ("session-accept", Some(t)) => {
                self.ack(from, id).await;
                self.accepted_out(t, j).await;
            }
            ("session-terminate", found) => {
                self.ack(from, id).await;
                if let Some(t) = found {
                    self.terminated(t, j);
                }
            }
            // SOCKS5: „candidate-error” nadawcy (my nie mamy własnych kandydatów) – czekamy na
            // `transport-replace` (IBB) albo koniec sesji; „activated” – pośrednik gotowy.
            ("transport-info", Some(_)) => self.ack(from, id).await,
            ("transport-replace", Some(t)) => {
                self.ack(from, id).await;
                self.transport_replace(t, j).await;
            }
            ("transport-accept" | "session-info" | "description-info", Some(_)) => {
                self.ack(from, id).await;
            }
            // Inna aplikacja Jingle (np. rozmowy głosowe) – nie ten moduł.
            _ => {
                let mut error =
                    StanzaError::new(ErrorType::Cancel, DefinedCondition::ItemNotFound, "pl", "");
                error.other = Some(el("unknown-session", "urn:xmpp:jingle:errors:1").build());
                self.send(Iq::Error {
                    from: None,
                    to: Some(from),
                    id,
                    error,
                    payload: None,
                })
                .await;
            }
        }
    }

    /// Oferta pliku od rozmówcy: przyjęta do decyzji użytkownika.
    async fn offer_in(&mut self, from: Jid, id: String, sid: String, j: &Element) {
        let Some(offer) = parse_jingle_offer(j) else {
            // Nie plik albo nieznany transport – sesja odrzucona (XEP-0166 §6.3.2).
            self.ack(from.clone(), id).await;
            let has_ft = j
                .get_child("content", NS_JINGLE)
                .and_then(|c| c.get_child("description", NS_FT))
                .is_some();
            let reason = if has_ft {
                "unsupported-transports"
            } else {
                "unsupported-applications"
            };
            let term = jingle_el("session-terminate", &sid)
                .append(reason_el(reason))
                .build();
            self.iq_to(true, Some(from), Pending::JingleOther, term)
                .await;
            return;
        };
        if self.jingle.map.len() >= MAX_TRANSFERS || offer.size > MAX_FILE {
            self.ack(from.clone(), id).await;
            let term = jingle_el("session-terminate", &sid)
                .append(reason_el("decline"))
                .build();
            self.iq_to(true, Some(from), Pending::JingleOther, term)
                .await;
            return;
        }
        self.ack(from.clone(), id).await;
        self.add_offer(from, Kind::Jingle, sid, offer, None);
    }

    fn add_offer(
        &mut self,
        from: Jid,
        kind: Kind,
        sid: String,
        offer: Offer,
        si_iq: Option<String>,
    ) {
        let name = clean_text(&offer.name, 255);
        let name = if name.trim().is_empty() {
            "plik".to_owned()
        } else {
            name
        };
        let hash = offer
            .hash
            .and_then(|(a, h)| hash_algo(&a).map(|alg| (alg, h)));
        let transfer = self.jingle.new_number();
        self.jingle.map.insert(
            transfer,
            Transfer {
                peer: from.clone(),
                outgoing: false,
                kind,
                stage: Stage::Offered,
                sid,
                content: offer.content,
                creator: offer.creator,
                ibb_sid: offer.ibb.as_ref().map(|(s, _)| s.clone()),
                block: offer.ibb.as_ref().map(|(_, b)| *b).unwrap_or(BLOCK),
                size: offer.size,
                done: 0,
                requested: 0,
                flight: VecDeque::new(),
                seq: 0,
                si_iq,
                digest: hash.as_ref().map(|(a, _)| ring::digest::Context::new(a)),
                hash,
                s5b: offer.s5b.map(|(sid, c)| S5b {
                    sid,
                    candidates: c
                        .into_iter()
                        .map(|(cid, host, port, priority)| Candidate {
                            cid,
                            host,
                            port,
                            priority,
                        })
                        .collect(),
                    task: None,
                }),
            },
        );
        self.emit(Event::FileOffer {
            transfer,
            from: from.to_bare().to_string(),
            name,
            size: offer.size,
        });
    }

    /// Oferta SI (XEP-0096): odpowiedź dopiero po decyzji użytkownika.
    async fn si_in(&mut self, from: Jid, id: String, si: &Element) {
        let Some(offer) = parse_si_offer(si) else {
            // Bez IBB albo nie plik – „no-valid-streams” (XEP-0095 §4.2).
            return self.iq_error(from, id, DefinedCondition::BadRequest).await;
        };
        if self.jingle.map.len() >= MAX_TRANSFERS || offer.size > MAX_FILE {
            return self.iq_error(from, id, DefinedCondition::Forbidden).await;
        }
        let sid = offer.content.clone();
        self.add_offer(from, Kind::Si, sid, offer, Some(id));
    }

    /// Decyzja użytkownika o ofercie.
    pub(super) async fn file_answer(&mut self, transfer: u32, accept: bool) {
        let Some(t) = self.jingle.map.get_mut(&transfer) else {
            return;
        };
        if t.outgoing || t.stage != Stage::Offered {
            return;
        }
        let peer = t.peer.clone();
        let sid = t.sid.clone();
        if !accept {
            match t.kind {
                Kind::Si => {
                    let iq = t.si_iq.take().unwrap_or_default();
                    self.iq_error(peer, iq, DefinedCondition::Forbidden).await;
                }
                Kind::Jingle => {
                    let term = jingle_el("session-terminate", &sid)
                        .append(reason_el("decline"))
                        .build();
                    self.iq_to(true, Some(peer), Pending::JingleOther, term)
                        .await;
                }
            }
            return self.file_end(transfer, Err("odrzucony".into()));
        }
        t.stage = Stage::Accepted;
        match t.kind {
            Kind::Si => {
                let iq = t.si_iq.take().unwrap_or_default();
                let reply = el("si", NS_SI)
                    .append(
                        el("feature", NS_FEATURE_NEG).append(
                            el("x", NS_DATA)
                                .attr(xml_ncname!("type").into(), "submit")
                                .append(
                                    el("field", NS_DATA)
                                        .attr(xml_ncname!("var").into(), "stream-method")
                                        .append(el("value", NS_DATA).append(NS_IBB)),
                                ),
                        ),
                    )
                    .build();
                self.send(Iq::Result {
                    from: None,
                    to: Some(peer),
                    id: iq,
                    payload: Some(reply),
                })
                .await;
            }
            Kind::Jingle => {
                let mut content = el("content", NS_JINGLE)
                    .attr(xml_ncname!("creator").into(), t.creator.as_str())
                    .attr(xml_ncname!("name").into(), t.content.as_str())
                    .append(el("description", NS_FT));
                let start_s5b = if let Some((ibb, block)) = t
                    .ibb_sid
                    .clone()
                    .map(|s| (s, t.block))
                    .filter(|_| t.s5b.is_none())
                {
                    content = content.append(ibb_transport(&ibb, block));
                    None
                } else if let Some(s5b) = &t.s5b {
                    // Odbiorca bez własnych kandydatów – łączy się z kandydatami nadawcy.
                    let dst = dstaddr(&sid, &peer.to_string(), &self.bound);
                    content = content.append(
                        el("transport", NS_S5B)
                            .attr(xml_ncname!("sid").into(), s5b.sid.as_str())
                            .attr(xml_ncname!("dstaddr").into(), dst.as_str())
                            .attr(xml_ncname!("mode").into(), "tcp"),
                    );
                    Some((s5b.candidates.clone(), dst))
                } else {
                    None
                };
                let accept = jingle_el("session-accept", &sid)
                    .attr(xml_ncname!("responder").into(), self.bound.as_str())
                    .append(content)
                    .build();
                self.iq_to(true, Some(peer), Pending::JingleOther, accept)
                    .await;
                if let Some((cands, dst)) = start_s5b {
                    let task = spawn_s5b(self.jingle.io.clone(), transfer, cands, dst);
                    if let Some(s) = self
                        .jingle
                        .map
                        .get_mut(&transfer)
                        .and_then(|t| t.s5b.as_mut())
                    {
                        s.task = Some(task);
                    }
                }
            }
        }
    }

    /// Przerwanie przez użytkownika (Transfery plików → „Przerwij”).
    pub(super) async fn file_cancel(&mut self, transfer: u32) {
        let Some(t) = self.jingle.map.get(&transfer) else {
            return;
        };
        let peer = t.peer.clone();
        match t.kind {
            Kind::Jingle => {
                let term = jingle_el("session-terminate", &t.sid)
                    .append(reason_el("cancel"))
                    .build();
                self.iq_to(true, Some(peer), Pending::JingleOther, term)
                    .await;
            }
            Kind::Si => {
                if let Some(ibb) = &t.ibb_sid {
                    let close = el("close", NS_IBB)
                        .attr(xml_ncname!("sid").into(), ibb.as_str())
                        .build();
                    self.iq_to(true, Some(peer), Pending::JingleOther, close)
                        .await;
                }
            }
        }
        self.file_end(transfer, Err("przerwany".into()));
    }

    /// `session-terminate` od rozmówcy.
    fn terminated(&mut self, transfer: u32, j: &Element) {
        let reason = j
            .get_child("reason", NS_JINGLE)
            .and_then(|r| {
                r.children()
                    .find(|c| c.ns() == NS_JINGLE && c.name() != "text")
            })
            .map(|r| r.name().to_owned())
            .unwrap_or_default();
        let Some(t) = self.jingle.map.get(&transfer) else {
            return;
        };
        // Odbiór całego pliku, a nadawca kończy sesję – zakończenie jak po zamknięciu strumienia.
        if !t.outgoing && t.size > 0 && t.done == t.size {
            return self.finish_in(transfer);
        }
        if t.outgoing && reason == "success" && t.done == t.size {
            return self.file_end(transfer, Ok(()));
        }
        let text = match (t.outgoing, reason.as_str()) {
            (true, "decline") => "Rozmówca odrzucił plik".to_owned(),
            (true, "busy") => "Rozmówca jest zajęty".to_owned(),
            (_, "cancel") => "przerwany".to_owned(),
            (_, "unsupported-transports" | "failed-transport" | "connectivity-error") => {
                "Nie udało się zestawić połączenia z rozmówcą".to_owned()
            }
            (_, "unsupported-applications" | "failed-application") => {
                "Rozmówca nie przyjmuje plików w ten sposób".to_owned()
            }
            _ => "Rozmówca przerwał przesyłanie".to_owned(),
        };
        self.file_end(transfer, Err(text));
    }

    /// Nadawca przechodzi na IBB (XEP-0260 §2.4): zgoda i czekanie na `open`.
    async fn transport_replace(&mut self, transfer: u32, j: &Element) {
        let Some(t) = self.jingle.map.get_mut(&transfer) else {
            return;
        };
        let ibb = j
            .get_child("content", NS_JINGLE)
            .and_then(|c| c.get_child("transport", NS_JIBB))
            .and_then(|tr| {
                Some((
                    ident(tr.attr("sid"))?,
                    tr.attr("block-size")?
                        .parse::<u16>()
                        .ok()
                        .filter(|b| *b > 0)?,
                ))
            });
        let peer = t.peer.clone();
        let sid = t.sid.clone();
        let Some((ibb_sid, block)) = ibb.filter(|_| !t.outgoing) else {
            let reject = jingle_el("transport-reject", &sid).build();
            self.iq_to(true, Some(peer), Pending::JingleOther, reject)
                .await;
            return;
        };
        t.s5b = None;
        t.ibb_sid = Some(ibb_sid.clone());
        t.block = block;
        let content = el("content", NS_JINGLE)
            .attr(xml_ncname!("creator").into(), t.creator.as_str())
            .attr(xml_ncname!("name").into(), t.content.as_str())
            .append(ibb_transport(&ibb_sid, block));
        let accept = jingle_el("transport-accept", &sid).append(content).build();
        self.iq_to(true, Some(peer), Pending::JingleOther, accept)
            .await;
    }

    /// Wynik zadania SOCKS5.
    pub(super) async fn jingle_io(&mut self, io: Io) {
        match io {
            Io::Used { transfer, cid } => {
                let Some(t) = self.jingle.map.get_mut(&transfer) else {
                    return;
                };
                t.stage = Stage::Open;
                let (peer, sid) = (t.peer.clone(), t.sid.clone());
                let content = el("content", NS_JINGLE)
                    .attr(xml_ncname!("creator").into(), t.creator.as_str())
                    .attr(xml_ncname!("name").into(), t.content.as_str())
                    .append(
                        el("transport", NS_S5B)
                            .attr(
                                xml_ncname!("sid").into(),
                                t.s5b.as_ref().map(|s| s.sid.as_str()).unwrap_or_default(),
                            )
                            .append(
                                el("candidate-used", NS_S5B)
                                    .attr(xml_ncname!("cid").into(), cid.as_str()),
                            ),
                    );
                let info = jingle_el("transport-info", &sid).append(content).build();
                self.iq_to(true, Some(peer), Pending::JingleOther, info)
                    .await;
            }
            Io::Failed { transfer } => {
                let Some(t) = self.jingle.map.get(&transfer) else {
                    return;
                };
                let (peer, sid) = (t.peer.clone(), t.sid.clone());
                let content = el("content", NS_JINGLE)
                    .attr(xml_ncname!("creator").into(), t.creator.as_str())
                    .attr(xml_ncname!("name").into(), t.content.as_str())
                    .append(
                        el("transport", NS_S5B)
                            .attr(
                                xml_ncname!("sid").into(),
                                t.s5b.as_ref().map(|s| s.sid.as_str()).unwrap_or_default(),
                            )
                            .append(el("candidate-error", NS_S5B)),
                    );
                let info = jingle_el("transport-info", &sid).append(content).build();
                self.iq_to(true, Some(peer), Pending::JingleOther, info)
                    .await;
            }
            Io::Data { transfer, data } => {
                if self.received(transfer, &data).is_err() {
                    self.fail_in(transfer, "Rozmówca wysłał więcej danych niż zapowiedział")
                        .await;
                } else if self
                    .jingle
                    .map
                    .get(&transfer)
                    .is_some_and(|t| t.size > 0 && t.done == t.size)
                {
                    self.complete_in(transfer).await;
                }
            }
            Io::Eof { transfer } => {
                let Some(t) = self.jingle.map.get(&transfer) else {
                    return;
                };
                if t.size == 0 && t.done > 0 {
                    self.complete_in(transfer).await;
                } else if t.stage == Stage::Open {
                    self.fail_in(transfer, "Połączenie z rozmówcą zostało przerwane")
                        .await;
                }
            }
        }
    }

    /// Bajty odebranego pliku (IBB albo SOCKS5) – do aplikacji; `Err` – ponad zapowiedź.
    fn received(&mut self, transfer: u32, data: &[u8]) -> Result<(), ()> {
        let Some(t) = self.jingle.map.get_mut(&transfer) else {
            return Ok(());
        };
        let total = t.done + data.len() as u64;
        if (t.size > 0 && total > t.size) || total > MAX_FILE {
            return Err(());
        }
        t.done = total;
        if let Some(d) = t.digest.as_mut() {
            d.update(data);
        }
        self.emit(Event::FileData {
            transfer,
            data: data.to_vec(),
        });
        Ok(())
    }

    /// Koniec odbioru: skrót zgodny – sukces.
    fn finish_in(&mut self, transfer: u32) {
        let Some(t) = self.jingle.map.get_mut(&transfer) else {
            return;
        };
        let ok = match (t.hash.take(), t.digest.take()) {
            (Some((_, want)), Some(d)) => d.finish().as_ref() == want.as_slice(),
            _ => true,
        };
        let result = if ok {
            Ok(())
        } else {
            Err("Plik dotarł uszkodzony (niezgodny skrót)".into())
        };
        self.file_end(transfer, result);
    }

    /// Cały plik odebrany: koniec transferu i – w Jingle – zakończenie sesji z sukcesem.
    async fn complete_in(&mut self, transfer: u32) {
        let Some(t) = self.jingle.map.get(&transfer) else {
            return;
        };
        let (kind, sid, peer) = (t.kind, t.sid.clone(), t.peer.clone());
        self.finish_in(transfer);
        if kind == Kind::Jingle {
            let term = jingle_el("session-terminate", &sid)
                .append(reason_el("success"))
                .build();
            self.iq_to(true, Some(peer), Pending::JingleOther, term)
                .await;
        }
    }

    async fn fail_in(&mut self, transfer: u32, reason: &str) {
        if let Some(t) = self.jingle.map.get(&transfer)
            && t.kind == Kind::Jingle
        {
            let term = jingle_el("session-terminate", &t.sid)
                .append(reason_el("failed-transport"))
                .build();
            let peer = t.peer.clone();
            self.iq_to(true, Some(peer), Pending::JingleOther, term)
                .await;
        }
        self.file_end(transfer, Err(reason.to_owned()));
    }

    async fn ibb_open_in(&mut self, from: Jid, id: String, open: &Element) {
        let sid = ident(open.attr("sid"));
        let block = open.attr("block-size").and_then(|b| b.parse::<u16>().ok());
        let found = sid.as_ref().and_then(|sid| {
            self.find(&from, |t| {
                !t.outgoing && t.stage == Stage::Accepted && t.ibb_sid.as_ref() == Some(sid)
            })
        });
        match (found, block.filter(|b| *b > 0)) {
            (Some(n), Some(b)) => {
                if let Some(t) = self.jingle.map.get_mut(&n) {
                    t.stage = Stage::Open;
                    t.block = b;
                }
                self.ack(from, id).await;
            }
            (Some(_), None) => self.iq_error(from, id, DefinedCondition::BadRequest).await,
            (None, _) => {
                self.iq_error(from, id, DefinedCondition::NotAcceptable)
                    .await
            }
        }
    }

    async fn ibb_data_in(&mut self, from: Jid, id: String, data: &Element) {
        let sid = ident(data.attr("sid"));
        let seq = data.attr("seq").and_then(|s| s.parse::<u16>().ok());
        let found = sid.as_ref().and_then(|sid| {
            self.find(&from, |t| {
                !t.outgoing && t.stage == Stage::Open && t.ibb_sid.as_ref() == Some(sid)
            })
        });
        let Some(n) = found else {
            return self
                .iq_error(from, id, DefinedCondition::ItemNotFound)
                .await;
        };
        let text: String = data.text().chars().filter(|c| !c.is_whitespace()).collect();
        let bytes = base64::engine::general_purpose::STANDARD.decode(text.as_bytes());
        let t = &self.jingle.map[&n];
        let ok_seq = seq == Some(t.seq);
        match bytes {
            Ok(b) if ok_seq && b.len() <= t.block as usize => {
                if let Some(t) = self.jingle.map.get_mut(&n) {
                    t.seq = t.seq.wrapping_add(1);
                }
                if self.received(n, &b).is_err() {
                    self.iq_error(from, id, DefinedCondition::NotAcceptable)
                        .await;
                    return self
                        .fail_in(n, "Rozmówca wysłał więcej danych niż zapowiedział")
                        .await;
                }
                self.ack(from, id).await;
            }
            // Zła kolejność, za duża porcja albo uszkodzone dane – zamknięcie strumienia (§2.2).
            _ => {
                self.iq_error(from, id, DefinedCondition::UnexpectedRequest)
                    .await;
                self.fail_in(n, "Rozmówca wysłał uszkodzone dane").await;
            }
        }
    }

    async fn ibb_close_in(&mut self, from: Jid, id: String, close: &Element) {
        let sid = ident(close.attr("sid"));
        let found = sid
            .as_ref()
            .and_then(|sid| self.find(&from, |t| !t.outgoing && t.ibb_sid.as_ref() == Some(sid)));
        self.ack(from.clone(), id).await;
        let Some(n) = found else { return };
        let t = &self.jingle.map[&n];
        let complete = (t.size == 0 && t.done > 0) || (t.size > 0 && t.done == t.size);
        if complete {
            self.complete_in(n).await;
        } else {
            self.fail_in(n, "Rozmówca przerwał przesyłanie").await;
        }
    }

    // ------------------------------------------------------------ wysyłanie

    /// Oferta pliku do rozmówcy (Jingle, transport IBB).
    pub(super) async fn file_send(
        &mut self,
        transfer: u32,
        to: &str,
        name: &str,
        size: u64,
        media_type: Option<String>,
    ) {
        let fail = |s: &Self, e: &str| {
            s.emit(Event::FileEnd {
                transfer,
                result: Err(e.to_owned()),
            })
        };
        if !self.online {
            return fail(self, "Brak połączenia z serwerem");
        }
        if self.jingle.map.contains_key(&transfer) || self.jingle.map.len() >= MAX_TRANSFERS {
            return fail(self, "Zbyt wiele transferów naraz");
        }
        let Some(peer) = to
            .trim()
            .parse::<Jid>()
            .ok()
            .and_then(|j| self.jingle.resolve(&j))
        else {
            return fail(
                self,
                "Rozmówca jest niedostępny – bezpośrednie przesyłanie wymaga, żeby był połączony",
            );
        };
        let sid = random_id();
        let ibb_sid = random_id();
        let content_name = "plik";
        let mut file = el("file", NS_FT)
            .append(el("name", NS_FT).append(clean_text(name, 255)))
            .append(el("size", NS_FT).append(size.to_string()));
        if let Some(mt) = media_type.filter(|m| m.len() < 128 && !m.chars().any(char::is_control)) {
            file = file.append(el("media-type", NS_FT).append(mt));
        }
        let content = el("content", NS_JINGLE)
            .attr(xml_ncname!("creator").into(), "initiator")
            .attr(xml_ncname!("name").into(), content_name)
            .attr(xml_ncname!("senders").into(), "initiator")
            .append(el("description", NS_FT).append(file))
            .append(ibb_transport(&ibb_sid, BLOCK));
        let init = jingle_el("session-initiate", &sid)
            .attr(xml_ncname!("initiator").into(), self.bound.as_str())
            .append(content)
            .build();
        self.jingle.map.insert(
            transfer,
            Transfer {
                peer: peer.clone(),
                outgoing: true,
                kind: Kind::Jingle,
                stage: Stage::Offered,
                sid,
                content: content_name.into(),
                creator: "initiator".into(),
                ibb_sid: Some(ibb_sid),
                block: BLOCK,
                size,
                done: 0,
                requested: 0,
                flight: VecDeque::new(),
                seq: 0,
                si_iq: None,
                hash: None,
                digest: None,
                s5b: None,
            },
        );
        self.iq_to(true, Some(peer), Pending::JingleInit(transfer), init)
            .await;
    }

    /// `session-accept` od odbiorcy naszego pliku: otwarcie strumienia IBB.
    async fn accepted_out(&mut self, transfer: u32, j: &Element) {
        let Some(t) = self.jingle.map.get_mut(&transfer) else {
            return;
        };
        if !t.outgoing || t.stage != Stage::Offered {
            return;
        }
        let ibb = j
            .get_child("content", NS_JINGLE)
            .and_then(|c| c.get_child("transport", NS_JIBB));
        let Some(ibb) = ibb else {
            let (peer, sid) = (t.peer.clone(), t.sid.clone());
            let term = jingle_el("session-terminate", &sid)
                .append(reason_el("unsupported-transports"))
                .build();
            self.iq_to(true, Some(peer), Pending::JingleOther, term)
                .await;
            return self.file_end(
                transfer,
                Err("Rozmówca nie przyjął przesyłania przez serwer (IBB)".into()),
            );
        };
        if let Some(b) = ibb.attr("block-size").and_then(|b| b.parse::<u16>().ok()) {
            t.block = t.block.min(b.max(1));
        }
        t.stage = Stage::Accepted;
        let open = el("open", NS_IBB)
            .attr(xml_ncname!("block-size").into(), t.block.to_string())
            .attr(
                xml_ncname!("sid").into(),
                t.ibb_sid.clone().unwrap_or_default(),
            )
            .attr(xml_ncname!("stanza").into(), "iq")
            .build();
        let peer = t.peer.clone();
        self.iq_to(true, Some(peer), Pending::IbbOpen(transfer), open)
            .await;
    }

    /// Prośby o kolejne porcje, aż okno się zapełni.
    fn pump(&mut self) {
        let mut asks = Vec::new();
        for (n, t) in self.jingle.map.iter_mut() {
            if !t.outgoing || t.stage != Stage::Open {
                continue;
            }
            while t.flight.len() < WINDOW && t.requested < t.size {
                let len = (t.size - t.requested).min(t.block as u64) as usize;
                asks.push((*n, t.requested, len));
                t.requested += len as u64;
                t.flight.push_back(len);
            }
        }
        for (transfer, offset, max) in asks {
            self.emit(Event::FileNext {
                transfer,
                offset,
                max,
            });
        }
    }

    /// Porcja pliku od aplikacji – w strumień IBB.
    pub(super) async fn file_chunk(&mut self, transfer: u32, data: Vec<u8>) {
        let Some(t) = self.jingle.map.get_mut(&transfer) else {
            return;
        };
        if !t.outgoing || t.stage != Stage::Open {
            return;
        }
        if data.is_empty() || data.len() > t.block as usize {
            return self.file_cancel_with(transfer, "Błąd odczytu pliku").await;
        }
        let seq = t.seq;
        t.seq = t.seq.wrapping_add(1);
        let payload = el("data", NS_IBB)
            .attr(xml_ncname!("seq").into(), seq.to_string())
            .attr(
                xml_ncname!("sid").into(),
                t.ibb_sid.clone().unwrap_or_default(),
            )
            .append(base64::engine::general_purpose::STANDARD.encode(&data))
            .build();
        let peer = t.peer.clone();
        self.iq_to(true, Some(peer), Pending::IbbData(transfer), payload)
            .await;
    }

    async fn file_cancel_with(&mut self, transfer: u32, reason: &str) {
        if let Some(t) = self.jingle.map.get(&transfer) {
            let term = jingle_el("session-terminate", &t.sid)
                .append(reason_el("failed-application"))
                .build();
            let peer = t.peer.clone();
            self.iq_to(true, Some(peer), Pending::JingleOther, term)
                .await;
        }
        self.file_end(transfer, Err(reason.to_owned()));
    }

    /// Odpowiedź na nasze zapytania Jingle/IBB.
    pub(super) async fn jingle_result(&mut self, kind: Pending) {
        match kind {
            Pending::IbbOpen(n) => {
                if let Some(t) = self.jingle.map.get_mut(&n) {
                    t.stage = Stage::Open;
                    if t.size == 0 {
                        return self.close_out(n).await;
                    }
                }
                self.pump();
            }
            Pending::IbbData(n) => {
                let Some(t) = self.jingle.map.get_mut(&n) else {
                    return;
                };
                if let Some(len) = t.flight.pop_front() {
                    t.done += len as u64;
                }
                if t.done >= t.size && t.flight.is_empty() {
                    return self.close_out(n).await;
                }
                self.pump();
            }
            Pending::IbbClose(n) => {
                let Some(t) = self.jingle.map.get(&n) else {
                    return;
                };
                let term = jingle_el("session-terminate", &t.sid)
                    .append(reason_el("success"))
                    .build();
                let peer = t.peer.clone();
                self.file_end(n, Ok(()));
                self.iq_to(true, Some(peer), Pending::JingleOther, term)
                    .await;
            }
            _ => {}
        }
    }

    async fn close_out(&mut self, transfer: u32) {
        let Some(t) = self.jingle.map.get_mut(&transfer) else {
            return;
        };
        t.stage = Stage::Closing;
        let close = el("close", NS_IBB)
            .attr(
                xml_ncname!("sid").into(),
                t.ibb_sid.clone().unwrap_or_default(),
            )
            .build();
        let peer = t.peer.clone();
        self.iq_to(true, Some(peer), Pending::IbbClose(transfer), close)
            .await;
    }

    /// Błąd odpowiedzi na nasze zapytania Jingle/IBB.
    pub(super) fn jingle_error(&mut self, kind: Pending, error: &StanzaError) {
        let n = match kind {
            Pending::JingleInit(n) | Pending::IbbOpen(n) | Pending::IbbData(n) => n,
            Pending::IbbClose(n) => return self.file_end(n, Ok(())),
            _ => return,
        };
        let text = match error.defined_condition {
            DefinedCondition::ServiceUnavailable | DefinedCondition::FeatureNotImplemented => {
                "Rozmówca nie obsługuje bezpośredniego przesyłania plików"
            }
            DefinedCondition::RecipientUnavailable | DefinedCondition::ItemNotFound => {
                "Rozmówca jest niedostępny"
            }
            _ => "Rozmówca przerwał przesyłanie",
        };
        self.file_end(n, Err(text.into()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dstaddr_matches_xep_example() {
        // Adresy z przykładów XEP-0260; wartość policzona niezależnie (`sha1sum`).
        assert_eq!(
            dstaddr(
                "vj3hs98y",
                "romeo@montague.example/dr4hcr0st3lup4c",
                "juliet@capulet.example/balcony"
            ),
            "4c2ebc3ebfb489ed2e6f221be7af8a1e48a987b7"
        );
    }

    #[test]
    fn offer_parsing_limits() {
        let xml = r#"<jingle xmlns='urn:xmpp:jingle:1' action='session-initiate' sid='s1'>
          <content creator='initiator' name='a-file-offer' senders='initiator'>
            <description xmlns='urn:xmpp:jingle:apps:file-transfer:5'>
              <file><name>test.txt</name><size>6144</size>
                <hash xmlns='urn:xmpp:hashes:2' algo='sha-256'>47DEQpj8HBSa+/TImW+5JCeuQeRkm5NMpJWZG3hSuFU=</hash>
              </file>
            </description>
            <transport xmlns='urn:xmpp:jingle:transports:s5b:1' sid='vj3hs98y' mode='tcp'>
              <candidate cid='c1' host='192.0.2.1' jid='a@b/c' port='5086' priority='8257636' type='direct'/>
              <candidate cid='c2' host='proxy.example' jid='proxy.example' port='0' priority='1'/>
            </transport>
          </content></jingle>"#;
        let el: Element = xml.parse().unwrap();
        let o = parse_jingle_offer(&el).unwrap();
        assert_eq!(o.name, "test.txt");
        assert_eq!(o.size, 6144);
        assert_eq!(o.hash.as_ref().unwrap().1.len(), 32);
        let (sid, c) = o.s5b.unwrap();
        assert_eq!(sid, "vj3hs98y");
        assert_eq!(c.len(), 1, "port 0 odrzucony");
        assert!(o.ibb.is_none());
        // Bez transportu – nie oferta.
        let bare: Element = "<jingle xmlns='urn:xmpp:jingle:1' action='session-initiate' sid='s'><content creator='initiator' name='x'><description xmlns='urn:xmpp:jingle:apps:file-transfer:5'><file/></description></content></jingle>".parse().unwrap();
        assert!(parse_jingle_offer(&bare).is_none());
    }

    #[test]
    fn si_offer_needs_ibb() {
        let si = |methods: &str| -> Element {
            format!("<si xmlns='http://jabber.org/protocol/si' id='a0' profile='http://jabber.org/protocol/si/profile/file-transfer'>
              <file xmlns='http://jabber.org/protocol/si/profile/file-transfer' name='x.png' size='10'/>
              <feature xmlns='http://jabber.org/protocol/feature-neg'><x xmlns='jabber:x:data' type='form'>
              <field var='stream-method' type='list-single'>{methods}</field></x></feature></si>").parse().unwrap()
        };
        let o = parse_si_offer(&si("<option><value>http://jabber.org/protocol/bytestreams</value></option><option><value>http://jabber.org/protocol/ibb</value></option>")).unwrap();
        assert_eq!((o.name.as_str(), o.size), ("x.png", 10));
        assert_eq!(o.ibb.unwrap().0, "a0");
        assert!(
            parse_si_offer(&si(
                "<option><value>http://jabber.org/protocol/bytestreams</value></option>"
            ))
            .is_none()
        );
    }
}
