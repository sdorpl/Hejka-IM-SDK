//! Pętla sesji: polecenia aplikacji, stanzy z serwera i wyniki prób połączenia.
//! Każda stanza z sieci jest sprawdzana tutaj, zanim trafi do aplikacji jako [`Event`].

use std::collections::{HashMap, HashSet};

use futures::StreamExt;
use hejka_core::contact::{self, Availability, ChatState, Contact, Subscription};
use tokio::sync::mpsc;
use tokio_xmpp::Stanza;
use tokio_xmpp::jid::{BareJid, Jid};
use tokio_xmpp::minidom::Element;
use tokio_xmpp::parsers::attention::Attention;
use tokio_xmpp::parsers::carbons::{Enable as CarbonsEnable, Received, Sent};
use tokio_xmpp::parsers::chatstates::ChatState as XChatState;
use tokio_xmpp::parsers::delay::Delay;
use tokio_xmpp::parsers::iq::Iq;
use tokio_xmpp::parsers::message::{Lang, Message, MessageType};
use tokio_xmpp::parsers::ns;
use tokio_xmpp::parsers::presence::{Presence, Priority, Show, Type as PresenceType};
use tokio_xmpp::parsers::receipts::{Received as ReceiptReceived, Request as ReceiptRequest};
use tokio_xmpp::parsers::roster::Group;
use tokio_xmpp::parsers::roster::{Ask, Item, Roster, Subscription as XSubscription};
use tokio_xmpp::parsers::stanza_error::{DefinedCondition, ErrorType, StanzaError};
use tokio_xmpp::parsers::vcard::VCardQuery;
use tokio_xmpp::stanzastream::{
    Event as StreamEvent, StanzaStage, StanzaStream, StreamEvent as Connectivity,
};

mod adhoc;
mod blocking;
mod bookmarks;
mod calls;
mod extensions;
pub(crate) mod extras;
pub(crate) mod files;
pub(crate) mod jingle;
mod mam;
pub(crate) mod muc;
pub(crate) mod profile;
pub mod push;
pub(crate) mod services;

use crate::connect::{Link, Status};
use crate::console;
use crate::vcard;
use crate::{Command, Config, Event};

/// Zapytanie IQ czekające na odpowiedź.
enum Pending {
    Roster,
    RosterSet,
    /// Wizytówka; `None` – własna.
    VCard(Option<BareJid>),
    VCardSet,
    /// Lista zablokowanych; `true` – pobrana sama po zalogowaniu (błąd bez komunikatu).
    Blocklist(bool),
    BlockSet,
    /// Pokoje: formularz konfiguracji, jego zapis, lista przynależności, zmiana, zniszczenie.
    RoomConfig(BareJid),
    RoomConfigSet(BareJid),
    Affiliations(BareJid, hejka_core::room::Affiliation),
    AffiliationSet(BareJid),
    Destroy(BareJid),
    /// Zmiana hasła konta (XEP-0077).
    PasswordChange,
    /// Zapytanie usługi: rodzaj, adresat, węzeł przeglądarki usług.
    Service(crate::Query, Jid, Option<String>),
    /// Wysłany formularz wyszukiwania albo rejestracji.
    Submit(crate::Query, Jid),
    /// Własna wizytówka pobrana po zalogowaniu – skrót awatara (XEP-0153).
    OwnPhoto,
    /// Awatar kontaktu z wizytówki albo z PEP.
    AvatarVCard(BareJid),
    AvatarPep(BareJid),
    /// Kolejny krok publikacji własnego awatara.
    AvatarPublish(files::Publish),
    /// Szukanie usługi wysyłania plików: usługi serwera, opis jednej z nich.
    UploadItems,
    UploadInfo(Jid),
    /// Szczelina na plik (identyfikator transferu aplikacji).
    UploadSlot(String),
    /// Krok komendy Ad-Hoc: adresat i węzeł.
    AdHoc(Jid, String),
    /// Sprawdzenie obecności w pokoju (XEP-0410).
    SelfPing(BareJid),
    /// Strona archiwum serwera (XEP-0313).
    Mam,
    /// Pobranie zakładek pokojów (XEP-0402 albo XEP-0048) i ich zmiana.
    Bookmarks(bookmarks::Store),
    BookmarkSet,
    /// Zapytanie IQ wtyczki (numer z aplikacji).
    Plugin(u64),
    /// Bezpośrednie przesyłanie pliku (numer transferu): oferta, otwarcie, porcja i zamknięcie
    /// strumienia IBB; inne zapytania Jingle (odpowiedź bez znaczenia).
    JingleInit(u32),
    IbbOpen(u32),
    IbbData(u32),
    IbbClose(u32),
    JingleOther,
    /// Rozmowa (numer): zapytanie Jingle RTP; serwery STUN/TURN (XEP-0215).
    CallIq(u32),
    ExtDisco(u32),
    /// Włączenie (`true`) albo wyłączenie powiadomień push (XEP-0357).
    Push(bool),
}

/// Najwięcej zapytań IQ czekających naraz (ochrona przed rozrostem przy cichym serwerze).
const MAX_PENDING: usize = 256;
/// Najwięcej jednocześnie otwartych rozmów z jednym zasobem kontaktu.
const MAX_RESOURCE_CHATS: usize = 64;

struct Session {
    stream: StanzaStream,
    me: BareJid,
    /// Zasób tego połączenia (po związaniu) – jego własnej obecności nie zgłaszamy.
    resource: Option<String>,
    priority: i8,
    own: (Availability, String),
    online: bool,
    /// Zapytania IQ: identyfikator → (rodzaj, adresat). Odpowiedź przyjmujemy tylko od adresata.
    pending: HashMap<String, (Pending, Option<Jid>)>,
    /// Ostatnio pobrana własna wizytówka – zapis zachowuje jej nieznane elementy.
    own_vcard: Option<Element>,
    next_id: u64,
    /// Konsola XML otwarta: strofy w obie strony idą też jako [`Event::Xml`].
    console: bool,
    /// Pokoje, do których wchodzimy albo weszliśmy.
    rooms: HashMap<BareJid, muc::Room>,
    /// Skrót własnego awatara: `None` – jeszcze nie wiadomo, `Some(None)` – brak awatara.
    own_photo: Option<Option<String>>,
    /// Usługa wysyłania plików serwera konta (XEP-0363).
    upload: Option<files::UploadService>,
    /// Skrót możliwości programu (XEP-0115).
    caps_ver: String,
    /// Obecność już wysłana w tym połączeniu (zmiana awatara wysyła ją ponownie).
    presence_sent: std::sync::atomic::AtomicBool,
    /// Szczeliny `http` (bez TLS) – tylko z serwerem testowym na adresie lokalnym.
    allow_local_http: bool,
    /// Kontakty, które widzą naszą obecność (subskrypcja „from” albo „both”) – tylko im
    /// potwierdzamy doręczenie (XEP-0184 §8: potwierdzenie zdradza obecność).
    subscribers: HashSet<BareJid>,
    /// Otwarte rozmowy z jednym zasobem kontaktu (pełne adresy) – zob. [`Command::ResourceChats`].
    resource_chats: HashSet<Jid>,
    /// Formularze trwających komend Ad-Hoc – typy pól przy wysyłaniu kolejnego kroku.
    adhoc_forms: adhoc::Forms,
    /// Podsłuch strumienia: CSI (XEP-0352).
    tap: std::sync::Arc<crate::tap::TapShared>,
    /// Serwer ogłasza CSI (XEP-0352).
    csi: bool,
    /// Serwer ogłasza Stream Management (XEP-0198) – sesję da się wznowić po zerwaniu.
    sm: bool,
    /// Połączenie zerwane, sesja czeka na wznowienie (XEP-0198); wiadomości czekają w kolejce.
    suspended: bool,
    /// Pełny adres po związaniu zasobu (do [`Event::Resumed`]).
    bound: String,
    /// Wysłane wiadomości czekające na potwierdzenie serwera (XEP-0198) – po nieudanym wznowieniu
    /// sesji wysyłane ponownie.
    outbox: std::collections::VecDeque<(Message, tokio_xmpp::stanzastream::StanzaToken)>,
    /// Trwająca synchronizacja z archiwum serwera (XEP-0313).
    mam: Option<mam::Sync>,
    /// Lista kontaktów z wersją (XEP-0237): z konfiguracji, potem od serwera.
    roster_cache: Option<crate::RosterCache>,
    /// Serwer obsługuje wersjonowanie listy; `roster_ver_sent` – zapytanie podało wersję.
    roster_ver: bool,
    roster_ver_sent: bool,
    /// Ostatni formularz rejestracji każdej usługi: typ formularza do odesłania (CAPTCHA,
    /// XEP-0158) i czy miał obrazek – do komunikatu błędu.
    register_forms: HashMap<String, (Option<String>, bool)>,
    /// Zakładki pokojów z serwera (po pobraniu).
    bookmarks: Option<bookmarks::Bookmarks>,
    /// Włączone rozszerzenia wiadomości (część D).
    extras: crate::Extras,
    /// Przestrzenie nazw rozszerzeń wtyczek (API 3).
    plugin_ns: Vec<String>,
    /// Zapytania do nas czekające na odpowiedź wtyczki: klucz → (nadawca, identyfikator).
    plugin_in: HashMap<u64, (Option<Jid>, String)>,
    /// Bezpośrednie przesyłanie plików (Jingle, SI).
    jingle: jingle::Transfers,
    /// Rozmowy głosowe i wideo.
    calls: calls::Calls,
    /// Powiadomienia push (XEP-0357): żądane i włączone na serwerze w tym połączeniu.
    push: push::Push,
    ev: mpsc::UnboundedSender<Event>,
}

/// Najwięcej wiadomości czekających na potwierdzenie serwera.
const MAX_OUTBOX: usize = 200;

pub(crate) async fn run(
    link: Link,
    cfg: Config,
    mut cmds: mpsc::UnboundedReceiver<Command>,
    ev: mpsc::UnboundedSender<Event>,
) {
    let Link {
        stream,
        mut status,
        tap,
    } = link;
    let own = cfg
        .jid
        .parse::<BareJid>()
        .map(|j| j.to_string())
        .unwrap_or_default();
    let Ok(me) = cfg.jid.parse::<BareJid>() else {
        let _ = ev.send(Event::Error("Nieprawidłowy identyfikator konta".into()));
        let _ = ev.send(Event::Closed);
        stream.close().await;
        return;
    };
    let (jingle_tx, mut jingle_rx) = mpsc::unbounded_channel();
    let mut s = Session {
        stream,
        me,
        resource: None,
        priority: cfg.priority,
        own: (Availability::Available, String::new()),
        online: false,
        pending: HashMap::new(),
        own_vcard: None,
        next_id: 0,
        console: false,
        rooms: HashMap::new(),
        own_photo: None,
        upload: None,
        caps_ver: files::caps_ver(
            "client",
            services::client_type(),
            "Hejka IM",
            services::FEATURES,
        ),
        presence_sent: std::sync::atomic::AtomicBool::new(false),
        allow_local_http: cfg.security == crate::Security::PlainLocal,
        subscribers: HashSet::new(),
        resource_chats: HashSet::new(),
        adhoc_forms: adhoc::Forms::new(),
        tap,
        csi: false,
        sm: false,
        suspended: false,
        bound: String::new(),
        outbox: Default::default(),
        mam: None,
        bookmarks: None,
        extras: crate::Extras::default(),
        plugin_ns: Vec::new(),
        plugin_in: HashMap::new(),
        roster_cache: cfg.roster.clone().filter(|c| c.account == own),
        roster_ver: false,
        roster_ver_sent: false,
        register_forms: HashMap::new(),
        jingle: jingle::Transfers::new(jingle_tx),
        calls: calls::Calls::new(),
        push: push::Push::default(),
        ev,
    };

    // Co okres ciszy – sprawdzanie obecności w pokojach (XEP-0410) po 5 takich okresach.
    let keepalive = cfg.network.keepalive.unwrap_or(crate::connect::KEEPALIVE);
    let mut tick = tokio::time::interval(keepalive);
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        tokio::select! {
            // Najpierw stan prób: odrzucenie hasła ma dotrzeć przed końcem strumienia.
            biased;
            Some(st) = status.recv() => match st {
                // Wznawianie sesji (XEP-0198) – lista i pokoje zostają, okno pokazuje tylko łączenie.
                Status::Connecting if s.suspended => s.emit(Event::Suspended),
                Status::Connecting => {
                    s.online = false;
                    s.emit(Event::Connecting);
                }
                Status::Conflict(reason) => {
                    s.emit(Event::ResourceConflict { reason });
                    return s.close().await;
                }
                Status::Retrying { reason, retry_in } => s.emit(Event::Retrying { reason, retry_in }),
                Status::AuthFailed(reason) => {
                    s.emit(Event::AuthFailed { reason });
                    return s.close().await;
                }
                Status::Untrusted(info) => {
                    s.emit(Event::CertificateUntrusted(info));
                    return s.close().await;
                }
            },
            item = s.stream.next() => match item {
                None => return s.close().await,
                Some(StreamEvent::Stream(Connectivity::Reset { bound_jid, features })) => {
                    if s.suspended {
                        // Sesji nie wznowiono – stan kontaktów i pokojów od nowa.
                        s.emit(Event::Connecting);
                    }
                    s.jingle_fail_all("Połączenie z serwerem zostało zerwane");
                    s.calls_fail_all("Utracono połączenie z serwerem.");
                    let resend = s.unacked();
                    s.suspended = false;
                    s.sm = features.stream_management.is_some();
                    s.csi = features.others.iter().any(|f| f.is("csi", ns::CSI));
                    s.roster_ver = features
                        .others
                        .iter()
                        .any(|f| f.is("ver", "urn:xmpp:features:rosterver"));
                    s.tap.arm(s.csi);
                    s.online = true;
                    s.bound = bound_jid.to_string();
                    s.pending.clear();
                    s.mam = None;
                    s.bookmarks = None;
                    s.presence_sent.store(false, std::sync::atomic::Ordering::Relaxed);
                    s.resource = bound_jid.to_string().split_once('/').map(|(_, r)| r.to_owned());
                    s.emit(Event::Online { jid: bound_jid.to_string() });
                    s.request_roster().await;
                    s.fetch_bookmarks().await;
                    s.enable_carbons().await;
                    s.files_online().await;
                    s.rejoin_rooms().await;
                    s.push_online().await;
                    s.resend(resend).await;
                }
                Some(StreamEvent::Stream(Connectivity::Suspended)) => {
                    s.online = false;
                    s.tap.arm(false);
                    if s.sm {
                        s.suspended = true;
                        s.emit(Event::Suspended);
                    } else {
                        s.emit(Event::Connecting);
                    }
                }
                Some(StreamEvent::Stream(Connectivity::Resumed)) => {
                    s.online = true;
                    s.suspended = false;
                    s.tap.arm(s.csi);
                    s.outbox.retain(|(_, t)| t.state() < StanzaStage::Acked);
                    s.emit(Event::Resumed { jid: s.bound.clone() });
                    s.csi_nudge().await;
                }
                Some(StreamEvent::Stanza(stanza)) => s.handle(stanza).await,
            },
            cmd = cmds.recv() => match cmd {
                None | Some(Command::Disconnect) => return s.quit(String::new()).await,
                Some(Command::SetPresence { availability: Availability::Unavailable, status }) => {
                    return s.quit(status).await;
                }
                Some(Command::SetPresence { availability: Availability::Invisible, .. })
                | Some(Command::DirectedPresence { availability: Availability::Invisible, .. }) => {
                    // Program nie proponuje tego stanu kontom Jabber; obca prośba nie może
                    // zdradzić obecności stanem „Połączony”.
                    s.emit(Event::Error("Konto Jabber nie ma stanu „Niewidoczny”".into()));
                }
                Some(Command::Plugin { .. }) => {}
                Some(Command::SetPresence { availability, status }) => {
                    s.own = (availability, contact::clean_status(&status));
                    if s.online {
                        s.send_presence().await;
                        s.room_presence().await;
                    }
                }
                Some(Command::DirectedPresence { to, availability, status }) => {
                    s.send_directed_presence(&to, availability, &status).await
                }
                Some(Command::ResourceChats(list)) => s.set_resource_chats(&list),
                Some(Command::SendMessage { to, body, id }) => {
                    s.send_message(&to, &body, id).await
                }
                Some(Command::SendExtra { to, id, kind }) => s.send_extra(&to, id, kind).await,
                Some(Command::SetExtras(ex)) => s.set_extras(ex).await,
                Some(Command::SetPluginNamespaces(ns)) => s.set_plugin_namespaces(ns).await,
                Some(Command::PluginIq {
                    request,
                    to,
                    set,
                    payload,
                }) => s.plugin_iq_out(request, &to, set, &payload).await,
                Some(Command::PluginIqReply { key, reply }) => s.plugin_iq_reply(key, reply).await,
                Some(Command::PluginMessage {
                    to,
                    chat,
                    body,
                    payload,
                }) => s.plugin_message(&to, chat, &body, &payload).await,
                Some(Command::SendChatState { to, state }) => s.send_chat_state(&to, state).await,
                Some(Command::SendAttention { to }) => s.send_attention(&to).await,
                Some(Command::MarkRead { .. }) => {}
                Some(Command::PublishTune(tune)) if s.online => s.publish_tune(tune).await,
                Some(Command::PublishTune(_)) => {}
                Some(Command::AddContact { jid, name, groups }) => {
                    if s.roster_set(&jid, name.as_deref(), &groups, false).await {
                        s.send_subscription(&jid, PresenceType::Subscribe).await;
                    }
                }
                Some(Command::UpdateContact { jid, name, groups }) => {
                    s.roster_set(&jid, name.as_deref(), &groups, false).await;
                }
                Some(Command::RemoveContact { jid }) => {
                    s.roster_set(&jid, None, &[], true).await;
                }
                Some(Command::RequestAuthorization { jid }) => {
                    s.send_subscription(&jid, PresenceType::Subscribe).await;
                }
                Some(Command::SetConsole(on)) => s.console = on,
                Some(Command::SyncArchive { after }) => s.sync_archive(after).await,
                // Tylko sieci wtyczek (funkcja `history`) – program nie wysyła tego kontom Jabbera.
                Some(Command::RequestHistory { .. }) => {}
                Some(Command::SetBookmark(b)) => s.set_bookmark(b).await,
                Some(Command::RemoveBookmark { room }) => s.remove_bookmark(&room).await,
                Some(Command::SetInactive(inactive)) => {
                    s.tap.set_inactive(inactive);
                    s.csi_nudge().await;
                }
                Some(Command::RequestVCard { jid }) if s.online => s.request_vcard(jid.as_deref()).await,
                Some(Command::PublishVCard(card)) if s.online => s.publish_vcard(*card).await,
                Some(Command::RequestBlocklist) if s.online => s.request_blocklist(false).await,
                Some(Command::SetBlocked { jids, block }) if s.online => s.set_blocked(&jids, block).await,
                Some(Command::JoinRoom { room, nick, password, history }) if s.online => {
                    s.join_room(&room, &nick, password, history).await;
                }
                Some(Command::LeaveRoom { room }) => s.leave_room(&room).await,
                Some(Command::SendRoomMessage { room, body }) => s.send_room_message(&room, &body).await,
                Some(Command::SetRoomSubject { room, subject }) => s.set_room_subject(&room, &subject).await,
                Some(Command::RequestRoomConfig { room }) => s.request_room_config(&room).await,
                Some(Command::SubmitRoomConfig { room, answer }) => s.submit_room_config(&room, answer).await,
                Some(Command::RequestAffiliations { room }) => s.request_affiliations(&room).await,
                Some(Command::SetAffiliation { room, jid, affiliation }) => {
                    s.set_affiliation(&room, &jid, affiliation).await;
                }
                Some(Command::DestroyRoom { room, reason }) => s.destroy_room(&room, &reason).await,
                Some(Command::InviteToRoom { room, jid, reason }) => s.invite(&room, &jid, &reason).await,
                Some(Command::ChangePassword { password }) if s.online => s.change_password(password).await,
                Some(Command::Query { query, jid, node }) if s.online => s.query(query, &jid, node).await,
                Some(Command::AdHoc { jid, node, session, action, answer }) if s.online => {
                    s.adhoc(&jid, &node, session, action, answer).await;
                }
                Some(Command::FetchAvatar { jid, hash, pep }) if s.online => {
                    s.fetch_avatar(&jid, &hash, pep).await
                }
                Some(Command::PublishAvatar(image)) if s.online => s.publish_avatar(image).await,
                Some(Command::RequestUploadSlot { id, name, size, content_type }) if s.online => {
                    s.request_upload_slot(id, &name, size, &content_type).await
                }
                Some(Command::RequestUploadSlot { id, .. }) => s.emit(Event::UploadFailed {
                    id,
                    reason: "Brak połączenia z serwerem".into(),
                }),
                Some(Command::SendAttachment { to, url, room }) => s.send_attachment(&to, &url, room).await,
                Some(Command::FileSend { transfer, to, name, size, media_type }) => {
                    s.file_send(transfer, &to, &name, size, media_type).await
                }
                Some(Command::FileChunk { transfer, data }) => s.file_chunk(transfer, data).await,
                Some(Command::FileAnswer { transfer, accept }) => s.file_answer(transfer, accept).await,
                Some(Command::FileCancel { transfer }) => s.file_cancel(transfer).await,
                Some(Command::CallStart { call, to, video }) => s.call_start(call, &to, video).await,
                Some(Command::CallAccept { call }) => s.call_accept(call).await,
                Some(Command::CallHangup { call, reject }) => s.call_hangup(call, reject).await,
                Some(Command::CallSdp { call, sdp }) => s.call_sdp(call, &sdp).await,
                Some(Command::CallCandidate { call, mid, candidate }) => {
                    s.call_candidate(call, &mid, &candidate).await
                }
                Some(Command::CallServers { call }) => s.call_servers(call).await,
                Some(Command::SetPush(target)) => s.set_push(target).await,
                Some(Command::Ping) => s.ping_server().await,
                Some(Command::FetchAvatar { .. } | Command::PublishAvatar(_)) => {}
                Some(Command::Submit { query, jid, answer, legacy }) if s.online => {
                    s.submit(query, &jid, answer, legacy).await;
                }
                Some(
                    Command::RequestVCard { .. }
                    | Command::PublishVCard(_)
                    | Command::RequestBlocklist
                    | Command::SetBlocked { .. }
                    | Command::JoinRoom { .. }
                    | Command::ChangePassword { .. }
                    | Command::Query { .. }
                    | Command::AdHoc { .. }
                    | Command::Submit { .. },
                ) => {
                    s.emit(Event::Error("Brak połączenia z serwerem".into()));
                }
                Some(Command::SendRaw(xml)) => match console::parse_raw(&xml) {
                    Ok(stanza) if s.online => s.send(stanza).await,
                    Ok(_) => s.emit(Event::Error("Brak połączenia z serwerem".into())),
                    Err(e) => s.emit(Event::Error(e)),
                },
                Some(Command::Authorize { jid, grant }) => {
                    let kind = if grant { PresenceType::Subscribed } else { PresenceType::Unsubscribed };
                    s.send_subscription(&jid, kind).await;
                }
            },
            Some(io) = jingle_rx.recv() => s.jingle_io(io).await,
            _ = tick.tick() => s.room_self_ping(keepalive * 5).await,
        }
    }
}

impl Session {
    fn emit(&self, event: Event) {
        let _ = self.ev.send(event);
    }

    async fn send(&self, stanza: impl Into<Stanza>) {
        let stanza = stanza.into();
        if self.console {
            self.emit(Event::Xml {
                incoming: false,
                xml: console::render(&stanza),
            });
        }
        drop(self.stream.send(Box::new(stanza)).await);
    }

    fn new_id(&mut self) -> String {
        self.next_id += 1;
        format!("hk{}", self.next_id)
    }

    async fn close(mut self) {
        self.jingle_fail_all("Połączenie zakończone");
        self.calls_fail_all("Połączenie zakończone");
        self.emit(Event::Closed);
        self.stream.close().await;
    }

    /// Wyjście z sieci: obecność „niedostępny” z opisem i zamknięcie strumienia.
    async fn quit(self, status: String) {
        if self.online {
            let mut p = Presence::new(PresenceType::Unavailable);
            let status = contact::clean_status(&status);
            if !status.is_empty() {
                p.statuses.insert(Lang(String::new()), status);
            }
            self.send(p).await;
        }
        self.close().await;
    }

    /// Zapamiętuje zapytanie IQ i zwraca jego identyfikator.
    fn track(&mut self, kind: Pending, to: Option<Jid>) -> String {
        if self.pending.len() >= MAX_PENDING {
            self.pending.clear();
        }
        let id = self.new_id();
        self.pending.insert(id.clone(), (kind, to));
        id
    }

    /// Zapytanie o identyfikatorze `id`, jeśli odpowiedź przyszła od adresata. Zapytanie bez
    /// adresata (do własnego konta) – odpowiedź bez `from` albo z własnego adresu lub domeny.
    fn take_pending(&mut self, id: &str, from: Option<&Jid>) -> Option<Pending> {
        let (_, to) = self.pending.get(id)?;
        let ok = match (to, from) {
            (None, None) => true,
            (None, Some(f)) => f.to_bare() == self.me || f.as_str() == self.me.domain().as_str(),
            (Some(t), Some(f)) => t == f,
            (Some(t), None) => t.to_bare() == self.me || t.as_str() == self.me.domain().as_str(),
        };
        if !ok {
            return None;
        }
        self.pending.remove(id).map(|(kind, _)| kind)
    }

    async fn request_vcard(&mut self, jid: Option<&str>) {
        let to = match jid {
            None => None,
            Some(j) => match self.contact_jid(j) {
                // Własna wizytówka – zapytanie bez adresata (XEP-0054 §3.1).
                Some(b) if b == self.me => None,
                Some(b) => Some(b),
                None => return,
            },
        };
        let id = self.track(Pending::VCard(to.clone()), to.clone().map(Jid::from));
        let mut iq = Iq::from_get(id, VCardQuery);
        if let Some(to) = to {
            iq = iq.with_to(Jid::from(to));
        }
        self.send(iq).await;
    }

    async fn publish_vcard(&mut self, mut card: hejka_core::vcard::VCard) {
        card.clean();
        let payload = vcard::to_element(&card, self.own_vcard.as_ref());
        self.own_vcard = Some(payload.clone());
        let id = self.track(Pending::VCardSet, None);
        self.send(Iq::Set {
            from: None,
            to: None,
            id,
            payload,
        })
        .await;
    }

    async fn request_roster(&mut self) {
        let id = self.track(Pending::Roster, None);
        // Wersjonowanie (XEP-0237): zapamiętana wersja albo pusta – „nie mam listy”.
        let ver = self.roster_ver.then(|| {
            self.roster_cache
                .as_ref()
                .map(|c| c.ver.clone())
                .unwrap_or_default()
        });
        self.roster_ver_sent = ver.as_ref().is_some_and(|v| !v.is_empty());
        let query = Roster {
            ver,
            items: Vec::new(),
        };
        self.send(Iq::from_get(id, query)).await;
    }

    async fn send_presence(&self) {
        let (availability, status) = &self.own;
        let mut p = Presence::new(PresenceType::None);
        p.show = show_of(*availability);
        if !status.is_empty() {
            p.statuses.insert(Lang(String::new()), status.clone());
        }
        p.priority = Priority(self.priority);
        p.payloads = self.presence_extras();
        self.presence_sent
            .store(true, std::sync::atomic::Ordering::Relaxed);
        self.send(p).await;
    }

    /// Stan kierowany do jednego adresu (bez priorytetu – nie zmienia rozsyłania wiadomości).
    async fn send_directed_presence(&self, to: &str, availability: Availability, status: &str) {
        let Ok(to) = to.trim().parse::<Jid>() else {
            return self.emit(Event::Error("Nieprawidłowy adres odbiorcy stanu".into()));
        };
        if !self.online {
            return;
        }
        let mut p = if availability == Availability::Unavailable {
            Presence::new(PresenceType::Unavailable)
        } else {
            let mut p = Presence::new(PresenceType::None);
            p.show = show_of(availability);
            p
        };
        let status = contact::clean_status(status);
        if !status.is_empty() {
            p.statuses.insert(Lang(String::new()), status);
        }
        self.send(p.with_to(to)).await;
    }

    async fn send_message(&mut self, to: &str, body: &str, id: Option<String>) {
        let Ok(to) = to.trim().parse::<Jid>() else {
            return self.emit(Event::Error("Nieprawidłowy adres odbiorcy".into()));
        };
        let (body, truncated) = contact::clean_message(body);
        if body.trim().is_empty() {
            return self.emit(Event::Error("Pusta wiadomość".into()));
        }
        if truncated {
            return self.emit(Event::Error("Wiadomość jest za długa".into()));
        }
        if !self.online && !self.suspended {
            return self.emit(Event::Error(
                "Brak połączenia – wiadomość nie została wysłana".into(),
            ));
        }
        let mut msg = Message::chat(to)
            .with_body(Lang(String::new()), body)
            .with_payload(XChatState::Active);
        if let Some(id) = id.filter(|i| crate::valid_message_id(i)) {
            msg.id = Some(tokio_xmpp::parsers::message::Id(id.clone()));
            msg.payloads.push(ReceiptRequest.into());
            // Stały identyfikator nadawcy (XEP-0359) – po nim archiwum rozpozna wiadomość z MAM.
            msg.payloads
                .push(tokio_xmpp::parsers::stanza_id::OriginId { id }.into());
        }
        if self.extras.markers {
            msg.payloads
                .push(Element::builder("markable", extras::NS_MARKERS).build());
        }
        self.send_tracked(msg).await;
    }

    /// Wiadomość z treścią: przy Stream Management zapamiętana do potwierdzenia przez serwer.
    async fn send_tracked(&mut self, msg: Message) {
        if self.console {
            self.emit(Event::Xml {
                incoming: false,
                xml: console::render(&Stanza::Message(msg.clone())),
            });
        }
        let token = self.stream.send(Box::new(msg.clone().into())).await;
        if self.sm {
            self.outbox.retain(|(_, t)| t.state() < StanzaStage::Acked);
            if self.outbox.len() >= MAX_OUTBOX {
                self.outbox.pop_front();
            }
            self.outbox.push_back((msg, token));
        }
    }

    /// Wiadomości, których serwer nie potwierdził przed utratą sesji (XEP-0198). Bez Stream
    /// Management nie wiadomo, co doszło – wtedy nic (wysłane jeszcze z kolejki biblioteka wyśle sama).
    fn unacked(&mut self) -> Vec<Message> {
        let sm = self.sm;
        self.outbox
            .drain(..)
            .filter(|(_, t)| sm && t.state() == StanzaStage::Sent)
            .map(|(m, _)| m)
            .collect()
    }

    /// Ponowne wysłanie wiadomości po nowej sesji (po liście kontaktów i obecności).
    async fn resend(&mut self, messages: Vec<Message>) {
        for m in messages {
            self.send_tracked(m).await;
        }
    }

    /// Wymusza zapis na łączu, żeby podsłuch wysłał zmieniony stan CSI (nonzy idą tylko między
    /// strofami) – ping do własnego serwera, odpowiedź bez znaczenia.
    async fn csi_nudge(&mut self) {
        if self.online && self.csi {
            let id = self.new_id();
            self.send(Iq::from_get(id, tokio_xmpp::parsers::ping::Ping))
                .await;
        }
    }

    /// Sprawdza adres kontaktu z polecenia (bez zasobu) i stan połączenia.
    fn contact_jid(&self, jid: &str) -> Option<BareJid> {
        let Ok(jid) = jid.trim().parse::<BareJid>() else {
            self.emit(Event::Error("Nieprawidłowy identyfikator kontaktu".into()));
            return None;
        };
        // Własny JID wolno mieć na liście (RFC 6121 nie zabrania) – widać wtedy własne połączenia;
        // autoryzację od samego siebie sesja przyjmuje sama (`handle_presence`).
        if !self.online {
            self.emit(Event::Error("Brak połączenia z serwerem".into()));
            return None;
        }
        Some(jid)
    }

    async fn send_chat_state(&self, to: &str, state: ChatState) {
        let Ok(to) = to.trim().parse::<Jid>() else {
            return;
        };
        if !self.online {
            return; // stan pisania bez połączenia nie ma znaczenia
        }
        let state = match state {
            ChatState::Active => XChatState::Active,
            ChatState::Composing => XChatState::Composing,
            ChatState::Paused => XChatState::Paused,
            ChatState::Inactive => XChatState::Inactive,
            ChatState::Gone => XChatState::Gone,
        };
        self.send(Message::chat(to).with_payload(state)).await;
    }

    /// Prośba o uwagę (XEP-0224). Jak wzór: wiadomość `chat` z samym `<attention/>`.
    async fn send_attention(&self, to: &str) {
        let Ok(to) = to.trim().parse::<Jid>() else {
            return self.emit(Event::Error("Nieprawidłowy adres odbiorcy".into()));
        };
        if !self.online {
            return self.emit(Event::Error("Brak połączenia z serwerem".into()));
        }
        self.send(Message::chat(to).with_payload(Attention)).await;
    }

    /// Kopie wiadomości między połączeniami konta (XEP-0280). Odpowiedzi nie śledzimy: serwer bez
    /// tej usługi odpowie błędem, a program działa dalej bez kopii.
    async fn enable_carbons(&mut self) {
        let id = self.new_id();
        self.send(Iq::from_set(id, CarbonsEnable)).await;
    }

    /// Zapis kontaktu na liście serwera (`remove` – usunięcie). `false`, gdy polecenie odrzucono.
    async fn roster_set(
        &mut self,
        jid: &str,
        name: Option<&str>,
        groups: &[String],
        remove: bool,
    ) -> bool {
        let Some(jid) = self.contact_jid(jid) else {
            return false;
        };
        let mut clean: Vec<Group> = Vec::new();
        for g in groups
            .iter()
            .map(|g| contact::clean_text(g, contact::MAX_NAME))
        {
            if !g.is_empty() && !clean.iter().any(|c| c.0 == g) && clean.len() < contact::MAX_GROUPS
            {
                clean.push(Group(g));
            }
        }
        let item = Item {
            jid,
            name: name
                .map(|n| contact::clean_text(n, contact::MAX_NAME))
                .filter(|n| !n.is_empty()),
            subscription: if remove {
                XSubscription::Remove
            } else {
                XSubscription::None
            },
            ask: Ask::None,
            groups: if remove { Vec::new() } else { clean },
            approved: None,
        };
        let id = self.track(Pending::RosterSet, None);
        self.send(Iq::from_set(
            id,
            Roster {
                ver: None,
                items: vec![item],
            },
        ))
        .await;
        true
    }

    async fn send_subscription(&self, jid: &str, kind: PresenceType) {
        let Some(jid) = self.contact_jid(jid) else {
            return;
        };
        let mut p = Presence::new(kind);
        p.to = Some(Jid::from(jid));
        self.send(p).await;
    }

    async fn handle(&mut self, stanza: Stanza) {
        if self.console {
            self.emit(Event::Xml {
                incoming: true,
                xml: console::render(&stanza),
            });
        }
        let from = match &stanza {
            Stanza::Iq(iq) => match iq {
                Iq::Get { from, .. }
                | Iq::Set { from, .. }
                | Iq::Result { from, .. }
                | Iq::Error { from, .. } => from.clone(),
            },
            Stanza::Presence(p) => p.from.clone(),
            Stanza::Message(m) => m.from.clone(),
        };
        if let Some(from) = &from {
            self.room_seen(from);
        }
        match stanza {
            Stanza::Iq(iq) => self.handle_iq(iq).await,
            Stanza::Presence(p) => self.handle_presence(p).await,
            Stanza::Message(m) => self.handle_message(m).await,
        }
    }

    async fn handle_iq(&mut self, iq: Iq) {
        match iq {
            Iq::Result {
                id, payload, from, ..
            } => match self.take_pending(&id, from.as_ref()) {
                Some(Pending::VCard(jid)) => {
                    let card = payload
                        .as_ref()
                        .filter(|p| p.is("vCard", vcard::NS))
                        .map(vcard::from_element)
                        .unwrap_or_default();
                    if jid.is_none() {
                        self.own_vcard = payload.filter(|p| p.is("vCard", vcard::NS));
                    }
                    self.emit(Event::VCard {
                        jid: jid.map(|j| j.to_string()),
                        card: Box::new(card),
                    });
                }
                Some(Pending::VCardSet) => self.emit(Event::VCardSaved),
                Some(Pending::Blocklist(_)) => self.blocklist_result(payload),
                Some(Pending::BlockSet) => {}
                Some(
                    kind @ (Pending::RoomConfig(_)
                    | Pending::RoomConfigSet(_)
                    | Pending::Affiliations(..)
                    | Pending::AffiliationSet(_)
                    | Pending::Destroy(_)),
                ) => self.room_iq_result(kind, payload),
                Some(
                    kind @ (Pending::PasswordChange | Pending::Service(..) | Pending::Submit(..)),
                ) => self.service_result(kind, payload),
                Some(Pending::AdHoc(jid, node)) => self.adhoc_result(jid, node, payload),
                Some(Pending::SelfPing(room)) => self.self_ping_result(room, None).await,
                Some(Pending::Mam) => self.mam_result(payload).await,
                Some(Pending::Push(enable)) => self.push_result(enable, None),
                Some(Pending::Bookmarks(store)) => self.bookmarks_result(store, payload).await,
                Some(Pending::BookmarkSet) => {}
                Some(Pending::Plugin(request)) => self.plugin_iq_result(request, payload),
                Some(Pending::Roster) => {
                    let list = match payload.map(Roster::try_from) {
                        // Pusta odpowiedź na zapytanie z wersją – lista bez zmian (XEP-0237).
                        None if self.roster_ver_sent && self.roster_cache.is_some() => {
                            let contacts = self
                                .roster_cache
                                .as_ref()
                                .map(|c| c.contacts.clone())
                                .unwrap_or_default();
                            self.subscribers = contacts
                                .iter()
                                .filter(|c| {
                                    matches!(
                                        c.subscription,
                                        Subscription::From | Subscription::Both
                                    )
                                })
                                .filter_map(|c| c.jid.parse::<BareJid>().ok())
                                .collect();
                            Ok(contacts)
                        }
                        None => Ok(Vec::new()),
                        Some(Ok(roster)) => {
                            self.subscribers = roster
                                .items
                                .iter()
                                .filter(|i| sees_presence(&i.subscription))
                                .map(|i| i.jid.clone())
                                .collect();
                            let ver = roster.ver.clone();
                            let contacts = contacts_of(roster.items);
                            self.remember_roster(ver, Some(contacts.clone()), None);
                            Ok(contacts)
                        }
                        Some(Err(_)) => Err(()),
                    };
                    match list {
                        Ok(list) => self.emit(Event::Roster(list)),
                        Err(()) => self.emit(Event::Error(
                            "Serwer przysłał błędną listę kontaktów".into(),
                        )),
                    }
                    // Obecność dopiero po liście: serwer odsyła wtedy stany kontaktów.
                    self.send_presence().await;
                    self.request_blocklist(true).await;
                }
                Some(
                    kind @ (Pending::OwnPhoto
                    | Pending::AvatarVCard(_)
                    | Pending::AvatarPep(_)
                    | Pending::AvatarPublish(_)
                    | Pending::UploadItems
                    | Pending::UploadInfo(_)
                    | Pending::UploadSlot(_)),
                ) => self.files_result(kind, payload).await,
                Some(
                    kind @ (Pending::JingleInit(_)
                    | Pending::IbbOpen(_)
                    | Pending::IbbData(_)
                    | Pending::IbbClose(_)
                    | Pending::JingleOther),
                ) => self.jingle_result(kind).await,
                Some(Pending::CallIq(_)) => {}
                Some(Pending::ExtDisco(call)) => self.extdisco_result(call, payload.as_ref()),
                Some(Pending::RosterSet) | None => {}
            },
            Iq::Error {
                id, from, error, ..
            } => match self.take_pending(&id, from.as_ref()) {
                Some(Pending::Roster) => {
                    self.emit(Event::Error(
                        "Serwer odmówił wysłania listy kontaktów".into(),
                    ));
                    self.send_presence().await;
                }
                // Brak wizytówki to zwykle „item-not-found” – pusta wizytówka, nie błąd.
                Some(Pending::VCard(jid)) => {
                    if error.defined_condition != DefinedCondition::ItemNotFound {
                        self.emit(Event::Error("Nie udało się pobrać wizytówki".into()));
                    }
                    self.emit(Event::VCard {
                        jid: jid.map(|j| j.to_string()),
                        card: Default::default(),
                    });
                }
                Some(Pending::VCardSet) => {
                    self.emit(Event::Error("Serwer nie zapisał wizytówki".into()))
                }
                Some(Pending::Blocklist(true)) => {}
                Some(Pending::Blocklist(false)) => self.emit(Event::Error(
                    "Serwer nie obsługuje listy zablokowanych".into(),
                )),
                Some(Pending::BlockSet) => self.emit(Event::Error(
                    "Serwer nie zmienił listy zablokowanych".into(),
                )),
                Some(
                    kind @ (Pending::RoomConfig(_)
                    | Pending::RoomConfigSet(_)
                    | Pending::Affiliations(..)
                    | Pending::AffiliationSet(_)
                    | Pending::Destroy(_)),
                ) => self.room_iq_error(kind, &error),
                Some(
                    kind @ (Pending::PasswordChange | Pending::Service(..) | Pending::Submit(..)),
                ) => self.service_error(kind, &error),
                Some(Pending::AdHoc(jid, node)) => self.adhoc_error(jid, node, &error),
                Some(Pending::SelfPing(room)) => self.self_ping_result(room, Some(&error)).await,
                Some(Pending::Mam) => self.mam_error(&error).await,
                Some(Pending::Push(enable)) => self.push_result(enable, Some(&error)),
                Some(Pending::Bookmarks(store)) => self.bookmarks_error(store, &error).await,
                // Serwer nie przyjął zmiany – przy następnym połączeniu lista z serwera ją pokaże.
                Some(Pending::BookmarkSet) => {}
                Some(Pending::Plugin(request)) => self.plugin_iq_error(request, &error),
                Some(
                    kind @ (Pending::OwnPhoto
                    | Pending::AvatarVCard(_)
                    | Pending::AvatarPep(_)
                    | Pending::AvatarPublish(_)
                    | Pending::UploadItems
                    | Pending::UploadInfo(_)
                    | Pending::UploadSlot(_)),
                ) => self.files_error(kind, &error).await,
                Some(
                    kind @ (Pending::JingleInit(_)
                    | Pending::IbbOpen(_)
                    | Pending::IbbData(_)
                    | Pending::IbbClose(_)
                    | Pending::JingleOther),
                ) => self.jingle_error(kind, &error),
                Some(kind @ (Pending::CallIq(_) | Pending::ExtDisco(_))) => {
                    self.call_iq_error(kind, &error)
                }
                Some(Pending::RosterSet) | None => {}
            },
            Iq::Set {
                from, id, payload, ..
            } => {
                // Zmiany listy (RFC 6121 §2.1.6) – tylko od własnego serwera (bez „from” albo z naszego adresu).
                let own = from.as_ref().is_none_or(|f| f.to_bare() == self.me);
                if own && payload.is("query", ns::ROSTER) {
                    match Roster::try_from(payload) {
                        Ok(roster) if roster.items.len() == 1 => {
                            let ver = roster.ver.clone();
                            self.remember_roster(ver, None, Some(&roster.items[0]));
                            self.apply_roster_push(roster.items);
                            self.send(Iq::Result {
                                from: None,
                                to: from,
                                id,
                                payload: None,
                            })
                            .await;
                        }
                        _ => {
                            self.reply_error(from, id, DefinedCondition::BadRequest)
                                .await
                        }
                    }
                } else if own && let Some(ok) = self.blocklist_push(&payload) {
                    if ok {
                        self.send(Iq::Result {
                            from: None,
                            to: from,
                            id,
                            payload: None,
                        })
                        .await;
                    }
                } else if own && payload.ns() == ns::BLOCKING {
                    self.reply_error(from, id, DefinedCondition::BadRequest)
                        .await;
                } else {
                    // Pliki (Jingle, IBB, SI) – tylko od pełnego adresu rozmówcy; potem wtyczki.
                    let file = from.as_ref().is_some_and(|f| f.resource().is_some())
                        && self.jingle_iq(from.clone(), &id, &payload).await;
                    if !file && !self.plugin_iq_in(from.clone(), &id, true, &payload).await {
                        self.reply_error(from, id, DefinedCondition::ServiceUnavailable)
                            .await;
                    }
                }
            }
            Iq::Get {
                from, id, payload, ..
            } => {
                if payload.is("ping", ns::PING) {
                    self.send(Iq::Result {
                        from: None,
                        to: from,
                        id,
                        payload: None,
                    })
                    .await;
                } else if !self.answer_query(from.clone(), &id, &payload).await
                    && !self.plugin_iq_in(from.clone(), &id, false, &payload).await
                {
                    self.reply_error(from, id, DefinedCondition::ServiceUnavailable)
                        .await;
                }
            }
        }
    }

    /// Nowa wersja listy (XEP-0237): cała lista (`full`) albo zmiana jednego wpisu (`push`) do
    /// zapamiętanej. Bez wersji od serwera – zapamiętana lista przestaje obowiązywać.
    fn remember_roster(
        &mut self,
        ver: Option<String>,
        full: Option<Vec<Contact>>,
        push: Option<&Item>,
    ) {
        if !self.roster_ver {
            return;
        }
        let Some(ver) = ver.filter(|v| hejka_core::roster_cache::valid_ver(v)) else {
            if full.is_some() {
                self.roster_cache = None;
            }
            return;
        };
        let cache = match (full, push) {
            (Some(contacts), _) => crate::RosterCache {
                account: self.me.to_string(),
                ver,
                contacts,
            },
            (None, Some(item)) => {
                let Some(mut c) = self.roster_cache.take() else {
                    return;
                };
                let jid = item.jid.to_string();
                c.contacts.retain(|x| x.jid != jid);
                if let Some(contact) = contact_of(item.clone())
                    && c.contacts.len() < contact::MAX_CONTACTS
                {
                    c.contacts.push(contact);
                }
                c.ver = ver;
                c
            }
            (None, None) => return,
        };
        self.roster_cache = Some(cache.clone());
        self.emit(Event::RosterCache(cache));
    }

    fn apply_roster_push(&mut self, items: Vec<Item>) {
        for item in items {
            if sees_presence(&item.subscription) {
                self.subscribers.insert(item.jid.clone());
            } else {
                self.subscribers.remove(&item.jid);
            }
            let jid = item.jid.to_string();
            if item.subscription == XSubscription::Remove {
                self.emit(Event::RosterChanged { jid, contact: None });
            } else if let Some(contact) = contact_of(item) {
                self.emit(Event::RosterChanged {
                    jid,
                    contact: Some(contact),
                });
            }
        }
    }

    async fn reply_error(&self, to: Option<Jid>, id: String, condition: DefinedCondition) {
        let error = StanzaError::new(ErrorType::Cancel, condition, "pl", "");
        self.send(Iq::Error {
            from: None,
            to,
            id,
            error,
            payload: None,
        })
        .await;
    }

    async fn handle_presence(&mut self, p: Presence) {
        self.plugin_extensions(p.from.as_ref(), &p.payloads, true);
        if self.room_presence_in(&p) {
            return;
        }
        let Some(from) = p.from else { return };
        let bare = from.to_bare();
        let own = bare == self.me;
        if own && !matches!(p.type_, PresenceType::None | PresenceType::Unavailable) {
            // Własny JID na liście: prośbę o autoryzację wysłało to albo inne połączenie tego samego
            // konta (serwer dostarcza ją do wszystkich zasobów – RFC 6121 §3.1.3), więc zgoda bez
            // pytania. `from` to adres konta wstawiony przez serwer – nikt obcy go nie poda.
            // „subscribed”/„unsubscribe(d)” zmieniają listę – przychodzi zmiana listy.
            if p.type_ == PresenceType::Subscribe {
                let mut ok = Presence::new(PresenceType::Subscribed);
                ok.to = Some(Jid::from(bare));
                self.send(ok).await;
            }
            return;
        }
        if !own
            && p.type_ == PresenceType::None
            && let Some(hash) = files::presence_photo(&p.payloads)
        {
            self.emit(Event::AvatarHint {
                jid: bare.to_string(),
                hash,
                pep: false,
            });
        }
        let availability = match p.type_ {
            PresenceType::None => availability_of(p.show.as_ref()),
            PresenceType::Unavailable => Availability::Unavailable,
            PresenceType::Subscribe => {
                return self.emit(Event::AuthorizationRequest {
                    from: bare.to_string(),
                    nick: profile::presence_nick(&p.payloads),
                });
            }
            PresenceType::Unsubscribed => {
                return self.emit(Event::AuthorizationRevoked {
                    from: bare.to_string(),
                });
            }
            // „subscribed”/„unsubscribe” zmieniają listę – przychodzi zmiana listy; błędy i sondy pomijamy.
            _ => return,
        };
        if !own {
            self.jingle_presence(
                &from,
                p.priority.0,
                availability != Availability::Unavailable,
            );
        }
        let status = p
            .statuses
            .iter()
            .find(|(lang, _)| lang.0.is_empty())
            .or_else(|| p.statuses.iter().next())
            .map(|(_, s)| s)
            .map(|s| contact::clean_status(s))
            .unwrap_or_default();
        let resource = from
            .resource()
            .map(|r| contact::clean_text(r.as_str(), 256))
            .unwrap_or_default();
        if own {
            if resource.is_empty() {
                return;
            }
            // Własny JID na liście kontaktów pokazuje najlepsze połączenie konta – także bieżące
            // (serwer odsyła obecność do wszystkich zasobów, razem z nadawcą – RFC 6121 §4.4.2).
            self.emit(Event::Presence {
                jid: bare.to_string(),
                resource: resource.clone(),
                availability,
                status: status.clone(),
                priority: p.priority.0,
            });
            // Inne połączenie tego konta (bieżące nie jest „innym”).
            if self.resource.as_deref() != Some(resource.as_str()) {
                self.emit(Event::OwnResource {
                    resource,
                    availability,
                    status,
                });
            }
            return;
        }
        self.emit(Event::Presence {
            jid: bare.to_string(),
            resource,
            availability,
            status,
            priority: p.priority.0,
        });
    }

    async fn handle_message(&mut self, m: Message) {
        if self.mam_message_in(&m) {
            return;
        }
        if let Some((sent, inner)) = self.carbon_of(&m) {
            if self.jmi_in(&inner, Some(sent)).await {
                return;
            }
            return self.carbon_in(sent, inner);
        }
        if self.jmi_in(&m, None).await {
            return;
        }
        self.plugin_extensions(m.from.as_ref(), &m.payloads, false);
        if self.room_message_in(&m)
            || self.bookmarks_message_in(&m)
            || self.pep_message_in(&m)
            || self.profile_message_in(&m)
        {
            return;
        }
        if !matches!(
            m.type_,
            MessageType::Chat | MessageType::Normal | MessageType::Headline
        ) {
            return; // czaty grupowe i błędy – w pokojach
        }
        let Some(from) = m.from.clone() else { return };
        let peer = self.peer_of(&from);
        if m.payloads.iter().any(|p| p.is("attention", ns::ATTENTION)) {
            self.emit(Event::Attention { from: peer.clone() });
        }
        if m.type_ == MessageType::Headline {
            return; // nagłówki (np. ogłoszenia serwera) – później
        }
        if let Some(r) = m
            .payloads
            .iter()
            .find_map(|p| ReceiptReceived::try_from(p.clone()).ok())
            .filter(|r| crate::valid_message_id(&r.id))
        {
            self.emit(Event::Delivered {
                from: peer.clone(),
                id: r.id,
            });
        }
        if let Some(reply) = self.receipt_for(&m, &from) {
            self.send(reply).await;
        }
        let resource = from
            .resource()
            .map(|r| contact::clean_text(r.as_str(), 256))
            .unwrap_or_default();
        let state = m
            .payloads
            .iter()
            .find(|p| p.has_ns(ns::CHATSTATES))
            .cloned();
        if let Some(Ok(state)) = state.map(XChatState::try_from) {
            let state = match state {
                XChatState::Active => ChatState::Active,
                XChatState::Composing => ChatState::Composing,
                XChatState::Paused => ChatState::Paused,
                XChatState::Inactive => ChatState::Inactive,
                XChatState::Gone => ChatState::Gone,
            };
            self.emit(Event::ChatState {
                from: peer.clone(),
                resource: resource.clone(),
                state,
            });
        }
        if self.special_in(&m, &peer, true) {
            return;
        }
        let (extra, body) = extras::extra_of(&m, &self.extras);
        let Some((body, truncated)) = body else {
            return;
        };
        self.emit(Event::Message {
            from: peer,
            resource,
            body,
            truncated,
            sent: sent_time(&m),
            ids: mam::ids_of(&m, &self.me),
            extra,
        });
    }

    /// Potwierdzenie doręczenia (XEP-0184), gdy nadawca o nie prosi: tylko wiadomości z treścią,
    /// od kontaktów widzących naszą obecność albo od innych połączeń własnego konta.
    fn receipt_for(&self, m: &Message, from: &Jid) -> Option<Message> {
        let id = m.id.as_ref()?.0.clone();
        let asked = m.payloads.iter().any(|p| p.is("request", ns::RECEIPTS));
        let bare = from.to_bare();
        if !asked
            || m.bodies.is_empty()
            || !(bare == self.me || self.subscribers.contains(&bare))
            || id.len() > 256
        {
            return None;
        }
        Some(
            Message::new_with_type(MessageType::Chat, Some(from.clone()))
                .with_payload(ReceiptReceived { id }),
        )
    }

    /// Nowa lista otwartych rozmów z jednym zasobem kontaktu (tylko pełne adresy, z limitem).
    fn set_resource_chats(&mut self, list: &[String]) {
        self.resource_chats = list
            .iter()
            .filter_map(|j| Jid::new(j).ok())
            .filter(|j| j.resource().is_some())
            .take(MAX_RESOURCE_CHATS)
            .collect();
    }

    /// Adres rozmowy dla rozmówcy `jid`: wiadomość prywatna z pokoju – „pokój/pseudonim”, inne
    /// połączenie własnego konta i zasób kontaktu z otwartą rozmową – „adres/zasób”, pozostali –
    /// adres bez zasobu.
    fn peer_of(&self, jid: &Jid) -> String {
        if (self.rooms.contains_key(&jid.to_bare())
            || jid.to_bare() == self.me
            || self.resource_chats.contains(jid))
            && jid.resource().is_some()
        {
            jid.to_string()
        } else {
            jid.to_bare().to_string()
        }
    }

    /// Kopia wiadomości od serwera (XEP-0280): `(wysłana, wiadomość w środku)`. Kopię przyjmujemy
    /// tylko od własnego konta bez zasobu (albo bez nadawcy – od serwera); inaczej ktoś obcy
    /// mógłby podsunąć „wysłaną przez nas” wiadomość (XEP-0280 §11).
    fn carbon_of(&self, m: &Message) -> Option<(bool, Message)> {
        let trusted = match &m.from {
            None => true,
            Some(f) => f.resource().is_none() && f.to_bare() == self.me,
        };
        for p in &m.payloads {
            let sent = if p.is("sent", ns::CARBONS) {
                true
            } else if p.is("received", ns::CARBONS) {
                false
            } else {
                continue;
            };
            if !trusted {
                return None; // podszyta kopia – pomijamy całą wiadomość
            }
            let inner = if sent {
                Sent::try_from(p.clone()).ok()?.forwarded.message
            } else {
                Received::try_from(p.clone()).ok()?.forwarded.message
            };
            return Some((sent, inner));
        }
        None
    }

    /// Kopia z innego połączenia konta: wysłana – [`Event::MessageSent`], odebrana – zwykła
    /// wiadomość. Stany pisania i prośby o uwagę z kopii pomijamy (dotyczą tamtego połączenia).
    fn carbon_in(&mut self, sent: bool, m: Message) {
        if !matches!(m.type_, MessageType::Chat | MessageType::Normal) {
            return;
        }
        let peer = if sent { m.to.as_ref() } else { m.from.as_ref() };
        let Some(peer) = peer.cloned() else { return };
        // Wiadomość z innego połączenia do tego – dociera sama, bez kopii.
        if peer.to_bare() == self.me
            && peer.resource().map(|r| r.as_str()) == self.resource.as_deref()
        {
            return;
        }
        let to = self.peer_of(&peer);
        if self.special_in(&m, &to, !sent) {
            return;
        }
        let (extra, body) = extras::extra_of(&m, &self.extras);
        let Some((body, truncated)) = body else {
            return;
        };
        let ids = mam::ids_of(&m, &self.me);
        if sent {
            self.emit(Event::MessageSent {
                to,
                body,
                ids,
                extra,
            });
        } else {
            let resource = peer
                .resource()
                .map(|r| contact::clean_text(r.as_str(), 256))
                .unwrap_or_default();
            self.emit(Event::Message {
                from: to,
                resource,
                body,
                truncated,
                sent: sent_time(&m),
                ids,
                extra,
            });
        }
    }
}

/// Czas wysłania wiadomości doręczonej z opóźnieniem (XEP-0203). Znacznik jest obcą daną: czas
/// z przyszłości (ponad [`MAX_CLOCK_SKEW`] s) albo sprzed 1 roku pomijamy – wiadomość dostaje
/// wtedy czas odbioru.
pub(crate) fn sent_time(m: &Message) -> Option<i64> {
    let stamp = m
        .payloads
        .iter()
        .find_map(|p| Delay::try_from(p.clone()).ok())?
        .stamp
        .0
        .timestamp();
    let now = chrono::Utc::now().timestamp();
    (stamp <= now + MAX_CLOCK_SKEW && stamp >= now - 365 * 86_400).then_some(stamp)
}

/// Dopuszczalne wyprzedzenie zegara nadawcy (s).
pub(crate) const MAX_CLOCK_SKEW: i64 = 300;

/// Treść wiadomości po oczyszczeniu (`None` – brak albo pusta) i znacznik przycięcia.
pub(super) fn message_body(m: &Message) -> Option<(String, bool)> {
    let (_, body) = m.get_best_body(vec!["pl", ""])?;
    let (body, truncated) = contact::clean_message(body);
    (!body.trim().is_empty()).then_some((body, truncated))
}

/// Subskrypcja, przy której kontakt widzi naszą obecność.
fn sees_presence(s: &XSubscription) -> bool {
    matches!(s, XSubscription::From | XSubscription::Both)
}

fn show_of(a: Availability) -> Option<Show> {
    match a {
        Availability::Chatty => Some(Show::Chat),
        Availability::Away => Some(Show::Away),
        Availability::ExtendedAway => Some(Show::Xa),
        Availability::Busy => Some(Show::Dnd),
        Availability::Available | Availability::Invisible | Availability::Unavailable => None,
    }
}

fn availability_of(show: Option<&Show>) -> Availability {
    match show {
        None => Availability::Available,
        Some(Show::Chat) => Availability::Chatty,
        Some(Show::Away) => Availability::Away,
        Some(Show::Xa) => Availability::ExtendedAway,
        Some(Show::Dnd) => Availability::Busy,
    }
}

fn contacts_of(items: Vec<Item>) -> Vec<Contact> {
    items
        .into_iter()
        .take(contact::MAX_CONTACTS)
        .filter_map(contact_of)
        .collect()
}

/// Wpis z sieci → kontakt; `None` dla „remove”.
fn contact_of(item: Item) -> Option<Contact> {
    let subscription = match item.subscription {
        XSubscription::None => Subscription::None,
        XSubscription::To => Subscription::To,
        XSubscription::From => Subscription::From,
        XSubscription::Both => Subscription::Both,
        XSubscription::Remove => return None,
    };
    let groups = item.groups.into_iter().map(|g| g.0);
    Some(Contact::new(
        item.jid.to_string(),
        item.name.as_deref(),
        groups,
        subscription,
        item.ask == Ask::Subscribe,
    ))
}
