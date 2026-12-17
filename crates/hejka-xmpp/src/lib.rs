//! Połączenie Jabber/XMPP jednego konta. Działa jako zadanie tokio sterowane kanałami:
//! aplikacja wysyła [`Command`], odbiera [`Event`]; nie zależy od interfejsu.
//!
//! Łączenie i ponawianie jest własne (`connect.rs`), nie domyślne z `tokio-xmpp`: tamto ponawia
//! w nieskończoność bez informacji o przyczynie. Tu użytkownik widzi „łączę”, „ponawiam za N s
//! (powód)”, a złe hasło kończy próby, żeby serwer nie zablokował konta.

mod captcha;
mod connect;
pub mod console;
pub mod custom;
pub mod dns;
pub mod http;
pub mod news;
pub mod register;
mod sasl_login;
pub mod sdp;
mod session;
pub mod stream;
mod tap;
#[cfg(feature = "testserver")]
pub mod testserver;
mod transport;
mod vcard;

use std::fmt;
use std::net::IpAddr;
use std::time::Duration;

use hejka_core::account::Secret;
use hejka_core::contact::{Availability, ChatState, Contact};
use hejka_core::jid;
use hejka_core::room::{Affiliation, Form, Occupant};
use hejka_core::vcard::VCard;
use tokio::sync::mpsc;

pub use custom::{XmlElement, XmlNode};
pub use hejka_core::roster_cache::RosterCache;
pub use register::{Registered, Registration, RegistrationFailure, RegistrationForm};
pub use session::extras::{MAX_REACTIONS, clean_reaction, clean_reactions};
pub use session::files::sha1_hex;
pub use session::profile::{MAX_NICK, MAX_TUNE_FIELD, MAX_TUNE_URI, clean_tune, clean_tune_uri};
pub use transport::{CertInfo, Proxy, ProxyKind, is_fingerprint};

/// Domyślny port XMPP klient–serwer.
pub const DEFAULT_PORT: u16 = 5222;

/// Gdzie szukać serwera.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Server {
    /// Z rekordów DNS SRV domeny konta (z zapasowym portem 5222).
    Auto,
    /// Podany ręcznie.
    Host { host: String, port: u16 },
}

/// Sposób zabezpieczenia połączenia.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Security {
    /// STARTTLS na zwykłym porcie (domyślnie).
    StartTls,
    /// TLS od początku połączenia (XEP-0368, zwykle port 5223).
    DirectTls,
    /// Bez szyfrowania – wyłącznie z serwerem na tym komputerze (testy).
    PlainLocal,
}

/// Dane połączenia jednego konta.
#[derive(Debug, Clone)]
pub struct Config {
    /// Adres konta bez zasobu, np. `jan@example.org`.
    pub jid: String,
    pub password: Secret,
    pub resource: String,
    /// Priorytet obecności (−128…127).
    pub priority: i8,
    pub server: Server,
    pub security: Security,
    pub network: Network,
    /// Zapamiętana lista kontaktów z wersją (XEP-0237) – z ostatniego [`Event::RosterCache`].
    pub roster: Option<RosterCache>,
}

/// Sieć: serwer pośredniczący i zaufane certyfikaty (wspólne dla kont).
#[derive(Debug, Clone, Default)]
pub struct Network {
    pub proxy: Option<Proxy>,
    /// Odciski SHA-256 certyfikatów przyjętych przez użytkownika mimo błędu weryfikacji.
    pub trusted_certs: Vec<String>,
    /// Cisza na łączu, po której program sprawdza połączenie (ping albo prośba o potwierdzenie
    /// XEP-0198); `None` – domyślne 90 s. Krótsze wartości – w testach.
    pub keepalive: Option<Duration>,
}

/// Błąd danych połączenia – tekst do pokazania użytkownikowi.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConfigError(pub String);

impl fmt::Display for ConfigError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for ConfigError {}

impl Config {
    /// Sprawdza dane i zwraca je znormalizowane. Wołane przez [`spawn`].
    pub fn validate(mut self) -> Result<Self, ConfigError> {
        let err = |e: jid::JidError| ConfigError(e.to_string());
        self.jid = jid::normalize_bare(&self.jid).map_err(err)?;
        jid::check_resource(&self.resource).map_err(err)?;
        if self.password.is_empty() {
            return Err(ConfigError("Podaj hasło konta".into()));
        }
        if let Server::Host { host, port } = &mut self.server {
            if *port == 0 {
                return Err(ConfigError("Port musi być liczbą od 1 do 65535".into()));
            }
            *host = match host.trim().trim_matches(['[', ']']).parse::<IpAddr>() {
                Ok(ip) => ip.to_string(),
                Err(_) => jid::normalize_domain(host.trim()).map_err(err)?,
            };
        }
        if let Some(p) = &mut self.network.proxy {
            if p.port == 0 {
                return Err(ConfigError("Podaj port serwera pośredniczącego".into()));
            }
            p.host = match p.host.trim().trim_matches(['[', ']']).parse::<IpAddr>() {
                Ok(ip) => ip.to_string(),
                Err(_) => jid::normalize_domain(p.host.trim()).map_err(err)?,
            };
        }
        self.network.trusted_certs.retain(|f| is_fingerprint(f));
        if let Some(k) = &mut self.network.keepalive {
            *k = (*k).clamp(Duration::from_secs(1), Duration::from_secs(600));
        }
        if self.security == Security::PlainLocal && !self.is_local_server() {
            return Err(ConfigError(
                "Połączenie bez szyfrowania jest dozwolone tylko z serwerem na tym komputerze"
                    .into(),
            ));
        }
        Ok(self)
    }

    fn is_local_server(&self) -> bool {
        match &self.server {
            Server::Auto => false,
            Server::Host { host, .. } => {
                host == "localhost" || host.parse::<IpAddr>().is_ok_and(|ip| ip.is_loopback())
            }
        }
    }
}

/// Polecenia dla połączenia.
#[derive(Debug, Clone)]
pub enum Command {
    /// Zmiana własnego stanu i opisu. `Unavailable` rozłącza (jak wyjście z sieci).
    SetPresence {
        availability: Availability,
        status: String,
    },
    /// Stan kierowany do jednego adresu (RFC 6121 §4.6): kontakt widzi ten stan zamiast wspólnego,
    /// do następnej zmiany stanu konta. `Unavailable` – kontakt widzi nas jako rozłączonych.
    DirectedPresence {
        to: String,
        availability: Availability,
        status: String,
    },
    /// Otwarte rozmowy z jednym zasobem kontaktu (`kontakt/zasób`) – zastępuje poprzednią listę.
    /// Wiadomości, stany pisania i potwierdzenia od zasobu z tej listy przychodzą z pełnym adresem
    /// zamiast adresu bez zasobu. Adresy bez zasobu i niepoprawne są pomijane, ponad limit – też.
    ResourceChats(Vec<String>),
    /// Wiadomość do kontaktu (adres bez zasobu albo pełny), ze stanem rozmowy „aktywny”. `id` –
    /// identyfikator strofy nadany przez aplikację; z nim wiadomość prosi o potwierdzenie doręczenia
    /// (XEP-0184), które wraca jako [`Event::Delivered`]. Identyfikator spoza [`valid_message_id`]
    /// jest pomijany.
    SendMessage {
        to: String,
        body: String,
        id: Option<String>,
    },
    /// Wiadomość rozszerzona (część D etapu 8b): odpowiedź, poprawka, wycofanie, reakcje,
    /// znacznik „przeczytane”. `id` – identyfikator nowej strofy (odpowiedź, poprawka).
    SendExtra {
        to: String,
        id: Option<String>,
        kind: Outgoing,
    },
    /// Włączone rozszerzenia wiadomości (ogłaszane rozmówcom w możliwościach klienta).
    SetExtras(Extras),
    /// Stan pisania dla rozmówcy (XEP-0085).
    SendChatState { to: String, state: ChatState },
    /// Prośba o uwagę rozmówcy (XEP-0224; jak wzór – wiadomość `chat` bez treści).
    SendAttention { to: String },
    /// Użytkownik przeczytał rozmowę z `jid` (kontakt albo pokój). XMPP wysyła znacznik
    /// „przeczytane” osobno (`SendExtra`), więc sesja XMPP to pomija; sieci wtyczek dostają
    /// zdarzenie `chat-read` / `room-read` (np. GG potwierdza serwerowi przeczytanie).
    MarkRead { jid: String },
    /// Własny słuchany utwór w PEP (XEP-0118); `None` – koniec słuchania (pusty `<tune/>`).
    /// Pola przycina sesja jak przy odbiorze.
    PublishTune(Option<Tune>),
    /// Przestrzenie nazw rozszerzeń wtyczek (API 3; sprawdzane jeszcze raz – rdzenia sesja nie
    /// przyjmie): zapytania IQ i elementy wiadomości i obecności z nich idą do aplikacji
    /// ([`Event::PluginIq`], [`Event::PluginExtension`]), są w `disco#info` i skrócie caps.
    SetPluginNamespaces(Vec<String>),
    /// Zapytanie IQ wtyczki (`set` – „set”, inaczej „get”); wynik w [`Event::PluginIqResult`] z tym
    /// samym `request` (czas czekania liczy aplikacja). Element sprawdzany jak
    /// [`XmlElement::build`] z bieżącymi przestrzeniami wtyczek.
    PluginIq {
        request: u64,
        to: String,
        set: bool,
        payload: XmlElement,
    },
    /// Odpowiedź na [`Event::PluginIq`]: `Some(element)` – wynik (`Some(None)` – pusty), `None` –
    /// błąd „service-unavailable”.
    PluginIqReply {
        key: u64,
        reply: Option<Option<XmlElement>>,
    },
    /// Wiadomość z elementem rozszerzenia wtyczki (`chat` – typ „chat”, inaczej „normal”) i treścią
    /// (może być pusta).
    PluginMessage {
        to: String,
        chat: bool,
        body: String,
        payload: XmlElement,
    },
    /// Dodanie kontaktu do listy na serwerze i prośba o autoryzację.
    AddContact {
        jid: String,
        name: Option<String>,
        groups: Vec<String>,
    },
    /// Zmiana nazwy albo grup kontaktu na serwerze.
    UpdateContact {
        jid: String,
        name: Option<String>,
        groups: Vec<String>,
    },
    /// Usunięcie kontaktu z listy na serwerze (razem z autoryzacjami).
    RemoveContact { jid: String },
    /// Ponowna prośba o autoryzację (zgodę na widzenie stanu kontaktu).
    RequestAuthorization { jid: String },
    /// Odpowiedź na prośbę kontaktu albo cofnięcie autoryzacji: `grant` – kontakt widzi nasz stan.
    Authorize { jid: String, grant: bool },
    /// Konsola XML otwarta albo zamknięta (strofy jako [`Event::Xml`]).
    SetConsole(bool),
    /// Pobranie wiadomości z archiwum serwera (MAM, XEP-0313) od punktu `after` (z
    /// [`Event::ArchiveSynced`]); `None` – z ostatnich dni. Wiadomości przychodzą jako
    /// [`Event::ArchivedMessage`].
    SyncArchive { after: Option<String> },
    /// Starsze wiadomości rozmowy albo konferencji sieci wtyczki (funkcja `history`, przewijanie
    /// w górę): przed wiadomością `before` (`None` – najnowsze). Odpowiedź –
    /// [`Event::HistoryPage`] z tym samym `request`. Połączenie XMPP go nie zna (pomija).
    RequestHistory {
        request: u32,
        jid: String,
        before: Option<HistoryBefore>,
    },
    /// Zapis zakładki pokoju na serwerze (XEP-0402, na starszych serwerach XEP-0048); po
    /// pobraniu zakładek – bez tego nic nie robi.
    SetBookmark(Bookmark),
    /// Usunięcie zakładki pokoju `room` z serwera.
    RemoveBookmark { room: String },
    /// Program w tle (`true`: okno schowane, telefon w tle) albo na wierzchu – stan dla serwera
    /// (Client State Indication, XEP-0352): w tle serwer wstrzymuje mniej ważne strofy.
    SetInactive(bool),
    /// Strofa wpisana w konsoli (sprawdzana: [`console::parse_raw`]).
    SendRaw(String),
    /// Pobranie wizytówki; `None` – własnej.
    RequestVCard { jid: Option<String> },
    /// Zapis własnej wizytówki (pola są oczyszczane przed wysłaniem).
    PublishVCard(Box<VCard>),
    /// Pobranie listy zablokowanych (XEP-0191).
    RequestBlocklist,
    /// Zablokowanie (`block`) albo odblokowanie adresów.
    SetBlocked { jids: Vec<String>, block: bool },
    /// Wejście do pokoju (albo utworzenie nowego). `history` – ostatnie wiadomości z serwera.
    JoinRoom {
        room: String,
        nick: String,
        password: Option<Secret>,
        history: bool,
    },
    /// Wyjście z pokoju.
    LeaveRoom { room: String },
    /// Wiadomość do wszystkich w pokoju.
    SendRoomMessage { room: String, body: String },
    /// Zmiana tematu pokoju.
    SetRoomSubject { room: String, subject: String },
    /// Pobranie formularza konfiguracji pokoju (właściciel).
    RequestRoomConfig { room: String },
    /// Zapis konfiguracji: pary `(pole, wartości)` sprawdzane z pobranym formularzem. Bez
    /// pobranego formularza wysyłany jest pusty – pokój z ustawieniami domyślnymi.
    SubmitRoomConfig {
        room: String,
        answer: Vec<(String, Vec<String>)>,
    },
    /// Lista osób z daną przynależnością (zakładka „Powiązania”).
    RequestAffiliations { room: String },
    /// Nadanie przynależności (`None` – odebranie).
    SetAffiliation {
        room: String,
        jid: String,
        affiliation: Affiliation,
    },
    /// Zniszczenie pokoju (właściciel).
    DestroyRoom { room: String, reason: String },
    /// Zaproszenie do pokoju (przez pokój, XEP-0045 §7.8.2).
    InviteToRoom {
        room: String,
        jid: String,
        reason: String,
    },
    /// Zmiana hasła konta na serwerze (XEP-0077).
    ChangePassword { password: Secret },
    /// Zapytanie usługi: wersja, ostatnia aktywność, przeglądarka usług, formularz wyszukiwania
    /// albo rejestracji, wyrejestrowanie. `node` – tylko dla przeglądarki usług.
    Query {
        query: Query,
        jid: String,
        node: Option<String>,
    },
    /// Wysłanie formularza wyszukiwania ([`Query::Search`]) albo rejestracji ([`Query::Register`]);
    /// `legacy` – starszy formularz bez `jabber:x:data`.
    Submit {
        query: Query,
        jid: String,
        answer: Vec<(String, Vec<String>)>,
        legacy: bool,
    },
    /// Komenda Ad-Hoc (XEP-0050): wykonanie (`session` puste) albo kolejny krok sesji;
    /// `answer` – wypełniony formularz poprzedniego kroku.
    AdHoc {
        jid: String,
        node: String,
        session: Option<String>,
        action: AdHocAction,
        answer: Option<Vec<(String, Vec<String>)>>,
    },
    /// Pobranie awatara kontaktu o skrócie `hash` (z [`Event::AvatarHint`]): `pep` – z PEP
    /// (XEP-0084), inaczej z wizytówki (XEP-0153).
    FetchAvatar {
        jid: String,
        hash: String,
        pep: bool,
    },
    /// Ustawienie własnego awatara (PEP i wizytówka); `None` – usunięcie.
    PublishAvatar(Option<AvatarImage>),
    /// Prośba o miejsce na plik w usłudze wysyłania serwera (XEP-0363); `id` – identyfikator
    /// transferu w aplikacji, wraca w [`Event::UploadSlot`] albo [`Event::UploadFailed`].
    RequestUploadSlot {
        id: String,
        name: String,
        size: u64,
        content_type: String,
    },
    /// Wiadomość z odnośnikiem do pliku (treść = adres i `jabber:x:oob`, XEP-0066); `room` – do pokoju.
    SendAttachment { to: String, url: String, room: bool },
    /// Zdarzenie dla wtyczki protokołowej konta (API 2: polecenie wtyczki, nowe ustawienia) –
    /// nazwa i dane jak w protokole wtyczek; połączenie XMPP je pomija.
    Plugin {
        name: String,
        data: serde_json::Value,
    },
    /// Bezpośrednie przesyłanie pliku (Jingle, XEP-0234): oferta do rozmówcy `to` (adres z zasobem
    /// albo bez – wtedy zasób o najwyższym priorytecie); `transfer` – numer z aplikacji (bit 31
    /// ustawiony). Porcje – na prośbę [`Event::FileNext`], koniec – [`Event::FileEnd`].
    FileSend {
        transfer: u32,
        to: String,
        name: String,
        size: u64,
        media_type: Option<String>,
    },
    /// Porcja wysyłanego pliku (odpowiedź na [`Event::FileNext`]); pusta – błąd odczytu.
    FileChunk { transfer: u32, data: Vec<u8> },
    /// Decyzja o ofercie [`Event::FileOffer`] (wzór: okno zgody `frmTransferAuth`).
    FileAnswer { transfer: u32, accept: bool },
    /// Przerwanie transferu.
    FileCancel { transfer: u32 },
    /// Rozmowa głosowa albo wideo (XEP-0353 + Jingle RTP): zaproszenie do rozmówcy `to` (adres bez
    /// zasobu); `call` – numer z aplikacji (bit 31 ustawiony).
    CallStart { call: u32, to: String, video: bool },
    /// Odebranie rozmowy z [`Event::CallIncoming`].
    CallAccept { call: u32 },
    /// Odrzucenie (`reject`) albo zakończenie rozmowy.
    CallHangup { call: u32, reject: bool },
    /// Opis sesji z okna (WebRTC): oferta po [`Event::CallProceed`] albo odpowiedź na ofertę.
    CallSdp { call: u32, sdp: String },
    /// Kandydat ICE z okna (linia `candidate:…` i `mid` treści).
    CallCandidate {
        call: u32,
        mid: String,
        candidate: String,
    },
    /// Serwery STUN/TURN serwera konta (XEP-0215) – wynik w [`Event::CallServers`].
    CallServers { call: u32 },
    /// Powiadomienia push (XEP-0357): włączenie na serwerze konta (od razu albo po połączeniu),
    /// `None` – wyłączenie. Wynik w [`Event::Push`].
    SetPush(Option<PushTarget>),
    /// Sprawdzenie połączenia teraz (XEP-0199) – po obudzeniu przez powiadomienie push: zerwane
    /// łącze wychodzi od razu i sesja wznawia się (XEP-0198), zamiast czekać na okresowy ping.
    Ping,
    /// Zakończenie połączenia.
    Disconnect,
}

pub use session::push::{PushState, PushTarget, push_node};

/// Serwer STUN/TURN z serwera konta (XEP-0215) – dla WebRTC w oknie rozmowy.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct IceServer {
    /// `stun`, `turn` albo `turns`.
    pub kind: String,
    pub host: String,
    pub port: Option<u16>,
    /// `udp` albo `tcp`.
    pub transport: Option<String>,
    pub username: Option<String>,
    pub password: Option<String>,
}

/// Zakładka pokoju na serwerze (XEP-0402, wstecz XEP-0048) – ulubiony pokój wspólny dla
/// urządzeń konta.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Bookmark {
    /// Adres pokoju (`pokoj@usluga`, małymi literami).
    pub room: String,
    /// Nazwa na liście (pusta – adres).
    pub name: String,
    /// Pseudonim (pusty – domyślny konta).
    pub nick: String,
    /// Wejście po połączeniu.
    pub autojoin: bool,
}

/// Rozszerzenia wiadomości ponad wzór (część D etapu 8b) – każde osobno, domyślnie wyłączone
/// (zachowanie jak we wzorze: poprawka, reakcja czy wycofanie przychodzą jak zwykła wiadomość
/// z treścią zastępczą, jeśli nadawca ją dołączył).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Extras {
    /// Znaczniki „przeczytane” (XEP-0333).
    pub markers: bool,
    /// Poprawianie wiadomości (XEP-0308).
    pub corrections: bool,
    /// Odpowiedzi z cytatem (XEP-0461).
    pub replies: bool,
    /// Reakcje (XEP-0444).
    pub reactions: bool,
    /// Wycofywanie wiadomości (XEP-0424).
    pub retraction: bool,
}

/// Słuchany utwór kontaktu (XEP-0118); pola oczyszczone i przycięte, wykonawca albo tytuł
/// niepusty.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize)]
pub struct Tune {
    pub artist: String,
    pub title: String,
    /// Album albo inne źródło.
    pub source: String,
    /// Czas trwania w sekundach.
    pub length: Option<u16>,
    /// Adres utworu (tylko `http`/`https`, do [`MAX_TUNE_URI`] znaków); pusty – brak.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub uri: String,
}

/// Dodatkowe dane wiadomości z treścią.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MessageExtra {
    /// Nadawca prosi o znacznik „przeczytane” (XEP-0333).
    pub markable: bool,
    /// Odpowiedź na wiadomość o tym identyfikatorze (XEP-0461); puste – zwykła wiadomość.
    /// Cytat zastępczy jest wtedy usunięty z treści.
    pub reply_to: String,
    /// Bez powiadomienia: bez dźwięku, dymka i otwierania okna (sieć wtyczki, np. wyciszona
    /// rozmowa – akcja `message` z `silent: true`, API 3). Wiersz trafia do rozmowy i archiwum.
    pub silent: bool,
}

/// Wiadomość rozszerzona do wysłania ([`Command::SendExtra`]). Identyfikatory wiadomości to
/// `mid` z [`MessageIds`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outgoing {
    /// Odpowiedź na wiadomość `reply_to`; `quote` – fragment cytowany w treści zastępczej.
    Reply {
        body: String,
        reply_to: String,
        quote: String,
    },
    /// Nowa treść wiadomości `replaces`.
    Correction { body: String, replaces: String },
    /// Wycofanie wiadomości.
    Retraction { target: String },
    /// Cały zestaw własnych reakcji na wiadomość (pusty – wycofanie reakcji).
    Reactions {
        target: String,
        reactions: Vec<String>,
    },
    /// Przeczytane do wiadomości `target` włącznie.
    Displayed { target: String },
}

/// Najwięcej zakładek pokojów przyjmowanych z serwera.
pub const MAX_BOOKMARKS: usize = 200;

/// Stałe identyfikatory wiadomości (XEP-0359), puste – brak: `sid` – nadany przez serwer
/// konta (`stanza-id`, w archiwum serwera – identyfikator archiwum), `mid` – nadawcy
/// (`origin-id` albo `id` strofy). Po nich archiwum rozpoznaje wiadomość pobraną drugi raz.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MessageIds {
    pub sid: String,
    pub mid: String,
}

/// Najstarszy pokazany wiersz rozmowy – granica strony historii ([`Command::RequestHistory`]).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HistoryBefore {
    /// Czas wiersza (sekundy od 1970, UTC).
    pub time: i64,
    /// Identyfikator wiadomości; pusty – nieznany.
    pub id: String,
}

/// Wiadomość ze strony historii sieci wtyczki.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HistoryLine {
    pub incoming: bool,
    /// Pseudonim nadawcy w konferencji; w rozmowie – pusty.
    pub nick: String,
    pub body: String,
    pub time: i64,
    pub ids: MessageIds,
}

/// Obrazek własnego awatara (sprawdzany przed wysłaniem: rodzaj i limit).
#[derive(Debug, Clone)]
pub struct AvatarImage {
    pub data: Vec<u8>,
    pub width: u16,
    pub height: u16,
}

/// Rodzaj zapytania usługi.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Query {
    Version,
    LastActivity,
    /// Czas u kontaktu (XEP-0202).
    Time,
    DiscoInfo,
    DiscoItems,
    Search,
    Register,
    Unregister,
}

/// Akcja komendy Ad-Hoc (XEP-0050).
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AdHocAction {
    Execute,
    Next,
    Prev,
    Complete,
    Cancel,
}

/// Stan sesji komendy Ad-Hoc.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum AdHocStatus {
    Executing,
    Completed,
    Canceled,
}

/// Uwaga z odpowiedzi komendy: `kind` – `info`, `warn` albo `error`.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct AdHocNote {
    pub kind: String,
    pub text: String,
}

/// Tożsamość usługi z przeglądarki usług (XEP-0030).
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct Identity {
    pub category: String,
    pub kind: String,
    pub name: String,
}

/// Pozycja przeglądarki usług.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct DiscoItem {
    pub jid: String,
    pub node: Option<String>,
    pub name: String,
}

/// Wyniki wyszukiwania: kolumny (pole, nazwa) i wiersze w kolejności kolumn.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize)]
pub struct SearchResults {
    pub columns: Vec<(String, String)>,
    pub rows: Vec<Vec<String>>,
}

/// Zdarzenia połączenia.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    /// Zapytanie IQ do nas w przestrzeni wtyczki (API 3) – odpowiedź przez
    /// [`Command::PluginIqReply`] z tym samym `key`.
    PluginIq {
        key: u64,
        from: String,
        set: bool,
        payload: XmlElement,
    },
    /// Wynik [`Command::PluginIq`]: element odpowiedzi (`None` – pusta) albo warunek błędu
    /// (np. „service-unavailable”, „bad-request” – zapytanie odrzucone przed wysłaniem).
    PluginIqResult {
        request: u64,
        result: Result<Option<XmlElement>, String>,
    },
    /// Element z przestrzeni wtyczki w wiadomości (`presence: false`) albo obecności.
    PluginExtension {
        from: String,
        presence: bool,
        payload: XmlElement,
    },
    /// Trwa próba połączenia (także po utracie połączenia).
    Connecting,
    /// Próba się nie udała; kolejna za `retry_in`.
    Retrying { reason: String, retry_in: Duration },
    /// Serwer odrzucił hasło albo nazwę – połączenie zakończone, bez ponawiania.
    AuthFailed { reason: String },
    /// Serwer zakończył połączenie, bo inne połączenie konta użyło tego samego zasobu – konto
    /// rozłączone, bez ponawiania (jak AQQ). `reason` – tekst serwera z błędu, może być pusty.
    ResourceConflict { reason: String },
    /// Certyfikat serwera nie przeszedł weryfikacji i nie jest zaufany – połączenie zakończone,
    /// decyzja należy do użytkownika (okno certyfikatu).
    CertificateUntrusted(Box<CertInfo>),
    /// Zalogowano; `jid` – pełny adres nadany przez serwer.
    Online { jid: String },
    /// Połączenie zerwane, ale sesję da się wznowić (Stream Management, XEP-0198): lista
    /// kontaktów i pokoje zostają, wiadomości czekają w kolejce. Po nieudanym wznowieniu
    /// przychodzi [`Event::Connecting`] i nowe [`Event::Online`].
    Suspended,
    /// Sesję wznowiono bez utraty stanu; `jid` – pełny adres jak w [`Event::Online`].
    Resumed { jid: String },
    /// Pełna lista kontaktów (po zalogowaniu).
    Roster(Vec<Contact>),
    /// Nowa wersja listy kontaktów (XEP-0237): cała lista do zapamiętania i podania w
    /// [`Config::roster`] przy następnym połączeniu.
    RosterCache(RosterCache),
    /// Zmiana jednego wpisu listy przysłana przez serwer; `None` – kontakt usunięty.
    RosterChanged {
        jid: String,
        contact: Option<Contact>,
    },
    /// Własny stan konta zmieniony w innym programie (sieć wtyczki, akcja `own-status`, API 3):
    /// program pokazuje go jako stan konta bez wysyłania go z powrotem do sieci.
    OwnStatus {
        availability: Availability,
        status: String,
    },
    /// Stan innego połączenia własnego konta (zasobu); `Unavailable` – połączenie się skończyło.
    OwnResource {
        resource: String,
        availability: Availability,
        status: String,
    },
    /// Stan kontaktu (jednego zasobu). `priority` – priorytet obecności zasobu (RFC 6121
    /// §4.7.2.3, -128..127; brak w strofie = 0).
    Presence {
        jid: String,
        resource: String,
        availability: Availability,
        status: String,
        priority: i8,
    },
    /// Wiadomość od kontaktu. `truncated` – treść przycięto do limitu. `sent` – czas wysłania
    /// (sekundy od 1970, UTC) z wiadomości doręczonej z opóźnieniem (XEP-0203), gdy jest wiarygodny.
    Message {
        from: String,
        resource: String,
        body: String,
        truncated: bool,
        sent: Option<i64>,
        ids: MessageIds,
        extra: MessageExtra,
    },
    /// Wiadomość wysłana z innego połączenia własnego konta – kopia od serwera (carbons,
    /// XEP-0280). `to` jak `from` w [`Event::Message`]: kontakt bez zasobu albo „pokój/pseudonim”.
    MessageSent {
        to: String,
        body: String,
        ids: MessageIds,
        extra: MessageExtra,
    },
    /// Rozmówca przeczytał wiadomość `id` i wcześniejsze (XEP-0333; tylko z włączonymi
    /// znacznikami, [`Extras::markers`]).
    Displayed { from: String, id: String },
    /// Rozmowę z `peer` (kontakt albo pokój) przeczytano w innym programie na tym koncie –
    /// znika jej znacznik nieprzeczytanych; sieci zwrotnie nic nie zgłaszamy.
    ReadElsewhere { peer: String },
    /// Poprawiona wiadomość `replaces` (XEP-0308, [`Extras::corrections`]); `incoming` – od
    /// rozmówcy, inaczej z innego połączenia własnego konta. `peer` jak `from` w [`Event::Message`].
    Corrected {
        peer: String,
        incoming: bool,
        replaces: String,
        body: String,
    },
    /// Wycofana wiadomość `id` (XEP-0424, [`Extras::retraction`]).
    Retracted {
        peer: String,
        incoming: bool,
        id: String,
    },
    /// Reakcje nadawcy na wiadomość `id` – cały jego zestaw, pusty – wycofane (XEP-0444,
    /// [`Extras::reactions`]).
    Reacted {
        peer: String,
        incoming: bool,
        id: String,
        reactions: Vec<String>,
    },
    /// Wiadomość z archiwum serwera (MAM, XEP-0313) – aplikacja dopisuje ją do archiwum, jeśli
    /// jej tam nie ma (po `ids`). `peer` jak `from` w [`Event::Message`]; `time` – czas wysłania.
    ArchivedMessage {
        peer: String,
        incoming: bool,
        resource: String,
        body: String,
        time: i64,
        ids: MessageIds,
    },
    /// Koniec synchronizacji z archiwum serwera: `last` – punkt dla następnej (identyfikator
    /// archiwum); `ok` – `false`, gdy serwer nie ma archiwum albo odmówił.
    ArchiveSynced { last: Option<String>, ok: bool },
    /// Strona historii na prośbę [`Command::RequestHistory`]: wiadomości od najstarszej i czy są
    /// jeszcze starsze; błąd – powód dla użytkownika.
    HistoryPage {
        request: u32,
        result: Result<(Vec<HistoryLine>, bool), String>,
    },
    /// Zakładki pokojów na serwerze – cała lista, po pobraniu i po każdej zmianie (także
    /// z innego urządzenia).
    Bookmarks { rooms: Vec<Bookmark> },
    /// Rozmówca prosi o uwagę (XEP-0224).
    Attention { from: String },
    /// Rozmówca potwierdził doręczenie wiadomości o identyfikatorze `id` (XEP-0184).
    Delivered { from: String, id: String },
    /// Rozmówca pisze, przerwał pisanie, zamknął rozmowę…
    ChatState {
        from: String,
        resource: String,
        state: ChatState,
    },
    /// Kontakt prosi o autoryzację (zgodę na widzenie naszego stanu); `nick` – pseudonim
    /// podany w prośbie (XEP-0172), podpowiedź nazwy przy dodawaniu.
    AuthorizationRequest { from: String, nick: Option<String> },
    /// Pseudonim kontaktu opublikowany w PEP (XEP-0172); `None` – wycofany.
    Nick { jid: String, nick: Option<String> },
    /// Utwór, którego słucha kontakt (XEP-0118, PEP); `None` – przestał słuchać.
    Tune { jid: String, tune: Option<Tune> },
    /// Kontakt cofnął albo odrzucił naszą autoryzację.
    AuthorizationRevoked { from: String },
    /// Strofa wysłana albo odebrana – tylko przy otwartej konsoli, hasła zamaskowane.
    Xml { incoming: bool, xml: String },
    /// Wizytówka (`jid` `None` – własna); pusta, gdy kontakt jej nie ma.
    VCard {
        jid: Option<String>,
        card: Box<VCard>,
    },
    /// Serwer zapisał własną wizytówkę.
    VCardSaved,
    /// Lista zablokowanych.
    Blocklist(Vec<String>),
    /// Zmiana listy zablokowanych przysłana przez serwer; `all` – odblokowano wszystkich.
    BlocklistChanged {
        blocked: Vec<String>,
        unblocked: Vec<String>,
        all: bool,
    },
    /// Weszliśmy do pokoju jako `nick`; `created` – pokój właśnie powstał (czeka na konfigurację).
    RoomJoined {
        room: String,
        nick: String,
        created: bool,
    },
    /// Uczestnik wszedł, zmienił stan albo wyszedł (`removed`); `new_nick` – zmiana pseudonimu.
    Occupant {
        room: String,
        occupant: Occupant,
        removed: bool,
        new_nick: Option<String>,
    },
    /// Nie jesteśmy już w pokoju (wyjście, wyrzucenie, zakaz, zniszczenie); `reason` – dla okna.
    RoomLeft { room: String, reason: String },
    /// Pokój odmówił (wejścia, wiadomości, zmiany) – tekst dla okna.
    RoomError { room: String, text: String },
    /// Wejście do pokoju odrzucone z braku hasła albo przez złe hasło (`not-authorized`): `nick` –
    /// pseudonim, z którym próbowaliśmy, `text` – opis błędu z tekstem serwera.
    RoomPasswordRequired {
        room: String,
        nick: String,
        text: String,
    },
    /// Wiadomość w pokoju; `nick` pusty – od samego pokoju; `time` – z serwera (historia).
    RoomMessage {
        room: String,
        nick: String,
        body: String,
        time: Option<i64>,
        truncated: bool,
        /// Identyfikator wiadomości w sieci wtyczki (`id` akcji `room-message`); XMPP – pusty.
        ids: MessageIds,
    },
    /// Temat pokoju (`nick` – kto zmienił; pusty – pokój).
    RoomSubject {
        room: String,
        nick: String,
        subject: String,
    },
    /// Formularz konfiguracji pokoju.
    RoomConfig { room: String, form: Box<Form> },
    /// Serwer przyjął konfigurację.
    RoomConfigSaved { room: String },
    /// Lista przynależności jednego rodzaju.
    RoomAffiliations {
        room: String,
        affiliation: Affiliation,
        jids: Vec<String>,
    },
    /// Drzewo kanałów sieci z wtyczki (funkcja `channels`, od 0.9.5) – całe, zastępuje poprzednie.
    Channels {
        nodes: Vec<hejka_core::channels::Node>,
    },
    /// Zaproszenie do pokoju.
    RoomInvitation {
        room: String,
        from: String,
        reason: String,
        password: Option<String>,
    },
    /// Serwer zmienił hasło konta.
    PasswordChanged,
    /// Wersja programu kontaktu (XEP-0092).
    SoftwareVersion {
        jid: String,
        name: String,
        version: String,
        os: String,
    },
    /// Czas u kontaktu (XEP-0202): czas UTC (sekundy od 1970) i przesunięcie strefy w sekundach.
    EntityTime { jid: String, utc: i64, offset: i32 },
    /// Ostatnia aktywność (XEP-0012): sekundy od aktywności (albo od rozłączenia) i opis.
    LastActivity {
        jid: String,
        seconds: Option<u64>,
        status: String,
    },
    /// Informacje o usłudze (XEP-0030).
    DiscoInfo {
        jid: String,
        node: Option<String>,
        identities: Vec<Identity>,
        features: Vec<String>,
        /// Dane rozszerzone (XEP-0128): pole formularza → pierwsza wartość, np.
        /// `muc#roominfo_occupants` (liczba osób w pokoju).
        extended: Vec<(String, String)>,
    },
    /// Pozycje usługi (XEP-0030).
    DiscoItems {
        jid: String,
        node: Option<String>,
        items: Vec<DiscoItem>,
    },
    /// Formularz wyszukiwania (XEP-0055).
    SearchForm {
        service: String,
        form: Box<Form>,
        legacy: bool,
    },
    /// Wyniki wyszukiwania.
    SearchResults {
        service: String,
        results: Box<SearchResults>,
    },
    /// Formularz rejestracji w usłudze (XEP-0077); `registered` – konto już jest.
    RegistrationForm {
        service: String,
        form: Box<Form>,
        registered: bool,
        legacy: bool,
    },
    /// Usługa przyjęła rejestrację.
    Registered { service: String },
    /// Usługa usunęła rejestrację.
    Unregistered { service: String },
    /// Zapytanie usługi się nie udało.
    QueryFailed {
        jid: String,
        query: Query,
        reason: String,
    },
    /// Odpowiedź komendy Ad-Hoc: stan sesji, dozwolone akcje (poza wykonaniem i anulowaniem),
    /// akcja domyślna, uwagi i formularz kolejnego kroku albo wyniku.
    AdHoc {
        jid: String,
        node: String,
        session: Option<String>,
        status: AdHocStatus,
        actions: Vec<AdHocAction>,
        default: Option<AdHocAction>,
        notes: Vec<AdHocNote>,
        form: Option<Box<Form>>,
    },
    /// Stan powiadomień push konta (XEP-0357) po [`Command::SetPush`] albo po połączeniu.
    Push(PushState),
    /// Komenda Ad-Hoc się nie udała.
    AdHocFailed {
        jid: String,
        node: String,
        reason: String,
    },
    /// Kontakt (albo własne konto) ogłosił awatar o skrócie `hash` (`None` – brak awatara);
    /// `pep` – z PEP. Aplikacja pobiera obrazek ([`Command::FetchAvatar`]), jeśli go nie ma.
    AvatarHint {
        jid: String,
        hash: Option<String>,
        pep: bool,
    },
    /// Obrazek awatara (sprawdzony; `hash` – SHA-1 policzony z bajtów).
    Avatar {
        jid: String,
        hash: String,
        data: Vec<u8>,
    },
    /// Serwer zapisał własny awatar.
    AvatarPublished,
    /// Serwer konta ma usługę wysyłania plików (`max_size` – limit w bajtach, jeśli podany).
    UploadService { jid: String, max_size: Option<u64> },
    /// Miejsce na plik: `put` – adres wysłania z nagłówkami, `get` – adres dla rozmówcy.
    UploadSlot {
        id: String,
        put: String,
        get: String,
        headers: Vec<(String, String)>,
    },
    /// Nie dostaliśmy miejsca na plik.
    UploadFailed { id: String, reason: String },
    /// Rozmówca chce wysłać plik bezpośrednio (Jingle albo SI); odpowiedź – [`Command::FileAnswer`].
    /// `size` 0 – nieznany. Nazwa oczyszczona, rozmiar do 1 GiB.
    FileOffer {
        transfer: u32,
        from: String,
        name: String,
        size: u64,
    },
    /// Odebrana porcja pliku (po kolei).
    FileData { transfer: u32, data: Vec<u8> },
    /// Prośba o porcję wysyłanego pliku od bajtu `offset`, do `max` bajtów.
    FileNext {
        transfer: u32,
        offset: u64,
        max: usize,
    },
    /// Koniec transferu: sukces albo powód („odrzucony”, „przerwany” – przez użytkownika).
    FileEnd {
        transfer: u32,
        result: Result<(), String>,
    },
    /// Rozmówca dzwoni (`video` – z obrazem); odpowiedź – [`Command::CallAccept`] albo
    /// [`Command::CallHangup`].
    CallIncoming {
        call: u32,
        from: String,
        video: bool,
    },
    /// Rozmówca odebrał – okno tworzy ofertę ([`Command::CallSdp`]).
    CallProceed { call: u32 },
    /// Opis sesji rozmówcy dla WebRTC: oferta (`offer`) albo odpowiedź.
    CallRemoteSdp { call: u32, sdp: String, offer: bool },
    /// Kandydat ICE rozmówcy.
    CallCandidate {
        call: u32,
        mid: String,
        candidate: String,
    },
    /// Serwery STUN/TURN (może być pusta lista).
    CallServers { call: u32, servers: Vec<IceServer> },
    /// Rozmowa zakończona (powód do pokazania).
    CallEnded { call: u32, reason: String },
    /// Błąd, który nie kończy połączenia.
    Error(String),
    /// Połączenie zakończone (na polecenie albo po [`Event::AuthFailed`]).
    Closed,
}

/// Uchwyt do wysyłania poleceń. Zamknięcie wszystkich uchwytów kończy połączenie.
#[derive(Debug, Clone)]
pub struct Handle {
    tx: mpsc::UnboundedSender<Command>,
}

impl Handle {
    /// Uchwyt z kanałem poleceń dla połączenia, które obsługuje kto inny niż ta skrzynka
    /// (wtyczka protokołowa w `hejka-wasm`) – aplikacja steruje nim tak samo jak kontem XMPP.
    pub fn channel() -> (Self, mpsc::UnboundedReceiver<Command>) {
        let (tx, rx) = mpsc::unbounded_channel();
        (Self { tx }, rx)
    }

    /// Wysyła polecenie; `false`, gdy połączenie już się zakończyło.
    pub fn send(&self, cmd: Command) -> bool {
        self.tx.send(cmd).is_ok()
    }
}

/// Uruchamia połączenie na bieżącym środowisku tokio.
pub fn spawn(cfg: Config) -> Result<(Handle, mpsc::UnboundedReceiver<Event>), ConfigError> {
    let cfg = cfg.validate()?;
    connect::install_crypto_provider();
    let (cmd_tx, cmd_rx) = mpsc::unbounded_channel();
    let (ev_tx, ev_rx) = mpsc::unbounded_channel();
    let stream = connect::stanza_stream(&cfg)?;
    tokio::spawn(session::run(stream, cfg, cmd_rx, ev_tx));
    Ok((Handle { tx: cmd_tx }, ev_rx))
}

/// Identyfikator wiadomości nadawany przez aplikację: 1–64 znaki `A-Z a-z 0-9 - _ .`.
pub fn valid_message_id(id: &str) -> bool {
    (1..=64).contains(&id.len())
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
}

#[cfg(test)]
mod tests {
    #[test]
    fn message_ids_are_checked() {
        assert!(super::valid_message_id("hk1a2b-3.x_y"));
        for bad in ["", "zły id", "a<b", &"x".repeat(65)] {
            assert!(!super::valid_message_id(bad), "{bad}");
        }
    }

    use super::*;

    fn cfg(server: Server, security: Security) -> Config {
        Config {
            jid: "Jan@Example.org".into(),
            password: Secret::new("x".into()).unwrap(),
            resource: "Hejka".into(),
            priority: 0,
            server,
            security,
            network: Network::default(),
            roster: None,
        }
    }

    #[test]
    fn validate_normalizes() {
        let host = Server::Host {
            host: "XMPP.Example.org".into(),
            port: 5222,
        };
        let c = cfg(host, Security::StartTls).validate().unwrap();
        assert_eq!(c.jid, "Jan@example.org");
        assert_eq!(
            c.server,
            Server::Host {
                host: "xmpp.example.org".into(),
                port: 5222
            }
        );
        let v6 = Server::Host {
            host: "[::1]".into(),
            port: 5222,
        };
        assert!(cfg(v6, Security::PlainLocal).validate().is_ok());
    }

    #[test]
    fn plaintext_only_to_local_server() {
        assert!(cfg(Server::Auto, Security::PlainLocal).validate().is_err());
        let remote = Server::Host {
            host: "example.org".into(),
            port: 5222,
        };
        assert!(cfg(remote, Security::PlainLocal).validate().is_err());
        let local = Server::Host {
            host: "127.0.0.1".into(),
            port: 15222,
        };
        assert!(cfg(local, Security::PlainLocal).validate().is_ok());
    }

    #[test]
    fn rejects_bad_config() {
        let mut c = cfg(Server::Auto, Security::StartTls);
        c.password = Secret::default();
        assert!(c.validate().is_err());
        let zero = Server::Host {
            host: "example.org".into(),
            port: 0,
        };
        assert!(cfg(zero, Security::StartTls).validate().is_err());
        let mut c = cfg(Server::Auto, Security::StartTls);
        c.resource = String::new();
        assert!(c.validate().is_err());
    }
}
