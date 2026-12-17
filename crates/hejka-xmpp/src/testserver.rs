//! Mały serwer XMPP do testów i pokazów: bez TLS, tylko na 127.0.0.1. Nie jest serwerem do
//! użytku publicznego.
//!
//! Obsługuje to, czego potrzebuje klient Hejka IM: SASL PLAIN, wiązanie zasobu, pobieranie listy
//! kontaktów, ping, rozsyłanie obecności (lista traktowana jako wzajemna), stan autoryzacji na
//! listach (RFC 6121 §3) i przekazywanie wiadomości. [`TestServer::inject`] wysyła klientowi dowolny element – do testów granicy danych.

use std::collections::HashMap;
use std::io;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use futures::{SinkExt, StreamExt};
use tokio::io::BufStream;
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::mpsc;
use tokio::task::AbortHandle;
use tokio_xmpp::jid::{BareJid, FullJid, Jid};
use tokio_xmpp::minidom::Element;
use tokio_xmpp::minidom::rxml::xml_ncname;
use tokio_xmpp::parsers::bind::{BindFeature, BindQuery, BindResponse};
use tokio_xmpp::parsers::blocking::{Block, BlocklistResult, Unblock};
use tokio_xmpp::parsers::carbons::{Received, Sent};
use tokio_xmpp::parsers::csi;
use tokio_xmpp::parsers::forwarding::Forwarded;
use tokio_xmpp::parsers::iq::Iq;
use tokio_xmpp::parsers::message::{Message, MessageType};
use tokio_xmpp::parsers::ns;
use tokio_xmpp::parsers::presence::{Presence, Type as PresenceType};
use tokio_xmpp::parsers::roster::{Ask, Group, Item, Roster, Subscription};
use tokio_xmpp::parsers::sasl::Auth;
use tokio_xmpp::parsers::sm;
use tokio_xmpp::parsers::stanza_error::{DefinedCondition, ErrorType, StanzaError};
use tokio_xmpp::parsers::stream_features::StreamFeatures;
use tokio_xmpp::xmlstream::{ReadError, StreamHeader, Timeouts, XmlStream, accept_stream};

mod bookmarks;
mod files;
mod mam;
mod muc;
mod push;
mod register;
mod scram;
mod services;

pub use register::CAPTCHA_ANSWER;

pub use files::UPLOAD_MAX;

type Stream = XmlStream<BufStream<TcpStream>, Element>;

#[derive(Default)]
struct Shared {
    domain: String,
    users: HashMap<String, String>,
    rosters: HashMap<String, Vec<Item>>,
    /// Wizytówki (vcard-temp) według adresu bez zasobu.
    vcards: HashMap<String, Element>,
    /// Listy zablokowanych (XEP-0191) według nazwy użytkownika.
    blocked: HashMap<String, Vec<Jid>>,
    sessions: HashMap<FullJid, SessionInfo>,
    /// Pokoje rozmów usługi `muc.<domena>`.
    rooms: HashMap<BareJid, muc::Room>,
    /// Rejestracje w usługach (transportach) według nazwy użytkownika.
    registrations: HashMap<String, Vec<String>>,
    /// Rejestracja konta i bramki GG wymaga przepisania obrazka (XEP-0158).
    captcha: bool,
    /// Komenda Ad-Hoc „wiadomość dnia”: treść i licznik sesji.
    motd: String,
    next_command: u64,
    /// Węzły PEP (awatary).
    pep: files::Pep,
    /// Pliki przyjęte przez serwer HTTP usługi wysyłania.
    uploads: files::Uploads,
    /// Adres serwera HTTP usługi wysyłania.
    http_base: String,
    upload_seq: u64,
    tasks: Vec<AbortHandle>,
    /// Sesje zerwane z włączonym Stream Management, czekające na wznowienie (XEP-0198).
    detached: HashMap<String, Detached>,
    /// Związanie zajętego zasobu wyrzuca poprzednie połączenie błędem `conflict` (jak prawdziwe
    /// serwery); domyślnie – nowy zasób z przyrostkiem.
    replace_resource: bool,
    next_sm: u64,
    /// Archiwa wiadomości (XEP-0313) według nazwy użytkownika: identyfikator, czas, wiadomość.
    archives: HashMap<String, Vec<(String, i64, Message)>>,
    next_archive: u64,
    /// Zakładki pokojów (XEP-0402, XEP-0048).
    bookmarks: bookmarks::Store,
    /// Wersje list kontaktów (XEP-0237) i liczba wysłanych pełnych list.
    roster_vers: HashMap<String, u64>,
    roster_full: u64,
    /// Logowanie tylko przez PLAIN (bez SCRAM) – test zapasowej drogi klienta.
    plain_only: bool,
    /// Udane logowania: użytkownik i mechanizm SASL.
    logins: Vec<(String, String)>,
    /// Powiadomienia push (XEP-0357): włączone bramki według nazwy użytkownika i wysłane
    /// powiadomienia (użytkownik, węzeł).
    push: HashMap<String, Vec<push::Registration>>,
    pushes: Vec<(String, String)>,
}

/// Sesja czekająca na wznowienie.
struct Detached {
    me: FullJid,
    rx: mpsc::UnboundedReceiver<Element>,
    sm: Sm,
}

/// Stan Stream Management jednego połączenia (XEP-0198).
#[derive(Default)]
struct Sm {
    id: String,
    /// Strofy odebrane od klienta.
    inbound: u32,
    /// Strofy wysłane, a niepotwierdzone, i licznik potwierdzonych.
    unacked: std::collections::VecDeque<Element>,
    acked: u32,
}

impl Sm {
    fn ack(&mut self, h: u32) {
        let n = h.wrapping_sub(self.acked) as usize;
        for _ in 0..n.min(self.unacked.len()) {
            self.unacked.pop_front();
        }
        self.acked = h;
    }
}

/// Polecenie testu dla połączenia.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Fault {
    /// Zerwanie TCP; `keep` – sesja czeka na wznowienie (jeśli włączono Stream Management).
    Cut { keep: bool },
    /// Połączenie milknie (bez odczytu i zapisu), aż klient sam je zerwie.
    Freeze,
}

struct SessionInfo {
    tx: mpsc::UnboundedSender<Element>,
    /// Polecenia testu: zerwanie, zamrożenie.
    fault: mpsc::UnboundedSender<Fault>,
    /// Stan klienta (XEP-0352): `true` – w tle.
    inactive: bool,
    /// Ostatnia obecność „dostępny” (z adresem nadawcy), gdy sesja jest dostępna.
    presence: Option<Presence>,
    /// Sesja włączyła kopie wiadomości (XEP-0280).
    carbons: bool,
}

/// Uruchomiony serwer. Zatrzymuje się przy usunięciu obiektu.
pub struct TestServer {
    addr: SocketAddr,
    shared: Arc<Mutex<Shared>>,
}

fn lock(shared: &Mutex<Shared>) -> MutexGuard<'_, Shared> {
    shared.lock().unwrap_or_else(|p| p.into_inner())
}

impl TestServer {
    /// Uruchamia serwer na wolnym porcie 127.0.0.1.
    pub async fn start(domain: &str) -> io::Result<Self> {
        Self::start_on(SocketAddr::from(([127, 0, 0, 1], 0)), domain).await
    }

    /// Uruchamia serwer na podanym adresie (musi być lokalny).
    pub async fn start_on(addr: SocketAddr, domain: &str) -> io::Result<Self> {
        if !addr.ip().is_loopback() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "tylko adres lokalny",
            ));
        }
        let listener = TcpListener::bind(addr).await?;
        let addr = listener.local_addr()?;
        let shared = Arc::new(Mutex::new(Shared {
            domain: domain.to_owned(),
            ..Default::default()
        }));
        let uploads = files::Uploads::default();
        let (http_base, http_task) = files::start_http(uploads.clone()).await?;
        {
            let mut st = lock(&shared);
            st.uploads = uploads;
            st.http_base = http_base;
            st.tasks.push(http_task);
        }
        let accept_shared = shared.clone();
        let task = tokio::spawn(async move {
            while let Ok((tcp, _)) = listener.accept().await {
                let conn_shared = accept_shared.clone();
                let handle = tokio::spawn(async move {
                    let _ = serve(tcp, conn_shared).await;
                });
                let mut st = lock(&accept_shared);
                st.tasks.retain(|t| !t.is_finished());
                st.tasks.push(handle.abort_handle());
            }
        });
        lock(&shared).tasks.push(task.abort_handle());
        Ok(Self { addr, shared })
    }

    pub fn addr(&self) -> SocketAddr {
        self.addr
    }

    pub fn domain(&self) -> String {
        lock(&self.shared).domain.clone()
    }

    /// Dodaje konto `nazwa` z hasłem.
    pub fn add_user(&self, local: &str, password: &str) {
        lock(&self.shared)
            .users
            .insert(local.to_owned(), password.to_owned());
    }

    /// Dodaje kontakt do listy konta `local` (subskrypcja obustronna).
    pub fn add_contact(&self, local: &str, jid: &str, name: Option<&str>, groups: &[&str]) {
        let Ok(jid) = jid.parse::<BareJid>() else {
            return;
        };
        let item = Item {
            jid,
            name: name.map(str::to_owned),
            subscription: Subscription::Both,
            ask: Default::default(),
            groups: groups.iter().map(|g| Group((*g).to_owned())).collect(),
            approved: None,
        };
        let mut st = lock(&self.shared);
        st.rosters.entry(local.to_owned()).or_default().push(item);
        *st.roster_vers.entry(local.to_owned()).or_default() += 1;
    }

    /// Ile razy serwer wysłał pełną listę kontaktów (wersjonowanie, XEP-0237).
    pub fn roster_full_sends(&self) -> u64 {
        lock(&self.shared).roster_full
    }

    /// Stały pokój `node@muc.<domena>` o nazwie `name` (bez właściciela).
    pub fn add_room(&self, node: &str, name: &str) {
        muc::add_room(&mut lock(&self.shared), node, name);
    }

    /// Pokój `node` po cichu zapomina uczestników konta `local` (bez obecności „wyszedł”).
    pub fn forget_occupants(&self, node: &str, local: &str) -> usize {
        muc::forget_occupants(&mut lock(&self.shared), node, local)
    }

    /// Liczba uczestników pokoju `node`.
    pub fn occupants(&self, node: &str) -> usize {
        let st = lock(&self.shared);
        format!("{node}@muc.{}", st.domain)
            .parse::<BareJid>()
            .ok()
            .and_then(|r| st.rooms.get(&r).map(|r| r.occupants()))
            .unwrap_or(0)
    }

    /// Dopisuje wiadomość do archiwum konta `owner` (jak wysłaną z innego urządzenia, gdy
    /// program był wyłączony); `time` – sekundy od 1970. Zwraca identyfikator archiwum.
    pub fn archive(&self, owner: &str, from: &str, to: &str, body: &str, time: i64) -> String {
        mam::add(&mut lock(&self.shared), owner, from, to, body, time)
    }

    /// Rejestracja nowego konta i w bramce GG z obrazkiem do przepisania (odpowiedź
    /// [`CAPTCHA_ANSWER`]).
    pub fn require_captcha(&self, on: bool) {
        lock(&self.shared).captcha = on;
    }

    /// Czy konto `local` istnieje (np. po rejestracji).
    pub fn has_user(&self, local: &str) -> bool {
        lock(&self.shared).users.contains_key(local)
    }

    /// Serwer bez zakładek XEP-0402 (tylko XEP-0048 w prywatnym schowku).
    pub fn disable_bookmarks2(&self) {
        lock(&self.shared).bookmarks.no_pep = true;
    }

    /// Adresy pokojów w zakładkach konta `local`.
    pub fn bookmarks(&self, local: &str) -> Vec<String> {
        lock(&self.shared).bookmarks.rooms(local)
    }

    /// Zakładka zapisana z innego urządzenia (XEP-0402) – z powiadomieniem sesji konta.
    pub fn add_bookmark(&self, local: &str, room: &str, name: &str, autojoin: bool) {
        let c = bookmarks::conference(name, autojoin);
        bookmarks::publish(&mut lock(&self.shared), local, room, c);
    }

    /// Wysyła element do wszystkich sesji konta `local`. Zwraca liczbę sesji.
    pub fn inject(&self, local: &str, element: Element) -> usize {
        let st = lock(&self.shared);
        let mut n = 0;
        for (jid, s) in &st.sessions {
            if jid.node().is_some_and(|l| l.as_str() == local) && s.tx.send(element.clone()).is_ok()
            {
                n += 1;
            }
        }
        n
    }

    /// Pliki przyjęte przez usługę wysyłania (ścieżka adresu → treść) – do testów.
    pub fn uploaded(&self) -> Vec<(String, Vec<u8>)> {
        let st = lock(&self.shared);
        let files = st.uploads.lock().unwrap_or_else(|e| e.into_inner());
        files.iter().map(|(k, v)| (k.clone(), v.clone())).collect()
    }

    /// Mechanizmy SASL udanych logowań konta `local`, po kolei.
    pub fn login_mechanisms(&self, local: &str) -> Vec<String> {
        lock(&self.shared)
            .logins
            .iter()
            .filter(|(l, _)| l == local)
            .map(|(_, m)| m.clone())
            .collect()
    }

    /// Logowanie tylko przez PLAIN (serwer nie ogłasza SCRAM).
    pub fn set_plain_only(&self, on: bool) {
        lock(&self.shared).plain_only = on;
    }

    /// Powiadomienia push (XEP-0357) wysłane dla konta `local` – węzły bramek po kolei.
    pub fn pushes(&self, local: &str) -> Vec<String> {
        lock(&self.shared)
            .pushes
            .iter()
            .filter(|(l, _)| l == local)
            .map(|(_, n)| n.clone())
            .collect()
    }

    /// Adres bazowy serwera HTTP serwera testowego (adresy UnifiedPush bramki `push.<domena>`
    /// w testach: `<adres>/up/…`; odebrane – w [`Self::uploaded`] pod kluczem `POST /up/…`).
    pub fn http_base(&self) -> String {
        lock(&self.shared).http_base.clone()
    }

    /// Zrywa połączenia konta `local` (jak utrata sieci w telefonie). `keep` – sesje z Stream
    /// Management czekają na wznowienie; inaczej serwer od razu je kończy. Zwraca liczbę połączeń.
    pub fn cut(&self, local: &str, keep: bool) -> usize {
        self.fault(local, Fault::Cut { keep })
    }

    /// Połączenia konta `local` milkną (serwer nie czyta i nie pisze) – do sprawdzania pingu.
    pub fn freeze(&self, local: &str) -> usize {
        self.fault(local, Fault::Freeze)
    }

    fn fault(&self, local: &str, f: Fault) -> usize {
        let st = lock(&self.shared);
        st.sessions
            .iter()
            .filter(|(j, s)| {
                j.node().is_some_and(|l| l.as_str() == local) && s.fault.send(f).is_ok()
            })
            .count()
    }

    /// Związanie zajętego zasobu wyrzuca poprzednie połączenie (`conflict`).
    pub fn set_replace_resource(&self, on: bool) {
        lock(&self.shared).replace_resource = on;
    }

    /// Stan CSI (XEP-0352) połączeń konta `local`: `true` – w tle.
    pub fn inactive(&self, local: &str) -> Vec<bool> {
        lock(&self.shared)
            .sessions
            .iter()
            .filter(|(j, _)| j.node().is_some_and(|l| l.as_str() == local))
            .map(|(_, s)| s.inactive)
            .collect()
    }

    /// Liczba zalogowanych sesji konta `local`.
    pub fn sessions_of(&self, local: &str) -> usize {
        lock(&self.shared)
            .sessions
            .keys()
            .filter(|j| j.node().is_some_and(|l| l.as_str() == local))
            .count()
    }
}

impl Drop for TestServer {
    fn drop(&mut self) {
        for t in lock(&self.shared).tasks.drain(..) {
            t.abort();
        }
    }
}

fn header(domain: &str, id: &str) -> StreamHeader<'static> {
    StreamHeader {
        from: Some(domain.to_owned().into()),
        to: None,
        id: Some(id.to_owned().into()),
    }
}

/// Czas bez danych, po którym serwer kończy połączenie (testy są krótkie).
const IDLE: Duration = Duration::from_secs(3600);

async fn next_element(s: &mut Stream) -> Option<Element> {
    loop {
        match s.next().await? {
            Ok(el) => return Some(el),
            Err(ReadError::SoftTimeout) => continue,
            Err(_) => return None,
        }
    }
}

async fn serve(tcp: TcpStream, shared: Arc<Mutex<Shared>>) -> io::Result<()> {
    let domain = lock(&shared).domain.clone();
    let timeouts = Timeouts {
        read_timeout: IDLE,
        response_timeout: IDLE,
    };

    // Logowanie SASL PLAIN.
    let s = accept_stream(BufStream::new(tcp), ns::JABBER_CLIENT, timeouts).await?;
    let s = s.send_header(header(&domain, "s1")).await?;
    let mut features = StreamFeatures::default();
    features.sasl_mechanisms.insert("PLAIN".to_owned());
    if !lock(&shared).plain_only {
        features.sasl_mechanisms.insert("SCRAM-SHA-1".to_owned());
        features.sasl_mechanisms.insert("SCRAM-SHA-256".to_owned());
    }
    features
        .others
        .push(Element::builder("register", "http://jabber.org/features/iq-register").build());
    let mut s: Stream = s.send_features(&features).await?;
    let local = loop {
        let Some(el) = next_element(&mut s).await else {
            return Ok(());
        };
        // Rejestracja nowego konta przed logowaniem (XEP-0077 §3.1).
        if el.is("iq", ns::JABBER_CLIENT) {
            if let Some(reply) = register_before_login(&shared, &el) {
                s.send(&reply).await?;
            }
            continue;
        }
        if !el.is("auth", ns::SASL) {
            continue;
        }
        let name = el.attr("mechanism").unwrap_or_default().to_owned();
        let ok = match Auth::try_from(el) {
            Ok(a) if name == "PLAIN" => check_plain(&shared, &a.data).map(|l| (l, Vec::new())),
            Ok(a) if !lock(&shared).plain_only => {
                let users = scram::Users(lock(&shared).users.clone());
                match scram::mechanism(&name, users) {
                    Some(mut m) => scram_exchange(&mut s, m.as_mut(), &a.data).await?,
                    None => None,
                }
            }
            _ => None,
        };
        match ok {
            Some((l, data)) => break (l, data, name),
            None => {
                let failure = Element::builder("failure", ns::SASL)
                    .append(Element::builder("not-authorized", ns::SASL).build())
                    .build();
                s.send(&failure).await?;
                return Ok(());
            }
        }
    };
    let (local, success_data, mechanism) = local;
    lock(&shared).logins.push((local.clone(), mechanism));
    let success = Element::from(tokio_xmpp::parsers::sasl::Success { data: success_data });
    let s = s.accept_reset(&success).await?;
    let s = s.send_header(header(&domain, "s2")).await?;
    let mut features = StreamFeatures {
        bind: Some(BindFeature { required: true }),
        stream_management: Some(sm::StreamManagement { optional: false }),
        ..Default::default()
    };
    features.others.push(Element::from(csi::Feature));
    features
        .others
        .push(Element::builder("ver", "urn:xmpp:features:rosterver").build());
    let mut s: Stream = s.send_features(&features).await?;

    // Wiązanie zasobu albo wznowienie sesji (XEP-0198).
    let (me, mut rx, mut sm, fault_rx) = loop {
        let Some(el) = next_element(&mut s).await else {
            return Ok(());
        };
        if el.is("resume", ns::SM) {
            let Ok(resume) = sm::Resume::try_from(el) else {
                continue;
            };
            let found = lock(&shared).detached.remove(&resume.previd.0);
            let Some(Detached { me, rx, mut sm }) = found else {
                let failed = sm::Failed {
                    h: None,
                    error: Some(DefinedCondition::ItemNotFound),
                };
                s.send(&Element::from(failed)).await?;
                continue;
            };
            sm.ack(resume.h);
            let resumed = sm::Resumed {
                h: sm.inbound,
                previd: resume.previd,
            };
            s.send(&Element::from(resumed)).await?;
            for el in sm.unacked.clone() {
                s.send(&el).await?;
            }
            let (fault, fault_rx) = mpsc::unbounded_channel();
            if let Some(info) = lock(&shared).sessions.get_mut(&me) {
                info.fault = fault;
            }
            break (me, rx, Some(sm), fault_rx);
        }
        let Ok(Iq::Set { id, payload, .. }) = Iq::try_from(el) else {
            continue;
        };
        let Ok(query) = BindQuery::try_from(payload) else {
            continue;
        };
        let full = bind(&shared, &domain, &local, query.resource.as_deref());
        let Some(full) = full else { return Ok(()) };
        let reply = Iq::from_result(id, Some(BindResponse { jid: full.clone() }));
        s.send(&Element::from(reply)).await?;
        let (tx, rx) = mpsc::unbounded_channel();
        let (fault, fault_rx) = mpsc::unbounded_channel();
        lock(&shared).sessions.insert(
            full.clone(),
            SessionInfo {
                tx,
                fault,
                inactive: false,
                presence: None,
                carbons: false,
            },
        );
        break (full, rx, None, fault_rx);
    };
    let mut fault_rx = fault_rx;

    // Strofa do klienta – przy Stream Management zapamiętana do potwierdzenia.
    async fn put(s: &mut Stream, sm: &mut Option<Sm>, el: Element) -> io::Result<()> {
        if let Some(sm) = sm
            && is_stanza(&el)
        {
            sm.unacked.push_back(el.clone());
        }
        s.send(&el).await
    }

    let mut keep = false;
    let mut replaced = false;
    let result = loop {
        tokio::select! {
            el = next_element(&mut s) => match el {
                Some(el) if el.has_ns(ns::SM) => {
                    if el.is("enable", ns::SM) && sm.is_none() {
                        let id = {
                            let mut st = lock(&shared);
                            st.next_sm += 1;
                            format!("sm{}", st.next_sm)
                        };
                        let enabled = sm::Enabled {
                            id: Some(sm::StreamId(id.clone())),
                            location: None,
                            max: None,
                            resume: true,
                        };
                        sm = Some(Sm { id, ..Default::default() });
                        if let Err(e) = s.send(&Element::from(enabled)).await {
                            break Err(e);
                        }
                    } else if el.is("r", ns::SM) && let Some(sm) = &sm {
                        if let Err(e) = s.send(&Element::from(sm::A { h: sm.inbound })).await {
                            break Err(e);
                        }
                    } else if el.is("a", ns::SM)
                        && let (Some(sm), Ok(a)) = (&mut sm, sm::A::try_from(el))
                    {
                        sm.ack(a.h);
                    }
                }
                Some(el) if el.has_ns(ns::CSI) => {
                    if let Some(info) = lock(&shared).sessions.get_mut(&me) {
                        info.inactive = el.name() == "inactive";
                    }
                }
                Some(el) => {
                    if let Some(sm) = &mut sm && is_stanza(&el) {
                        sm.inbound = sm.inbound.wrapping_add(1);
                    }
                    if let Some(reply) = handle(&shared, &me, el)
                        && let Err(e) = put(&mut s, &mut sm, reply).await
                    {
                        break Err(e);
                    }
                }
                None => break Ok(()),
            },
            Some(out) = rx.recv() => {
                // Błąd strumienia (konflikt zasobów) – wysłany i koniec połączenia.
                let fatal = out.is("error", STREAM_NS);
                if let Err(e) = put(&mut s, &mut sm, out).await {
                    break Err(e);
                }
                if fatal {
                    // Sesję już zastąpiło nowe połączenie z tym samym adresem.
                    replaced = true;
                    break Ok(());
                }
            }
            Some(f) = fault_rx.recv() => match f {
                Fault::Cut { keep: k } => {
                    keep = k && sm.is_some();
                    break Ok(());
                }
                Fault::Freeze => {
                    // Cisza do zerwania przez klienta (albo przez test); dane od klienta
                    // w tym czasie przepadają (jak w zerwanej sieci).
                    loop {
                        tokio::select! {
                            r = s.next() => if matches!(r, None | Some(Err(ReadError::HardError(_)))) {
                                break;
                            },
                            Some(Fault::Cut { .. }) = fault_rx.recv() => break,
                        }
                    }
                    break Ok(());
                }
            }
        }
    };
    if keep && let Some(sm) = sm {
        // Sesja zostaje (obecność, pokoje); strofy czekają w kolejce na wznowienie.
        let mut st = lock(&shared);
        st.detached.insert(sm.id.clone(), Detached { me, rx, sm });
        return result;
    }
    if !replaced {
        session_end(&shared, &me);
    }
    result
}

/// Wymiana SCRAM po `<auth>`: wyzwania i odpowiedzi do sukcesu (nazwa użytkownika i podpis
/// serwera) albo odmowy (`None`).
async fn scram_exchange(
    s: &mut Stream,
    m: &mut (dyn sasl::server::Mechanism + Send),
    initial: &[u8],
) -> io::Result<Option<(String, Vec<u8>)>> {
    let mut data = initial.to_vec();
    loop {
        match scram::step(m, &data) {
            Ok(Ok(done)) => return Ok(Some(done)),
            Ok(Err(challenge)) => {
                let c = tokio_xmpp::parsers::sasl::Challenge { data: challenge };
                s.send(&Element::from(c)).await?;
                let Some(el) = next_element(s).await else {
                    return Ok(None);
                };
                match tokio_xmpp::parsers::sasl::Response::try_from(el) {
                    Ok(r) => data = r.data,
                    Err(_) => return Ok(None),
                }
            }
            Err(()) => return Ok(None),
        }
    }
}

/// Koniec sesji: wyjście z pokojów, obecność „niedostępny” do kontaktów.
fn session_end(shared: &Mutex<Shared>, me: &FullJid) {
    muc::session_gone(&mut lock(shared), me);
    let was_available = lock(shared)
        .sessions
        .remove(me)
        .is_some_and(|s| s.presence.is_some());
    if was_available {
        broadcast(shared, me, Presence::new(PresenceType::Unavailable));
    }
}

/// Przestrzeń nazw elementów strumienia (`stream:error`).
const STREAM_NS: &str = "http://etherx.jabber.org/streams";

fn is_stanza(el: &Element) -> bool {
    el.ns() == ns::JABBER_CLIENT && matches!(el.name(), "iq" | "message" | "presence")
}

/// `\0nazwa\0hasło` (opcjonalny authzid przed pierwszym zerem).
/// Zapytanie rejestracji przed logowaniem: formularz albo założenie konta.
fn register_before_login(shared: &Mutex<Shared>, iq: &Element) -> Option<Element> {
    let id = iq.attr("id")?.to_owned();
    let query = iq.get_child("query", register::NS_REGISTER)?;
    let reply = |kind: &str| {
        Element::builder("iq", ns::JABBER_CLIENT)
            .attr(xml_ncname!("type").into(), kind)
            .attr(xml_ncname!("id").into(), id.clone())
            .build()
    };
    let mut st = lock(shared);
    match iq.attr("type") {
        Some("get") => {
            let mut r = reply("result");
            r.append_child(register::form(
                "Wybierz nazwę użytkownika i hasło.",
                "Nazwa użytkownika",
                st.captcha,
            ));
            Some(r)
        }
        Some("set") => {
            match register::new_account(query, st.captcha, |u| st.users.contains_key(u)) {
                Ok((user, password)) => {
                    st.users.insert(user, password);
                    Some(reply("result"))
                }
                Err((condition, text)) => {
                    let mut r = reply("error");
                    r.append_child(Element::from(StanzaError::new(
                        ErrorType::Modify,
                        condition,
                        "en",
                        text,
                    )));
                    Some(r)
                }
            }
        }
        _ => None,
    }
}

fn check_plain(shared: &Mutex<Shared>, data: &[u8]) -> Option<String> {
    let text = std::str::from_utf8(data).ok()?;
    let mut parts = text.split('\0');
    let (_authz, user, pass) = (parts.next()?, parts.next()?, parts.next()?);
    if parts.next().is_some() {
        return None;
    }
    let st = lock(shared);
    (st.users.get(user).map(String::as_str) == Some(pass)).then(|| user.to_owned())
}

fn bind(
    shared: &Mutex<Shared>,
    domain: &str,
    local: &str,
    wanted: Option<&str>,
) -> Option<FullJid> {
    let base = wanted
        .filter(|r| !r.is_empty())
        .unwrap_or("hejka")
        .to_owned();
    let replace = lock(shared).replace_resource;
    if replace {
        let full = format!("{local}@{domain}/{base}").parse::<FullJid>().ok()?;
        let old = {
            let mut st = lock(shared);
            st.detached.retain(|_, d| d.me != full);
            st.sessions.remove(&full)
        };
        if let Some(old) = old {
            // RFC 6120 §4.9.3.3: poprzednie połączenie dostaje błąd `conflict` (z tekstem jak
            // Prosody i ejabberd).
            let error = Element::builder("error", STREAM_NS)
                .append(Element::builder("conflict", "urn:ietf:params:xml:ns:xmpp-streams").build())
                .append(
                    Element::builder("text", "urn:ietf:params:xml:ns:xmpp-streams")
                        .append("Replaced by new connection")
                        .build(),
                )
                .build();
            let _ = old.tx.send(error);
        }
        return Some(full);
    }
    let st = lock(shared);
    for n in 0..100 {
        let res = if n == 0 {
            base.clone()
        } else {
            format!("{base}-{n}")
        };
        let full = format!("{local}@{domain}/{res}").parse::<FullJid>().ok()?;
        if !st.sessions.contains_key(&full) {
            return Some(full);
        }
    }
    None
}

fn error_reply(id: String, to: Jid, condition: DefinedCondition) -> Element {
    let error = StanzaError::new(ErrorType::Cancel, condition, "pl", "");
    Element::from(Iq::Error {
        from: None,
        to: Some(to),
        id,
        error,
        payload: None,
    })
}

/// Obsługa elementu od klienta; zwraca odpowiedź do tego klienta.
fn handle(shared: &Mutex<Shared>, me: &FullJid, el: Element) -> Option<Element> {
    if el.is("iq", ns::JABBER_CLIENT) {
        let iq = Iq::try_from(el).ok()?;
        if let Iq::Get { to: Some(to), .. } | Iq::Set { to: Some(to), .. } = &iq {
            let mut st = lock(shared);
            if muc::is_service(&st, to) {
                muc::iq(&mut st, me, iq);
                return None;
            }
        }
        if let Some(reply) = mam::iq(shared, me, &iq) {
            return reply;
        }
        if let Some(reply) = bookmarks::iq(&mut lock(shared), me, &iq) {
            return reply;
        }
        if let Some(reply) = files::iq(&mut lock(shared), me, &iq) {
            return reply;
        }
        if let Some(reply) = services::iq(&mut lock(shared), me, &iq) {
            return reply;
        }
        if let Some(reply) = push::iq(&mut lock(shared), me, &iq) {
            return reply;
        }
        return handle_iq(shared, me, iq);
    }
    if el.is("presence", ns::JABBER_CLIENT) {
        let mut p = Presence::try_from(el).ok()?;
        if let Some(to) = &p.to {
            let mut st = lock(shared);
            if muc::is_service(&st, to) {
                muc::presence(&mut st, me, p);
                return None;
            }
        }
        if let Some(to) = p.to.clone() {
            // Autoryzacje: do sesji adresata, od adresu bez zasobu. Obecność kierowana (RFC 6121
            // §4.6) – do sesji adresata, od pełnego adresu nadawcy.
            match p.type_ {
                PresenceType::Subscribe
                | PresenceType::Subscribed
                | PresenceType::Unsubscribe
                | PresenceType::Unsubscribed => {
                    p.from = Some(Jid::from(me.to_bare()));
                    if subscription(shared, &me.to_bare(), &to.to_bare(), &p.type_) {
                        deliver(shared, &to.to_bare(), Element::from(p));
                    }
                }
                PresenceType::None | PresenceType::Unavailable => {
                    p.from = Some(Jid::from(me.clone()));
                    deliver(shared, &to.to_bare(), Element::from(p));
                }
                _ => {}
            }
            return None;
        }
        p.from = Some(Jid::from(me.clone()));
        match p.type_ {
            PresenceType::None => {
                let first = {
                    let mut st = lock(shared);
                    let s = st.sessions.get_mut(me)?;
                    let first = s.presence.is_none();
                    s.presence = Some(p.clone());
                    first
                };
                broadcast(shared, me, p);
                if first {
                    send_contacts_presence(shared, me);
                }
            }
            PresenceType::Unavailable => {
                if let Some(s) = lock(shared).sessions.get_mut(me) {
                    s.presence = None;
                }
                broadcast(shared, me, p);
            }
            _ => {}
        }
        return None;
    }
    if el.is("message", ns::JABBER_CLIENT) {
        let mut m = Message::try_from(el).ok()?;
        let to = m.to.clone()?;
        {
            let mut st = lock(shared);
            if muc::is_service(&st, &to) {
                muc::message(&mut st, me, m);
                return None;
            }
        }
        m.from = Some(Jid::from(me.clone()));
        // Archiwa obu stron (XEP-0313) i `stanza-id` dla adresata (XEP-0359).
        let sid = mam::record(&mut lock(shared), &m);
        if let Some((sid, by)) = &sid {
            m.payloads
                .push(Element::from(tokio_xmpp::parsers::stanza_id::StanzaId {
                    id: sid.clone(),
                    by: Jid::from(by.clone()),
                }));
        }
        let st = lock(shared);
        // Adresat zablokował nadawcę – wiadomość przepada.
        let target = to.node().map(|n| n.as_str().to_owned()).unwrap_or_default();
        let me_bare = Jid::from(me.to_bare());
        if st
            .blocked
            .get(&target)
            .is_some_and(|l| l.contains(&me_bare) || l.iter().any(|j| j.as_str() == me.as_str()))
        {
            return None;
        }
        let chat = m.type_ == MessageType::Chat;
        for (jid, s) in &st.sessions {
            let hit = match to.try_as_full() {
                Ok(full) => jid == full,
                Err(bare) => jid.to_bare() == *bare,
            };
            if hit {
                let _ = s.tx.send(Element::from(m.clone()));
            } else if chat && s.carbons && jid != me {
                // Kopie (XEP-0280): wysłana – innym sesjom nadawcy, odebrana – innym sesjom
                // adresata (wiadomość na pełny adres). Od adresu konta bez zasobu.
                if jid.to_bare() == me.to_bare() {
                    let _ = s.tx.send(carbon(jid, true, &m));
                } else if jid.to_bare() == to.to_bare() {
                    let _ = s.tx.send(carbon(jid, false, &m));
                }
            }
        }
        drop(st);
        // Adresat bez żywego połączenia – powiadomienie push (XEP-0357).
        if !m.bodies.is_empty() && to.domain().as_str() == lock(shared).domain {
            push::notify(&mut lock(shared), &target);
        }
    }
    None
}

/// Kopia wiadomości `m` dla sesji `to` (XEP-0280): `sent` – wysłana, inaczej odebrana.
fn carbon(to: &FullJid, sent: bool, m: &Message) -> Element {
    let forwarded = Forwarded {
        delay: None,
        message: m.clone(),
    };
    let mut copy = Message::new(Some(Jid::from(to.clone())));
    copy.type_ = MessageType::Chat;
    copy.from = Some(Jid::from(to.to_bare()));
    if sent {
        copy.payloads.push(Element::from(Sent { forwarded }));
    } else {
        copy.payloads.push(Element::from(Received { forwarded }));
    }
    Element::from(copy)
}

fn handle_iq(shared: &Mutex<Shared>, me: &FullJid, iq: Iq) -> Option<Element> {
    let to_server = |to: &Option<Jid>| {
        to.as_ref()
            .is_none_or(|t| t.to_bare() == me.to_bare() || t.as_str() == lock(shared).domain)
    };
    // Wizytówki (XEP-0054): serwer odpowiada za swoich użytkowników.
    match &iq {
        Iq::Get {
            to, id, payload, ..
        } if payload.is("vCard", "vcard-temp") => {
            let owner = match to {
                Some(t) if !to_server(to) => t.to_bare(),
                _ => me.to_bare(),
            };
            let card = lock(shared).vcards.get(owner.as_str()).cloned();
            let from = to.as_ref().filter(|_| owner != me.to_bare()).cloned();
            return Some(match card {
                Some(card) => Element::from(Iq::Result {
                    from,
                    to: Some(me.clone().into()),
                    id: id.clone(),
                    payload: Some(card),
                }),
                None => Element::from(Iq::Error {
                    from,
                    to: Some(me.clone().into()),
                    id: id.clone(),
                    error: StanzaError::new(
                        ErrorType::Cancel,
                        DefinedCondition::ItemNotFound,
                        "pl",
                        "",
                    ),
                    payload: None,
                }),
            });
        }
        Iq::Get {
            to, id, payload, ..
        } if payload.is("blocklist", ns::BLOCKING) && to_server(to) => {
            let local = me.node().map(|l| l.as_str().to_owned()).unwrap_or_default();
            let items = lock(shared)
                .blocked
                .get(&local)
                .cloned()
                .unwrap_or_default();
            return Some(Element::from(Iq::from_result(
                id.clone(),
                Some(BlocklistResult { items }),
            )));
        }
        Iq::Set {
            to, id, payload, ..
        } if (payload.is("block", ns::BLOCKING) || payload.is("unblock", ns::BLOCKING))
            && to_server(to) =>
        {
            let local = me.node().map(|l| l.as_str().to_owned()).unwrap_or_default();
            {
                let mut st = lock(shared);
                let list = st.blocked.entry(local).or_default();
                if let Ok(b) = Block::try_from(payload.clone()) {
                    for j in b.items {
                        if !list.contains(&j) {
                            list.push(j);
                        }
                    }
                } else if let Ok(u) = Unblock::try_from(payload.clone()) {
                    if u.items.is_empty() {
                        list.clear();
                    } else {
                        list.retain(|j| !u.items.contains(j));
                    }
                }
            }
            // Zmiana do wszystkich sesji konta (XEP-0191 §3.3).
            let push = Iq::Set {
                from: None,
                to: None,
                id: "block-push".into(),
                payload: payload.clone(),
            };
            deliver(shared, &me.to_bare(), Element::from(push));
            return Some(Element::from(Iq::Result {
                from: None,
                to: Some(me.clone().into()),
                id: id.clone(),
                payload: None,
            }));
        }
        Iq::Set {
            to, id, payload, ..
        } if payload.is("vCard", "vcard-temp") && to_server(to) => {
            lock(shared)
                .vcards
                .insert(me.to_bare().to_string(), payload.clone());
            return Some(Element::from(Iq::Result {
                from: None,
                to: Some(me.clone().into()),
                id: id.clone(),
                payload: None,
            }));
        }
        _ => {}
    }
    match iq {
        Iq::Set {
            to, id, payload, ..
        } if to_server(&to) && payload.is("enable", ns::CARBONS) => {
            if let Some(s) = lock(shared).sessions.get_mut(me) {
                s.carbons = true;
            }
            Some(Element::from(Iq::Result {
                from: None,
                to: Some(me.clone().into()),
                id,
                payload: None,
            }))
        }
        Iq::Get {
            to, id, payload, ..
        } if to_server(&to) => {
            if payload.is("query", ns::ROSTER) {
                let local = me.node().map(|l| l.as_str().to_owned()).unwrap_or_default();
                let asked = Roster::try_from(payload).ok().and_then(|r| r.ver);
                let mut st = lock(shared);
                let ver = format!("v{}", st.roster_vers.get(&local).copied().unwrap_or(0));
                // Wersja bez zmian – pusta odpowiedź (XEP-0237 §2.4).
                if asked.as_deref() == Some(ver.as_str()) {
                    return Some(Element::from(Iq::Result {
                        from: None,
                        to: Some(me.clone().into()),
                        id,
                        payload: None,
                    }));
                }
                st.roster_full += 1;
                let items = st.rosters.get(&local).cloned().unwrap_or_default();
                Some(Element::from(Iq::from_result(
                    id,
                    Some(Roster {
                        ver: Some(ver),
                        items,
                    }),
                )))
            } else if payload.is("ping", ns::PING) {
                Some(Element::from(Iq::Result {
                    from: None,
                    to: Some(me.clone().into()),
                    id,
                    payload: None,
                }))
            } else {
                Some(error_reply(
                    id,
                    me.clone().into(),
                    DefinedCondition::ServiceUnavailable,
                ))
            }
        }
        Iq::Set {
            to, id, payload, ..
        } if to_server(&to) && payload.is("query", ns::ROSTER) => {
            let Ok(Roster { items, .. }) = Roster::try_from(payload) else {
                return Some(error_reply(
                    id,
                    me.clone().into(),
                    DefinedCondition::BadRequest,
                ));
            };
            let [item] = <[Item; 1]>::try_from(items).ok()?;
            let local = me.node().map(|l| l.as_str().to_owned()).unwrap_or_default();
            let (ver, old) = {
                let mut st = lock(shared);
                let list = st.rosters.entry(local.clone()).or_default();
                // Zapis listy nie zmienia stanu autoryzacji (RFC 6121 §2.1.5) – zostaje z wpisu.
                let old = list.iter().find(|i| i.jid == item.jid).cloned();
                list.retain(|i| i.jid != item.jid);
                if item.subscription != Subscription::Remove {
                    let mut item = item.clone();
                    item.subscription = old
                        .as_ref()
                        .map_or(Subscription::None, |o| o.subscription.clone());
                    item.ask = old.as_ref().map_or(Ask::None, |o| o.ask.clone());
                    list.push(item);
                }
                let n = st.roster_vers.entry(local.clone()).or_default();
                *n += 1;
                (format!("v{n}"), old)
            };
            // Zmiana listy do wszystkich sesji konta (RFC 6121 §2.1.6).
            let mut item = item;
            if item.subscription != Subscription::Remove {
                item.subscription = old
                    .as_ref()
                    .map_or(Subscription::None, |o| o.subscription.clone());
                item.ask = old.as_ref().map_or(Ask::None, |o| o.ask.clone());
            }
            let push = Iq::from_set(
                "push",
                Roster {
                    ver: Some(ver),
                    items: vec![item],
                },
            );
            deliver(shared, &me.to_bare(), Element::from(push));
            Some(Element::from(Iq::Result {
                from: None,
                to: Some(me.clone().into()),
                id,
                payload: None,
            }))
        }
        Iq::Get { id, .. } | Iq::Set { id, .. } => Some(error_reply(
            id,
            me.clone().into(),
            DefinedCondition::ServiceUnavailable,
        )),
        Iq::Result { .. } | Iq::Error { .. } => None,
    }
}

/// Stan autoryzacji po prośbie, zgodzie albo cofnięciu (RFC 6121 §3) od `from` do `to` – na listach
/// obu stron (gdy adresat ma konto na tym serwerze), ze zmianą listy do ich sesji. Także do samego
/// siebie: wtedy obie strony to ten sam wpis. `false` – serwer odpowiedział sam, bez doręczenia.
fn subscription(shared: &Mutex<Shared>, from: &BareJid, to: &BareJid, kind: &PresenceType) -> bool {
    let user = from
        .node()
        .map(|l| l.as_str().to_owned())
        .unwrap_or_default();
    let contact = {
        let st = lock(shared);
        to.node()
            .map(|l| l.as_str().to_owned())
            .filter(|l| to.domain().as_str() == st.domain && st.users.contains_key(l))
    };
    match kind {
        PresenceType::Subscribe => {
            roster_change(shared, &user, to, true, |i| i.ask = Ask::Subscribe);
            // Adresat już się zgodził – serwer odpowiada za niego (RFC 6121 §3.1.3).
            let approved = contact.as_ref().is_some_and(|c| {
                lock(shared).rosters.get(c).is_some_and(|r| {
                    r.iter().any(|i| {
                        i.jid == *from
                            && matches!(i.subscription, Subscription::From | Subscription::Both)
                    })
                })
            });
            if approved {
                roster_change(shared, &user, to, false, |i| {
                    i.ask = Ask::None;
                    i.subscription = add_to(&i.subscription);
                });
                let mut ok = Presence::new(PresenceType::Subscribed);
                ok.from = Some(Jid::from(to.clone()));
                deliver(shared, from, Element::from(ok));
                return false;
            }
        }
        PresenceType::Subscribed => {
            roster_change(shared, &user, to, true, |i| {
                i.subscription = match i.subscription {
                    Subscription::To | Subscription::Both => Subscription::Both,
                    _ => Subscription::From,
                }
            });
            if let Some(c) = &contact {
                roster_change(shared, c, from, false, |i| {
                    if i.ask == Ask::Subscribe {
                        i.ask = Ask::None;
                        i.subscription = add_to(&i.subscription);
                    }
                });
            }
        }
        PresenceType::Unsubscribed => {
            roster_change(shared, &user, to, false, |i| {
                i.subscription = match i.subscription {
                    Subscription::Both | Subscription::To => Subscription::To,
                    _ => Subscription::None,
                }
            });
            if let Some(c) = &contact {
                roster_change(shared, c, from, false, |i| {
                    i.ask = Ask::None;
                    i.subscription = match i.subscription {
                        Subscription::Both | Subscription::From => Subscription::From,
                        _ => Subscription::None,
                    }
                });
            }
        }
        PresenceType::Unsubscribe => {
            roster_change(shared, &user, to, false, |i| {
                i.ask = Ask::None;
                i.subscription = match i.subscription {
                    Subscription::Both | Subscription::From => Subscription::From,
                    _ => Subscription::None,
                }
            });
            if let Some(c) = &contact {
                roster_change(shared, c, from, false, |i| {
                    i.subscription = match i.subscription {
                        Subscription::Both | Subscription::To => Subscription::To,
                        _ => Subscription::None,
                    }
                });
            }
        }
        _ => {}
    }
    true
}

/// Subskrypcja po zgodzie drugiej strony: „none” → „to”, „from” → „both”.
fn add_to(s: &Subscription) -> Subscription {
    match s {
        Subscription::From | Subscription::Both => Subscription::Both,
        _ => Subscription::To,
    }
}

/// Zmiana stanu autoryzacji wpisu `jid` na liście konta `local` i zmiana listy do jego sesji.
/// `create` – brakujący wpis jest tworzony. Bez zmiany – nic nie wysyła.
fn roster_change(
    shared: &Mutex<Shared>,
    local: &str,
    jid: &BareJid,
    create: bool,
    f: impl FnOnce(&mut Item),
) {
    let (item, ver, owner) = {
        let mut st = lock(shared);
        let owner = format!("{local}@{}", st.domain).parse::<BareJid>();
        let list = st.rosters.entry(local.to_owned()).or_default();
        let mut created = false;
        let pos = match list.iter().position(|i| i.jid == *jid) {
            Some(p) => p,
            None if create => {
                created = true;
                list.push(Item {
                    jid: jid.clone(),
                    name: None,
                    subscription: Subscription::None,
                    ask: Ask::None,
                    groups: Vec::new(),
                    approved: None,
                });
                list.len() - 1
            }
            None => return,
        };
        let before = (list[pos].subscription.clone(), list[pos].ask.clone());
        f(&mut list[pos]);
        if !created && before == (list[pos].subscription.clone(), list[pos].ask.clone()) {
            return;
        }
        let item = list[pos].clone();
        let n = st.roster_vers.entry(local.to_owned()).or_default();
        *n += 1;
        (item, format!("v{n}"), owner)
    };
    let Ok(owner) = owner else { return };
    let push = Iq::from_set(
        "push",
        Roster {
            ver: Some(ver),
            items: vec![item],
        },
    );
    deliver(shared, &owner, Element::from(push));
}

/// Element do wszystkich sesji konta `to`.
fn deliver(shared: &Mutex<Shared>, to: &BareJid, el: Element) {
    let st = lock(shared);
    for (jid, s) in &st.sessions {
        if jid.to_bare() == *to {
            let _ = s.tx.send(el.clone());
        }
    }
}

/// Obecność `from` do dostępnych sesji kontaktów z jego listy i do innych sesji tego samego konta.
fn broadcast(shared: &Mutex<Shared>, from: &FullJid, p: Presence) {
    let st = lock(shared);
    let local = from.node().map(|l| l.as_str()).unwrap_or_default();
    let contacts: Vec<BareJid> = st
        .rosters
        .get(local)
        .map(|r| r.iter().map(|i| i.jid.clone()).collect())
        .unwrap_or_default();
    let mut p = p;
    p.from = Some(Jid::from(from.clone()));
    for (jid, s) in &st.sessions {
        // Zasoby konta – razem z nadawcą (RFC 6121 §4.4.2).
        let own = jid.to_bare() == from.to_bare();
        if s.presence.is_some() && (own || contacts.contains(&jid.to_bare())) {
            let _ = s.tx.send(Element::from(p.clone()));
        }
    }
}

/// Obecności dostępnych kontaktów i innych sesji konta do sesji `to` (jak po sondowaniu przy
/// wejściu do sieci).
fn send_contacts_presence(shared: &Mutex<Shared>, to: &FullJid) {
    let st = lock(shared);
    let local = to.node().map(|l| l.as_str()).unwrap_or_default();
    let contacts: Vec<BareJid> = st
        .rosters
        .get(local)
        .map(|r| r.iter().map(|i| i.jid.clone()).collect())
        .unwrap_or_default();
    let Some(target) = st.sessions.get(to) else {
        return;
    };
    for (jid, s) in &st.sessions {
        let own = jid != to && jid.to_bare() == to.to_bare();
        if let Some(p) = &s.presence
            && (own || contacts.contains(&jid.to_bare()))
        {
            let _ = target.tx.send(Element::from(p.clone()));
        }
    }
}
