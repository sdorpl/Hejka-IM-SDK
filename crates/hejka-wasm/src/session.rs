//! Sesja konta obsługiwana przez wtyczkę protokołową. Działa jak połączenie z `hejka-xmpp`:
//! aplikacja dostaje [`Handle`] na polecenia i kanał [`Event`]ów, więc lista, rozmowy,
//! archiwum i powiadomienia działają bez osobnego kodu. Tu – tłumaczenie poleceń na zdarzenia
//! wtyczki, akcji wtyczki na zdarzenia konta oraz gniazda i zegary, które wtyczka zamawia.
//!
//! Granica danych: akcje wtyczki są obce. Gniazda – tylko do hostów i portów z opisu wtyczki
//! (`network` w `addon.json`) albo do serwera wpisanego przez użytkownika w koncie; bez
//! szyfrowania – tylko tam, gdzie opis na to pozwala, albo do serwera na tym komputerze.
//! Identyfikatory kontaktów, nazwy, opisy i treści są sprawdzane i przycinane.
//!
//! Wersje protokołu: moduł dostaje wiadomości w wersji ze swojego opisu (`plugin.api`).
//! API 1 – połączenie, cała lista, stany, wiadomości i pisanie. API 2 dodaje zdarzenia zmian
//! listy z okien programu, prośby o dodanie, blokowanie, „Niewidoczny”, polecenia i ustawienia
//! oraz akcje zmian jednego kontaktu, wiadomości z innych urządzeń i zaległe, awatary,
//! powiadomienia, dane wtyczki ([`PluginHost`]), pobieranie przez HTTPS (`http-get`; zwykłe
//! HTTP – tylko z hostów oznaczonych w opisie jako `plain`) i katalog sieci ([`directory`]).
//! API 3 dodaje okna dialogowe wtyczki ([`Dialog`]: akcje `dialog`, `dialog-close`, zdarzenie
//! `dialog-reply`), identyfikatory wiadomości z potwierdzeniami (`message-ack`, `message-error`)
//! i prośbę o uwagę w obie strony (`attention`) oraz zaczepy – wiadomości między wtyczkami
//! (`hook-register`, `hook-send`, zdarzenie `hook`) i zapis nowego hasła konta
//! (`account-password` – hasło wpisane w oknie wtyczki albo z sieci po potwierdzeniu w oknie), wizytówki (`vcard-get`, `vcard`)
//! konferencje sieci ([`rooms`], funkcja `rooms` w `protocol.features`), obrazki w wiadomościach
//! ([`images`], funkcja `images`), przesyłanie plików ([`files`], funkcja `files`) i żądania
//! HTTP do usług sieci ([`httpreq`]: `http-request` – metoda, nagłówki, treść, kod odpowiedzi)
//! i pary kluczy liczone przez program ([`keypair`]: `keypair-create`, `keypair-decrypt`,
//! `keypair-drop`; klucz prywatny nie trafia do wtyczki). Od programu 0.9.4: losowość systemu
//! (`entropy` w `start` i `connect`, `random-get`), czas programu w każdej wiadomości (`time`),
//! WebSocket prowadzony przez program ([`ws`]), ciasteczka sesji ([`cookies`]), własne nagłówki
//! (`plugin.headers`), magazyn konta ([`store`]), `PATCH` w `http-request` oraz identyfikatory,
//! poprawki, wycofania, reakcje, odpowiedzi, historia z sieci i stan własny ([`changes`]) oraz
//! sygnalizacja rozmów głosowych i wideo ([`calls`], funkcja `calls`).

mod calls;
mod changes;
mod cookies;
mod dialog;
mod directory;
mod files;
mod history;
mod httpreq;
mod images;
mod keypair;
mod lan;
mod media;
mod open;
mod room_list;
mod rooms;
mod store;
mod userfile;
mod ws;

pub use open::Open;
pub use userfile::MAX_USER_FILE;

pub use dialog::Dialog;
/// Przyciski okna wtyczki, najwięcej pól i najdłuższa wartość pola (sprawdza też program).
pub use dialog::{
    BUTTONS as DIALOG_BUTTONS, FIELD_MAX as DIALOG_FIELD_MAX, MAX_FIELDS as DIALOG_MAX_FIELDS,
};
/// Limity przesyłania plików sieci wtyczki (numery transferów programu od `OUT_BASE`).
pub use files::{CHUNK as FILE_CHUNK, MAX_FILE, MAX_TRANSFERS, OUT_BASE as FILE_OUT_BASE};
/// Limity obrazków w wiadomości sieci wtyczki.
pub use images::{MAX_IMAGE, MAX_IMAGES};
/// Limity konferencji sieci wtyczki (pokoje sesji, zaproszenia, uczestnicy w akcji).
pub use rooms::{MAX_INVITES as ROOM_MAX_INVITES, MAX_PARTICIPANTS, MAX_ROOMS};
/// Limity magazynu konta (`store-*`, API 3, od 0.9.4).
pub use store::{
    MAX_KEYS as STORE_MAX_KEYS, MAX_TOTAL as STORE_MAX_TOTAL, MAX_VALUE as STORE_MAX_VALUE,
};
/// Największa wiadomość WebSocket (`ws-*`, API 3, od 0.9.4).
pub use ws::MAX_MESSAGE as WS_MAX_MESSAGE;

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::Arc;
use std::time::Duration;

use base64::Engine;
use base64::engine::general_purpose::STANDARD as B64;
use hejka_core::account::Secret;
use hejka_core::contact::{
    self, Availability, ChatState, Contact, MAX_CONTACTS, Subscription, clean_message, clean_status,
};
use hejka_xmpp::stream::{self, OpenError};
use hejka_xmpp::{Command, Event, Handle, Network};
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::sync::mpsc;
use tokio::time::Instant;

use crate::sandbox::{API, Instance, Limits, MIN_API, PluginError};

/// Najwięcej gniazd jednej sesji naraz.
pub const MAX_SOCKETS: usize = 4;
/// Najwięcej zegarów jednej sesji.
pub const MAX_TIMERS: usize = 16;
/// Najwięcej pobrań HTTP jednej sesji naraz (API 2; od 0.8.3 – 8, żeby usługi sieci miały
/// miejsce obok pobrań awatarów).
pub const MAX_HTTP: usize = 8;
/// Największy własny awatar dla wtyczki (`avatar-set`) – jak w oknie awatara programu.
pub const MAX_OWN_AVATAR: usize = 100 * 1024;
/// Domyślny i największy rozmiar odpowiedzi `http-get` (bajty).
pub const HTTP_DEFAULT: usize = 256 * 1024;
pub const HTTP_MAX: usize = 1024 * 1024;
/// Największa treść `http-post` (bajty) i jej domyślny typ.
pub const HTTP_POST_MAX: usize = 64 * 1024;
const POST_TYPE: &str = "text/plain; charset=utf-8";
/// Kawałek danych z gniazda przekazywany wtyczce.
const READ_CHUNK: usize = 64 * 1024;
/// Najdłuższy tekst komunikatu wtyczki (błąd, powód rozłączenia).
const MAX_REASON: usize = 300;
/// Najdłuższy tytuł i treść powiadomienia wtyczki (znaki).
const MAX_NOTIFY_TITLE: usize = 120;
const MAX_NOTIFY_TEXT: usize = 400;
/// Najkrótsza przerwa między powiadomieniami wtyczki – częstsze czekają w kolejce.
const NOTIFY_GAP: Duration = Duration::from_secs(1);
/// Najwięcej powiadomień w kolejce; następne dołączają się do ostatniego (nic nie przepada).
const NOTIFY_QUEUE: usize = 8;
/// Jak długo okno wtyczki zostaje otwarte po przycisku z `keep`, czekając na następne okno.
const KEEP_WAIT: Duration = Duration::from_secs(10);
/// Najdłuższy klucz danych wtyczki (sprawdza go też program).
const MAX_STORAGE_KEY: usize = 64;
/// Czas wiadomości zaległej: nie starszy niż 2000-01-01 i nie z przyszłości (z zapasem 5 min).
const MIN_TIME: i64 = 946_684_800;
const FUTURE_SLACK: i64 = 300;

/// Usługi programu dla wtyczki protokołowej API 2, których nie da się zrobić w samej sesji:
/// powiadomienie w oknie programu i trwałe dane wtyczki. Program sprawdza uprawnienia
/// (`notify`, `storage`) i limity; `Err` – tekst do dziennika.
pub trait PluginHost: Send + Sync {
    fn notify(&self, title: &str, text: &str) -> Result<(), String>;
    fn storage_get(&self, key: &str) -> Result<Option<String>, String>;
    fn storage_set(&self, key: &str, value: Option<String>) -> Result<(), String>;
    /// Okno dialogowe wtyczki (API 3): `Some` – pokaż albo odśwież okno tej sesji, `None` –
    /// zamknij je. Odpowiedź wraca poleceniem [`Command::Plugin`] `dialog-reply`.
    fn dialog(&self, dialog: Option<&Dialog>) -> Result<(), String> {
        let _ = dialog;
        Err("okna wtyczki niedostępne".into())
    }
    /// Nowe hasło konta tej sesji (API 3, `account-password`) do magazynu haseł programu – sesja
    /// przekazuje tylko hasło wpisane przez użytkownika w polu hasła okna wtyczki.
    fn account_password(&self, password: Secret) -> Result<(), String> {
        let _ = password;
        Err("zmiana hasła niedostępna".into())
    }
    /// Zaczep (API 3, jak `hook-register` wtyczek JS): wtyczka chce dostawać wiadomości `name`.
    /// Nazwę i limity sprawdza program.
    fn hook_register(&self, name: &str) -> Result<(), String> {
        let _ = name;
        Err("zaczepy niedostępne".into())
    }
    /// Wiadomość do zaczepionych wtyczek (`hook-send`); wynik – ich liczba.
    fn hook_send(&self, name: &str, data: Value) -> Result<usize, String> {
        let _ = (name, data);
        Err("zaczepy niedostępne".into())
    }
    /// Obrazek z wiadomości (API 3, `images`), sprawdzony przez sesję, do zapisu pod nazwą `name`
    /// (`<SHA-1>.<rozszerzenie>`, [`hejka_core::media::is_chat_image_name`]); ten sam plik może
    /// przyjść kilka razy.
    fn save_image(&self, name: &str, data: &[u8]) -> Result<(), String> {
        let _ = (name, data);
        Err("obrazki niedostępne".into())
    }
    /// Obrazek albo nagranie pobrane z odnośnika `media` wiadomości od `from` (API 3, `files`):
    /// program rozpoznaje rodzaj po zawartości i pokazuje go w rozmowie; inny plik – `Err`.
    fn chat_media(&self, from: &str, name: &str, data: &[u8]) -> Result<(), String> {
        let _ = (from, name, data);
        Err("pliki niedostępne".into())
    }
    /// Plik od kontaktu `from` (API 3, `files`) – program pyta użytkownika i odpowiada poleceniem
    /// [`Command::Plugin`] `file-answer`. Nazwa oczyszczona, rozmiar w limicie.
    fn file_offer(&self, transfer: u32, from: &str, name: &str, size: u64) -> Result<(), String> {
        let _ = (transfer, from, name, size);
        Err("pliki niedostępne".into())
    }
    /// Kolejna porcja przyjmowanego pliku (sesja pilnuje rozmiaru); `Err` przerywa transfer.
    fn file_data(&self, transfer: u32, data: &[u8]) -> Result<(), String> {
        let _ = (transfer, data);
        Err("pliki niedostępne".into())
    }
    /// Porcja wysyłanego pliku od bajtu `offset`, najwyżej `max` bajtów.
    fn file_read(&self, transfer: u32, offset: u64, max: usize) -> Result<Vec<u8>, String> {
        let _ = (transfer, offset, max);
        Err("pliki niedostępne".into())
    }
    /// Koniec transferu: plik odebrany / wysłany albo błąd (także odmowa i przerwanie).
    fn file_end(&self, transfer: u32, result: Result<(), String>) {
        let _ = (transfer, result);
    }
    /// Zapis tekstu wtyczki (API 3, `save-file`) w miejscu wybranym przez użytkownika w oknie
    /// „Zapisz jako” (`name` – proponowana nazwa, oczyszczona). Wynik wraca poleceniem
    /// [`Command::Plugin`] `save-file-reply` (`request`, `saved`, `error`).
    fn save_file(&self, request: u32, name: &str, text: &str) -> Result<(), String> {
        let _ = (request, name, text);
        Err("pliki użytkownika niedostępne".into())
    }
    /// Wybór pliku przez użytkownika (API 3, `open-file`); treść wraca poleceniem
    /// [`Command::Plugin`] `open-file-reply` (`request`, `name`, `data` w base64 albo `error`;
    /// bez `data` i `error` – rezygnacja).
    fn open_file(&self, request: u32, title: &str) -> Result<(), String> {
        let _ = (request, title);
        Err("pliki użytkownika niedostępne".into())
    }
    /// Strona w przeglądarce albo okno programu dla kontaktu tej sieci (API 3, `open-url`,
    /// `open`) – sesja przepuszcza je tylko po poleceniu użytkownika ([`Open`]).
    fn open(&self, target: &Open) -> Result<(), String> {
        let _ = target;
        Err("okna programu niedostępne".into())
    }
    /// Wpis albo źródło w widoku „Powiadomienia” (API 3, `news-source`, `news-item`, od 0.9.3) –
    /// argumenty i uprawnienie `news` sprawdza program (te same zasady co dla wtyczek JS).
    fn news(&self, name: &str, args: &Value) -> Result<(), String> {
        let _ = (name, args);
        Err("widok powiadomień niedostępny".into())
    }
    /// Stan konta tej sesji na stronie wtyczki w oknie „Dodatki” (API 3, `info`, program 0.8.5):
    /// pary napis – wartość, sprawdzone przez sesję; pusta lista – bez stanu.
    fn info(&self, rows: &[(String, String)]) -> Result<(), String> {
        let _ = rows;
        Ok(())
    }
}

/// Najwięcej wierszy stanu wtyczki (`info`) i ich długości.
pub const MAX_INFO_ROWS: usize = 12;
pub const MAX_INFO_LABEL: usize = 64;
pub const MAX_INFO_VALUE: usize = 200;

/// Wiersze akcji `info`: `{"rows": [["napis", "wartość"], …]}` – teksty bez znaków sterujących,
/// z limitami; pusty napis – błąd.
pub fn info_rows(args: &Value) -> Result<Vec<(String, String)>, String> {
    let rows = args
        .get("rows")
        .and_then(Value::as_array)
        .ok_or("brak „rows”")?;
    if rows.len() > MAX_INFO_ROWS {
        return Err(format!("najwięcej {MAX_INFO_ROWS} wierszy „info”"));
    }
    rows.iter()
        .map(|r| {
            let (Some(l), Some(v)) = (
                r.get(0).and_then(Value::as_str),
                r.get(1).and_then(Value::as_str),
            ) else {
                return Err("wiersz „info”: para [napis, wartość]".to_owned());
            };
            let l = contact::clean_text(l, MAX_INFO_LABEL);
            if l.is_empty() {
                return Err("wiersz „info”: pusty napis".to_owned());
            }
            Ok((l, contact::clean_text(v, MAX_INFO_VALUE)))
        })
        .collect()
}

/// Dozwolony cel połączenia: host (dokładnie albo `*.domena` – poddomeny) i port.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Allow {
    pub host: String,
    pub port: u16,
    /// Połączenie bez szyfrowania dozwolone (np. zapytanie HTTP do katalogu serwerów).
    pub plain: bool,
}

impl Allow {
    fn matches(&self, host: &str, port: u16) -> bool {
        if port != self.port {
            return false;
        }
        match self.host.strip_prefix("*.") {
            Some(suffix) => host
                .strip_suffix(suffix)
                .is_some_and(|rest| rest.ends_with('.') && rest.len() > 1),
            None => host == self.host,
        }
    }
}

/// Dane sesji.
#[derive(Clone)]
pub struct Config {
    /// Identyfikator, nazwa i wersja wtyczki (dla wtyczki i komunikatów).
    pub plugin: String,
    pub name: String,
    pub version: String,
    pub module: Arc<Vec<u8>>,
    /// Domena adresów sieci (np. `gg` – kontakt `12345@gg`).
    pub domain: String,
    /// Identyfikator konta w sieci (część przed `@`).
    pub login: String,
    pub password: Secret,
    /// Serwer wpisany przez użytkownika (zamiast domyślnego wtyczki).
    pub server: Option<(String, u16)>,
    pub allow: Vec<Allow>,
    pub network: Network,
    /// Wartości pól ustawień wtyczki.
    pub settings: Value,
    pub limits: Limits,
    /// Wersja API modułu z opisu wtyczki (1–3).
    pub api: u64,
    /// Hosty dla `http-get` (`plugin.http`: nazwa dokładna albo `*.domena`); puste – bez HTTP
    /// (także gdy uprawnienie `http` odebrano).
    pub http: Vec<String>,
    /// Hosty z `http`, z których wolno pobierać także bez szyfrowania (`http://`; w opisie
    /// `{"host": …, "plain": true}`, tylko wtyczki protokołowe).
    pub http_plain: Vec<String>,
    /// Katalog sieci (`protocol.directory`, API 2): etykieta identyfikatora w formularzu
    /// i wynikach; `None` – sieć bez katalogu.
    pub directory: Option<String>,
    /// Usługi programu (API 2); `None` – powiadomienia i dane wtyczki niedostępne.
    pub host: Option<Arc<dyn PluginHost>>,
    /// Najdłuższy opis stanu w sieci (`protocol.limits.description`, API 3; znaki) – dłuższy
    /// sesja przycina przed `set-status`.
    pub description_limit: Option<usize>,
    /// Funkcje sieci z opisu wtyczki (`protocol.features`, API 3), np. `rooms`.
    pub features: Vec<String>,
    /// Porty sieci lokalnej (`protocol.lan`, API 3; puste – także gdy odebrano uprawnienie
    /// `network`): UDP, nasłuch TCP i połączenia bez szyfrowania z adresami sieci lokalnej.
    pub lan: Vec<u16>,
    /// Zdolności rozmów sieci (`protocol.conversation`, od 0.9.5) – rodzaje węzłów akcji `channels`.
    pub conversation: Vec<String>,
    /// Tylko testy: żądania HTTP wtyczki idą zwykłym TCP pod ten adres (serwer testowy usług),
    /// po tych samych sprawdzeniach adresu i hosta. Program – tylko w teście okna
    /// (`HEJKA_TEST_PLUGIN_HTTP` z osobnym katalogiem danych), zwykle `None`.
    pub http_test: Option<std::net::SocketAddr>,
    /// Własne nagłówki żądań z opisu wtyczki (`plugin.headers`, API 3; małymi literami) – ponad
    /// listę programu w `http-request` i `ws-open`.
    pub headers: Vec<String>,
    /// Plik magazynu konta (`store-*`, funkcja `store`); `None` – niedostępny.
    pub store: Option<std::path::PathBuf>,
}

impl std::fmt::Debug for Config {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Config")
            .field("plugin", &self.plugin)
            .field("login", &self.login)
            .field("server", &self.server)
            .field("api", &self.api)
            .finish_non_exhaustive()
    }
}

fn is_local(host: &str) -> bool {
    host == "localhost"
        || host
            .trim_matches(['[', ']'])
            .parse::<std::net::IpAddr>()
            .is_ok_and(|ip| ip.is_loopback())
}

impl Config {
    /// Czy wolno otworzyć gniazdo; `Err` – powód odmowy.
    pub fn check_target(&self, host: &str, port: u16, tls: bool) -> Result<(), String> {
        if let Some((h, p)) = &self.server
            && h.eq_ignore_ascii_case(host)
            && *p == port
        {
            return if tls || is_local(host) {
                Ok(())
            } else {
                Err("bez szyfrowania tylko z serwerem na tym komputerze".into())
            };
        }
        match self.allow.iter().find(|a| a.matches(host, port)) {
            Some(a) if tls || a.plain => Ok(()),
            Some(_) => Err(format!("{host}:{port} – tylko połączenie szyfrowane")),
            None => Err(format!(
                "{host}:{port} spoza listy dozwolonych adresów wtyczki"
            )),
        }
    }
}

/// Identyfikator kontaktu w sieci wtyczki (część adresu przed `@`).
pub fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
}

enum SocketEvent {
    Open(u32),
    Data(u32, Vec<u8>),
    Closed(u32, Option<String>),
    Untrusted(u32, Box<hejka_xmpp::CertInfo>),
    /// Wynik `http-get` albo `http-post`: identyfikator prośby i treść z rodzajem albo błąd.
    Http(u32, Result<(Vec<u8>, Option<String>), String>),
    /// Wynik `http-request` (API 3): kod, nagłówki i treść albo błąd połączenia.
    HttpRequest(u32, Result<hejka_xmpp::http::Response, String>),
    /// Klucz policzony dla `keypair-create` (API 3): numer prośby i klucz albo błąd.
    Keypair(u32, Box<Result<rsa::RsaPrivateKey, String>>),
    /// Sieć lokalna (`protocol.lan`): pakiet UDP odebrany na porcie od adresu.
    Udp(u16, std::net::Ipv4Addr, Vec<u8>),
    /// Sieć lokalna: przyjęte połączenie TCP na porcie od adresu.
    Accepted(u16, std::net::Ipv4Addr, tokio::net::TcpStream),
    /// Sieć lokalna: gniazdo UDP albo nasłuch przestał działać (port, rodzaj, błąd).
    LanFailed(u16, &'static str, String),
    /// WebSocket otwarty: podprotokół serwera i (przy `cookies`) adres z ciasteczkami odpowiedzi.
    WsOpen(u32, Option<String>, Option<(String, Vec<String>)>),
    /// Wiadomość serwera WebSocket.
    WsMessage(u32, ws::WsIn),
    /// WebSocket zamknięty: kod i powód z ramki serwera, błąd połączenia.
    WsClosed(u32, Option<u16>, String, Option<String>),
}

struct Socket {
    tx: mpsc::UnboundedSender<Vec<u8>>,
    task: tokio::task::JoinHandle<()>,
}

struct Session {
    cfg: Config,
    instance: Instance,
    events: mpsc::UnboundedSender<Event>,
    sockets: HashMap<u32, Socket>,
    sock_tx: mpsc::Sender<SocketEvent>,
    timers: HashMap<u32, Instant>,
    /// Pobrania HTTP w toku (identyfikatory próśb).
    http: Vec<u32>,
    /// Odpowiedzi programu na akcje (dane wtyczki) – oddawane po obsłudze bieżących akcji.
    queue: VecDeque<Value>,
    last_notify: Option<Instant>,
    /// Powiadomienia czekające na swoją kolej ([`NOTIFY_GAP`]): (tytuł, tekst).
    notes: VecDeque<(String, String)>,
    closed: bool,
    /// Wersje awatarów z `avatar-hint` (klucz pamięci awatarów → wersja) – dla `avatar-get`.
    avatar_versions: HashMap<String, String>,
    /// Własny awatar wysłany wtyczce (`avatar-set`) i czekający na `avatar-saved` (`None` w środku –
    /// usunięcie); po zapisie program pokazuje go od razu.
    own_avatar: Option<Option<Vec<u8>>>,
    /// Trwające wyszukiwanie w katalogu (0 – żadne) i licznik numerów.
    search: u32,
    search_seq: u32,
    /// Otwarte okno wtyczki (API 3) – najwyżej jedno na sesję.
    dialog: Option<Dialog>,
    /// Okno zostawione otwarte po przycisku z `keep` (numer prośby, termin): czeka na następną
    /// akcję `dialog` albo `dialog-close`; po terminie program je zamyka.
    kept: Option<(u32, Instant)>,
    /// Hasła wpisane przez użytkownika w ostatniej odpowiedzi okna – jedyne, które wtyczka może
    /// zapisać akcją `account-password`.
    typed_passwords: Vec<String>,
    /// Chwila ostatniej odpowiedzi użytkownika w oknie wtyczki przyciskiem `ok`, `yes` albo
    /// `accept` – przez [`NETWORK_PASSWORD_GRANT`] po niej wtyczka może raz zapisać hasło konta
    /// uzyskane z sieci (`account-password` z `source: "network"`, np. token po logowaniu).
    network_grant: Option<Instant>,
    /// Konferencje, w których sesja jest, i zaproszenia czekające na odpowiedź (identyfikatory).
    rooms: HashSet<String>,
    /// Pseudonimy w konferencjach (API 3 `nick`): pokój → (login → pseudonim); "" – własny.
    room_nicks: HashMap<String, HashMap<String, String>>,
    /// Lista pokoi sieci w widoku „Czaty” (`room-list`, API 3).
    room_list: room_list::RoomList,
    invites: HashSet<String>,
    /// Transfery plików w toku (numer → stan).
    transfers: files::Transfers,
    /// Chwila ostatniego polecenia użytkownika – do [`userfile::GRANT`] po nim wtyczka może
    /// poprosić o jedno okno pliku.
    file_grant: Option<Instant>,
    /// Okno pliku czeka na użytkownika.
    user_file: Option<userfile::UserFile>,
    /// Chwila ostatniego polecenia użytkownika albo odpowiedzi w oknie wtyczki – po niej jedno
    /// `open` albo `open-url` ([`open::GRANT`]).
    gesture: Option<Instant>,
    /// Pary kluczy programu (API 3, `keypair-*`) – tylko w pamięci sesji.
    keys: keypair::Keys,
    /// Gniazda sieci lokalnej (`protocol.lan`) – zamykane z końcem sesji.
    lan: lan::Lan,
    /// Początek sesji – zegar monotoniczny w `time` wiadomości.
    started: Instant,
    /// Gniazda WebSocket prowadzone przez program (API 3, `ws-*`).
    ws: HashMap<u32, ws::WsSocket>,
    /// Ciasteczka sesji (`cookies: true`) i adresy żądań HTTP, które ich używają.
    jar: cookies::Jar,
    cookie_requests: HashMap<u32, String>,
    /// Rozszerzenia wiadomości włączone w ustawieniach programu (poprawki, reakcje…).
    extras: hejka_xmpp::Extras,
    /// Magazyn konta (`store-*`).
    store: store::AccountStore,
    /// Rozmowy głosowe i wideo sesji (`call-*`).
    calls: calls::Calls,
    /// Prośby o starsze wiadomości bez odpowiedzi (`history-request`).
    history: history::Pending,
}

/// Kanał zdarzeń sesji (jak z `hejka_xmpp::spawn`).
pub type Events = mpsc::UnboundedReceiver<Event>;

/// Uruchamia sesję na bieżącym środowisku tokio. Błąd – moduł się nie wczytał.
pub fn spawn(cfg: Config) -> Result<(Handle, Events), PluginError> {
    if !(MIN_API..=API).contains(&cfg.api) {
        return Err(PluginError::Load(format!(
            "wtyczka wymaga API w wersji {}, program zna wersje {MIN_API}–{API}",
            cfg.api
        )));
    }
    let instance = Instance::new(&cfg.module, cfg.limits)?;
    let (handle, cmd_rx) = Handle::channel();
    let (ev_tx, ev_rx) = mpsc::unbounded_channel();
    tokio::spawn(run(cfg, instance, cmd_rx, ev_tx));
    Ok((handle, ev_rx))
}

async fn run(
    cfg: Config,
    instance: Instance,
    mut cmd_rx: mpsc::UnboundedReceiver<Command>,
    events: mpsc::UnboundedSender<Event>,
) {
    let (sock_tx, mut sock_rx) = mpsc::channel(64);
    let mut s = Session {
        cfg,
        instance,
        events,
        sockets: HashMap::new(),
        sock_tx,
        timers: HashMap::new(),
        http: Vec::new(),
        queue: VecDeque::new(),
        last_notify: None,
        notes: VecDeque::new(),
        closed: false,
        avatar_versions: HashMap::new(),
        search: 0,
        search_seq: 0,
        dialog: None,
        kept: None,
        typed_passwords: Vec::new(),
        network_grant: None,
        rooms: HashSet::new(),
        room_nicks: HashMap::new(),
        room_list: room_list::RoomList::default(),
        invites: HashSet::new(),
        transfers: HashMap::new(),
        file_grant: None,
        user_file: None,
        gesture: None,
        keys: keypair::Keys::default(),
        lan: lan::Lan::default(),
        own_avatar: None,
        started: Instant::now(),
        ws: HashMap::new(),
        jar: cookies::Jar::default(),
        cookie_requests: HashMap::new(),
        extras: hejka_xmpp::Extras::default(),
        store: store::AccountStore::default(),
        calls: calls::Calls::new(),
        history: history::Pending::default(),
    };
    s.store = store::AccountStore::new(s.cfg.store.clone());
    let mut start = start_message(&s.cfg, utc_offset_minutes());
    // API 3 (od 0.9.4): losowość systemu i czas programu – moduł nie ma własnego źródła.
    if s.v3() {
        start["entropy"] = json!(changes::random_b64(changes::ENTROPY));
        start["time"] = s.time();
    }
    s.deliver(start);
    let mut data = json!({
        "login": s.cfg.login,
        "password": s.cfg.password.expose(),
        "status": "available",
        "description": "",
        "server": s.cfg.server.as_ref().map(|(h, p)| json!({ "host": h, "port": p })),
    });
    if s.v3() {
        data["entropy"] = json!(changes::random_b64(changes::ENTROPY));
    }
    let connect = s.event("connect", data);
    s.deliver(connect);
    while !s.closed {
        let next_timer = s
            .timers
            .iter()
            .min_by_key(|(_, t)| **t)
            .map(|(id, t)| (*id, *t));
        let sleep = async {
            match next_timer {
                Some((_, at)) => tokio::time::sleep_until(at).await,
                None => std::future::pending().await,
            }
        };
        // Sprawy programu (kolejka powiadomień, okno czekające na wtyczkę) – bez zdarzeń dla niej.
        let chores_at = s.chores_at();
        let chores = async {
            match chores_at {
                Some(at) => tokio::time::sleep_until(at).await,
                None => std::future::pending().await,
            }
        };
        tokio::select! {
            () = chores => s.chores(),
            cmd = cmd_rx.recv() => match cmd {
                Some(cmd) => s.command(cmd),
                // Aplikacja porzuciła uchwyt – koniec sesji.
                None => s.command(Command::Disconnect),
            },
            Some(ev) = sock_rx.recv() => s.socket_event(ev),
            () = sleep => {
                if let Some((id, _)) = next_timer {
                    s.timers.remove(&id);
                    let ev = s.event("timer", json!({ "timer": id }));
                    s.deliver(ev);
                }
            }
        }
    }
    for (_, sock) in s.sockets.drain() {
        sock.task.abort();
    }
    for (_, ws) in s.ws.drain() {
        ws.abort();
    }
    s.store_save();
}

impl Session {
    /// Najbliższa chwila spraw programu: powiadomienie z kolejki albo koniec czekania okna.
    fn chores_at(&self) -> Option<Instant> {
        let note = (!self.notes.is_empty()).then(|| {
            self.last_notify
                .map_or_else(Instant::now, |t| t + NOTIFY_GAP)
        });
        let kept = self.kept.map(|(_, at)| at);
        note.into_iter()
            .chain(kept)
            .chain(self.store.save_at())
            .chain(self.calls_due())
            .min()
    }

    fn chores(&mut self) {
        let now = Instant::now();
        if self.store.save_at().is_some_and(|at| at <= now) {
            self.store_save();
        }
        self.calls_chores(now);
        if self.kept.is_some_and(|(_, at)| at <= now) {
            // Wtyczka nie podała następnego okna – okno programu się zamyka.
            self.close_dialog();
        }
        if self.last_notify.is_none_or(|t| now >= t + NOTIFY_GAP)
            && let Some((title, text)) = self.notes.pop_front()
        {
            self.last_notify = Some(now);
            if let Some(host) = &self.cfg.host
                && let Err(e) = host.notify(&title, &text)
            {
                eprintln!("wtyczka {}: notify: {e}", self.cfg.plugin);
            }
        }
    }

    /// Powiadomienie wtyczki: od razu albo w kolejce (najwyżej jedno na [`NOTIFY_GAP`]); pełna
    /// kolejka – tekst dołącza do ostatniego czekającego, nic nie przepada bez śladu.
    fn notify(&mut self, title: String, text: String) -> Result<(), String> {
        let host = self.cfg.host.clone().ok_or("powiadomienia niedostępne")?;
        let now = Instant::now();
        if self.notes.is_empty() && self.last_notify.is_none_or(|t| now >= t + NOTIFY_GAP) {
            self.last_notify = Some(now);
            return host.notify(&title, &text);
        }
        if self.notes.len() < NOTIFY_QUEUE {
            self.notes.push_back((title, text));
        } else if let Some(last) = self.notes.back_mut() {
            let joined = if last.0 == title {
                format!("{}\n{text}", last.1)
            } else {
                format!("{}\n{title}: {text}", last.1)
            };
            last.1 = joined.chars().take(MAX_NOTIFY_TEXT).collect();
        }
        Ok(())
    }

    fn emit(&self, ev: Event) {
        let _ = self.events.send(ev);
    }

    /// Wiadomość programu w wersji API modułu; API 3 – z czasem programu (`time`, od 0.9.4).
    fn event(&self, name: &str, data: Value) -> Value {
        if self.v3() {
            json!({ "api": self.cfg.api, "type": "event", "name": name, "data": data, "time": self.time() })
        } else {
            json!({ "api": self.cfg.api, "type": "event", "name": name, "data": data })
        }
    }

    /// Czas programu: `utc` – milisekundy od 1970 UTC (zegar systemu), `mono` – milisekundy od
    /// początku sesji (zegar monotoniczny – do odliczania).
    fn time(&self) -> Value {
        let utc = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_millis() as u64);
        let mono = self.started.elapsed().as_millis() as u64;
        json!({ "utc": utc, "mono": mono })
    }

    /// Nagłówek żądania, który wtyczka może ustawić: lista programu albo `plugin.headers`.
    fn header_allowed(&self, name: &str) -> bool {
        let lower = name.to_ascii_lowercase();
        httpreq::request_header_allowed(&lower) || self.cfg.headers.contains(&lower)
    }

    fn v2(&self) -> bool {
        self.cfg.api >= 2
    }

    fn v3(&self) -> bool {
        self.cfg.api >= 3
    }

    /// Funkcja z `protocol.features`.
    fn has(&self, feature: &str) -> bool {
        self.cfg.features.iter().any(|f| f == feature)
    }

    /// Sieć API 3 bez funkcji, którą API 1–2 miały bez wpisu (`typing`, `blocking`).
    fn lacks(&self, feature: &str) -> bool {
        self.v3() && !self.has(feature)
    }

    fn jid(&self, id: &str) -> String {
        format!("{id}@{}", self.cfg.domain)
    }

    /// Część adresu przed `@` – tylko dla adresów tej sieci.
    /// Adres obrazka z akcji `avatar-hint`/`avatar`: kontakt (`id`), a od 0.9.6 (API 3) `kind`:
    /// `own` – własne konto (bez `id`), `room` – konferencja (`<id>@rooms.<domena>`), `space` –
    /// przestrzeń drzewa kanałów (`<id>@spaces.<domena>`).
    fn avatar_jid(&self, args: &Value) -> Result<String, String> {
        match args.get("kind").and_then(Value::as_str) {
            None | Some("contact") => Ok(self.jid(str_id(args, "id")?)),
            Some(_) if !self.v3() => Err("„kind” – od API 3".into()),
            Some("own") => Ok(self.jid(&self.cfg.login)),
            Some("room") => Ok(format!("{}@rooms.{}", str_id(args, "id")?, self.cfg.domain)),
            Some("space") => Ok(format!(
                "{}@spaces.{}",
                str_id(args, "id")?,
                self.cfg.domain
            )),
            Some(_) => Err("zły „kind” (contact, own, room, space)".into()),
        }
    }

    /// Rodzaj obrazka spoza kontaktów dla `avatar-get` (API 3): własne konto, konferencja,
    /// przestrzeń; `None` – kontakt.
    fn avatar_target(&self, jid: &str) -> Option<(&'static str, String)> {
        if !self.v3() {
            return None;
        }
        let bare = jid.split('/').next().unwrap_or(jid);
        if bare.eq_ignore_ascii_case(&self.jid(&self.cfg.login)) {
            return Some(("own", String::new()));
        }
        let (local, domain) = bare.split_once('@')?;
        let d = &self.cfg.domain;
        let kind = if domain.eq_ignore_ascii_case(&format!("rooms.{d}")) {
            "room"
        } else if domain.eq_ignore_ascii_case(&format!("spaces.{d}")) {
            "space"
        } else {
            return None;
        };
        valid_id(local).then(|| (kind, local.to_owned()))
    }

    fn local<'a>(&self, jid: &'a str) -> Option<&'a str> {
        let bare = jid.split('/').next().unwrap_or(jid);
        let (local, domain) = bare.split_once('@')?;
        (domain.eq_ignore_ascii_case(&self.cfg.domain) && valid_id(local)).then_some(local)
    }

    fn finish(&mut self) {
        if !self.closed {
            self.closed = true;
            self.store_save();
            // Rozmowy sesji kończą się z nią (okno rozmowy pokazuje powód).
            for (call, _) in std::mem::take(&mut self.calls) {
                self.emit(Event::CallEnded {
                    call,
                    reason: "Połączenie z siecią zostało zakończone.".into(),
                });
            }
            self.close_dialog();
            self.files_closed();
            self.emit(Event::Closed);
        }
    }

    fn deliver(&mut self, msg: Value) {
        self.queue.push_back(msg);
        while let Some(msg) = self.queue.pop_front() {
            if self.closed {
                self.queue.clear();
                return;
            }
            match self.instance.deliver(&msg) {
                Ok(actions) => {
                    for a in actions {
                        self.action(a);
                        if self.closed {
                            self.queue.clear();
                            return;
                        }
                    }
                }
                Err(e) => {
                    self.emit(Event::Error(format!("Wtyczka „{}”: {e}", self.cfg.name)));
                    self.queue.clear();
                    return self.finish();
                }
            }
        }
    }

    /// Funkcja sieci, której wtyczka API 1 nie ma.
    /// Zdarzenie `avatar-set`: obrazek PNG, JPEG, GIF albo WebP w limicie [`MAX_OWN_AVATAR`]
    /// (`data` w base64, `type`, `width`, `height`) albo `data: null` – usunięcie.
    fn avatar_set(&mut self, img: Option<hejka_xmpp::AvatarImage>) -> Option<Value> {
        let msg = match &img {
            None => json!({ "data": null }),
            Some(img) => {
                let kind = (img.data.len() <= MAX_OWN_AVATAR)
                    .then(|| hejka_core::media::check_avatar(&img.data))
                    .flatten();
                let Some(kind) = kind else {
                    self.emit(Event::Error(
                        "Awatar nie jest obrazkiem PNG, JPEG, GIF ani WebP w limicie".into(),
                    ));
                    return None;
                };
                json!({
                    "data": B64.encode(&img.data),
                    "type": kind.mime(),
                    "width": img.width,
                    "height": img.height,
                })
            }
        };
        self.own_avatar = Some(img.map(|i| i.data));
        Some(self.event("avatar-set", msg))
    }

    fn unsupported(&self) {
        self.emit(Event::Error(format!(
            "Konto sieci {}: ta funkcja nie jest jeszcze dostępna",
            self.cfg.name
        )));
    }

    /// Zdarzenie `chat-read` (rozmowa) albo `room-read` (konferencja, w której jesteśmy) – API 3;
    /// zły adres pomijamy bez komunikatu (to nie działanie użytkownika na kontakcie).
    fn mark_read(&self, jid: &str) -> Option<Value> {
        if !self.v3() {
            return None;
        }
        if let Some(room) = self.room_local(jid) {
            let ok = self.rooms_on() && self.rooms.contains(room);
            return ok.then(|| self.event("room-read", json!({ "room": room })));
        }
        let id = self.local(jid)?;
        Some(self.event("chat-read", json!({ "to": id })))
    }

    /// Adres kontaktu z polecenia → identyfikator dla wtyczki (z komunikatem przy złym adresie).
    fn target(&self, jid: &str) -> Option<String> {
        let id = self.local(jid).map(str::to_owned);
        if id.is_none() {
            self.emit(Event::Error(format!(
                "Nieprawidłowy adres: {}",
                contact::clean_text(jid, 80)
            )));
        }
        id
    }

    fn command(&mut self, cmd: Command) {
        if let Command::MarkRead { jid } = &cmd {
            if let Some(ev) = self.mark_read(jid) {
                self.deliver(ev);
            }
            return;
        }
        // Lista pokoi sieci w widoku „Czaty” (usługa `rooms.<domena>`, API 3 `room-list`).
        if let Command::Query { query, jid, node } = &cmd
            && let Some(ev) = self.room_list_query(*query, jid, node.clone())
        {
            if let Some(ev) = ev {
                self.deliver(ev);
            }
            return;
        }
        // Polecenia okien pokoju dla konferencji sieci (adres `…@rooms.<domena>`).
        if let Some(ev) = self.room_command(&cmd) {
            if let Some(ev) = ev {
                self.deliver(ev);
            }
            return;
        }
        let v2 = self.v2();
        let msg = match cmd {
            // Rozszerzenia wiadomości włączone w ustawieniach (dla zmian od sieci).
            Command::SetExtras(ex) => {
                self.extras = ex;
                return;
            }
            // Odpowiedź, poprawka, wycofanie, reakcja z okna rozmowy (API 3, od 0.9.4).
            Command::SendExtra { to, id, kind } => match self.send_extra(&to, id, kind) {
                Some(ev) => ev,
                None => return,
            },
            // Rozmowy głosowe i wideo (API 3, funkcja `calls`, od 0.9.4).
            cmd @ (Command::CallStart { .. }
            | Command::CallAccept { .. }
            | Command::CallHangup { .. }
            | Command::CallSdp { .. }
            | Command::CallCandidate { .. }
            | Command::CallServers { .. }) => match self.call_command(cmd) {
                Some(ev) => ev,
                None => return,
            },
            // Po połączeniu – wiadomości z serwera sieci od ostatniej synchronizacji (`history`).
            Command::SyncArchive { after } => match self.history_sync(after) {
                Some(ev) => ev,
                None => return,
            },
            // Przewijanie rozmowy w górę – starsze wiadomości z sieci (`history`).
            Command::RequestHistory {
                request,
                jid,
                before,
            } => match self.history_request(request, &jid, before) {
                Ok(ev) => ev,
                Err(e) => {
                    return self.emit(Event::HistoryPage {
                        request,
                        result: Err(e),
                    });
                }
            },
            Command::SetPresence {
                availability: Availability::Invisible,
                ..
            } if !v2 => {
                return self.emit(Event::Error(format!(
                    "Sieć {} nie ma stanu „Niewidoczny”",
                    self.cfg.name
                )));
            }
            Command::SetPresence {
                availability,
                status,
            } => {
                let status = match self.cfg.description_limit {
                    Some(max) => status.chars().take(max).collect::<String>(),
                    None => status,
                };
                self.event(
                    "set-status",
                    json!({ "status": availability, "description": status }),
                )
            }
            Command::SendMessage { to, body, id } => {
                let Some(to) = self.target(&to) else { return };
                // API 3: identyfikator wiadomości dla `message-ack` i `message-error`.
                match id.filter(|i| self.v3() && hejka_xmpp::valid_message_id(i)) {
                    Some(id) => {
                        self.event("send-message", json!({ "to": to, "body": body, "id": id }))
                    }
                    None => self.event("send-message", json!({ "to": to, "body": body })),
                }
            }
            // Sieć bez wizytówek (API 3 bez `vcard`): od razu pusta – okno nie czeka.
            Command::RequestVCard { jid } if self.lacks("vcard") => {
                return self.emit(Event::VCard {
                    jid,
                    card: Box::default(),
                });
            }
            // Zapis własnej wizytówki (API 3, `vcard`): pola oczyszczone przez program.
            Command::PublishVCard(card) if self.v3() && self.has("vcard") => {
                let mut card = *card;
                card.clean();
                self.event("vcard-set", json!({ "card": card }))
            }
            // Własny awatar (API 3, `avatar`): obrazek sprawdzony jeszcze raz – rodzaj i limit.
            Command::PublishAvatar(img) if self.v3() && self.has("avatar") => {
                let Some(ev) = self.avatar_set(img) else {
                    return;
                };
                ev
            }
            // Wizytówka kontaktu (API 3); własna – identyfikator konta.
            Command::RequestVCard { jid } if self.v3() => {
                let id = match jid {
                    Some(jid) => {
                        let Some(id) = self.target(&jid) else { return };
                        id
                    }
                    None => self.cfg.login.clone(),
                };
                self.event("vcard-get", json!({ "id": id }))
            }
            Command::SendAttention { to } if self.v3() => {
                let Some(id) = self.target(&to) else { return };
                self.event("attention", json!({ "to": id }))
            }
            // Sieć API 3 bez powiadomień o pisaniu – stan pisania nie idzie do wtyczki.
            Command::SendChatState { .. } if self.lacks("typing") => return,
            Command::SetBlocked { .. } if self.lacks("blocking") => {
                return self.emit(Event::Error(format!(
                    "Sieć {} nie ma blokowania kontaktów",
                    self.cfg.name
                )));
            }
            Command::SendChatState { to, state } => {
                let Some(id) = self.local(&to) else { return };
                let state = if state == ChatState::Composing {
                    "composing"
                } else {
                    "paused"
                };
                self.event("chat-state", json!({ "to": id, "state": state }))
            }
            Command::Disconnect => {
                let ev = self.event("disconnect", json!({}));
                self.deliver(ev);
                // Wtyczka powinna odpowiedzieć „closed”; jeśli nie – kończymy sami.
                return self.finish();
            }
            Command::AddContact { jid, name, groups } if v2 => {
                let Some(id) = self.target(&jid) else { return };
                self.event(
                    "contact-add",
                    json!({ "id": id, "name": name, "groups": groups }),
                )
            }
            Command::UpdateContact { jid, name, groups } if v2 => {
                let Some(id) = self.target(&jid) else { return };
                self.event(
                    "contact-update",
                    json!({ "id": id, "name": name, "groups": groups }),
                )
            }
            Command::RemoveContact { jid } if v2 => {
                let Some(id) = self.target(&jid) else { return };
                self.event("contact-remove", json!({ "id": id }))
            }
            Command::SetBlocked { jids, block } if v2 => {
                for jid in jids {
                    if let Some(id) = self.target(&jid) {
                        let ev = self.event("contact-block", json!({ "id": id, "block": block }));
                        self.deliver(ev);
                    }
                }
                return;
            }
            Command::Authorize { jid, grant } if v2 => {
                let Some(id) = self.target(&jid) else { return };
                self.event("auth-reply", json!({ "id": id, "grant": grant }))
            }
            Command::RequestAuthorization { jid } if v2 => {
                let Some(id) = self.target(&jid) else { return };
                self.event("auth-request", json!({ "id": id }))
            }
            Command::RequestBlocklist if v2 => self.event("blocklist-get", json!({})),
            Command::FetchAvatar { jid, hash, .. } if v2 => {
                let version = self.avatar_versions.get(&hash).cloned();
                // Od 0.9.6 (API 3): obrazek własnego konta, konferencji albo przestrzeni – `kind`.
                let mut ev = match self.avatar_target(&jid) {
                    Some(("own", _)) => json!({ "kind": "own" }),
                    Some((kind, id)) => json!({ "kind": kind, "id": id }),
                    None => {
                        let Some(id) = self.local(&jid).map(str::to_owned) else {
                            return;
                        };
                        json!({ "id": id })
                    }
                };
                ev["hash"] = json!(hash);
                ev["version"] = json!(version);
                self.event("avatar-get", ev)
            }
            // Odpowiedź z okna wtyczki (API 3) – tylko na otwarte okno, sprawdzona z jego opisem.
            Command::Plugin { name, data } if self.v3() && name == "dialog-reply" => {
                let Some(dialog) = &self.dialog else {
                    // Okno czekające po `keep` zamknięte przez użytkownika (✕) – wtyczka dostaje
                    // „cancel”, żeby nie podała następnego okna.
                    let request = u32_arg(&data, "request");
                    let cancel = data["button"].as_str() == Some("cancel");
                    let Some((r, _)) = self.kept.filter(|(r, _)| cancel && Some(*r) == request)
                    else {
                        return;
                    };
                    self.kept = None;
                    self.typed_passwords.clear();
                    let ev = self.event(
                        "dialog-reply",
                        json!({ "request": r, "button": "cancel", "values": {} }),
                    );
                    return self.deliver(ev);
                };
                match dialog.reply(&data) {
                    Ok(reply) => {
                        self.typed_passwords = dialog.typed_passwords(&reply);
                        if matches!(reply["button"].as_str(), Some("ok" | "yes" | "accept")) {
                            self.network_grant = Some(Instant::now());
                        }
                        let keep = reply["button"].as_str().is_some_and(|b| dialog.keeps(b));
                        self.kept = keep.then(|| (dialog.request, Instant::now() + KEEP_WAIT));
                        self.dialog = None;
                        self.gesture = Some(Instant::now());
                        self.event("dialog-reply", reply)
                    }
                    Err(e) => {
                        eprintln!("wtyczka {}: dialog-reply: {e}", self.cfg.plugin);
                        return;
                    }
                }
            }
            // Nowa konferencja z wybranymi kontaktami i odmowa zaproszenia (API 3, `rooms`).
            Command::Plugin { name, data } if self.v3() && name == "room-create" => {
                match self.room_create(&data) {
                    Ok(ev) => ev,
                    Err(e) => return self.emit(Event::Error(e)),
                }
            }
            // Pliki (API 3, `files`): odpowiedź na plik, wysyłka i przerwanie z okien programu.
            Command::Plugin { name, data }
                if self.v3()
                    && matches!(name.as_str(), "file-answer" | "file-send" | "file-cancel") =>
            {
                match self.file_command(&name, &data) {
                    Ok(Some(ev)) => ev,
                    Ok(None) => return,
                    Err(e) => return self.emit(Event::Error(e)),
                }
            }
            // Obrazek z okna rozmowy (API 3, `images`).
            Command::Plugin { name, data } if self.v3() && name == "send-image" => {
                match self.send_image(&data) {
                    Ok(ev) => ev,
                    Err(e) => return self.emit(Event::Error(e)),
                }
            }
            // Zaproszenie rozmówcy spoza listy (API 3, funkcja `invite`, program 0.8.5).
            Command::Plugin { name, data } if self.v3() && name == "contact-invite" => {
                if !self.has("invite") {
                    return self.unsupported();
                }
                let Some(jid) = data.get("jid").and_then(Value::as_str) else {
                    return;
                };
                let Some(id) = self.target(jid) else { return };
                let name = data
                    .get("name")
                    .and_then(Value::as_str)
                    .map(|n| contact::clean_text(n, 64))
                    .unwrap_or_default();
                self.event("contact-invite", json!({ "contact": id, "name": name }))
            }
            // Dodanie z zaproszeniem (API 3, funkcja `invite`, pole okna „Dodaj kontakt”).
            Command::Plugin { name, data } if self.v3() && name == "contact-add" => {
                if !self.has("invite") {
                    return self.unsupported();
                }
                match add_with_invite(&data) {
                    Some((jid, name, groups)) => {
                        let Some(id) = self.target(&jid) else { return };
                        self.event(
                            "contact-add",
                            json!({ "id": id, "name": name, "groups": groups, "invite": true }),
                        )
                    }
                    None => return,
                }
            }
            Command::Plugin { name, data } if self.v3() && name == "room-decline" => {
                let Some(ev) = self.room_decline(&data) else {
                    return;
                };
                ev
            }
            // Polecenie wtyczki i nowe wartości ustawień – tylko te dwa zdarzenia z programu;
            // API 3 – także wiadomości zaczepów od innych wtyczek.
            // Polecenie użytkownika – po nim wtyczka API 3 może otworzyć jedno okno pliku.
            Command::Plugin { name, data } if v2 && name == "command" => {
                self.file_grant = Some(Instant::now());
                self.gesture = Some(Instant::now());
                self.event(&name, data)
            }
            Command::Plugin { name, data }
                if (v2 && name == "settings") || (self.v3() && name == "hook") =>
            {
                self.event(&name, data)
            }
            // Wynik okna pliku od programu – tylko na czekającą prośbę.
            Command::Plugin { name, data }
                if self.v3() && matches!(name.as_str(), "save-file-reply" | "open-file-reply") =>
            {
                let Some(ev) = self.user_file_reply(&name, &data) else {
                    return;
                };
                ev
            }
            Command::AddContact { .. }
            | Command::UpdateContact { .. }
            | Command::RemoveContact { .. }
            | Command::RequestAuthorization { .. }
            | Command::Authorize { .. }
            | Command::SetBlocked { .. } => return self.unsupported(),
            Command::JoinRoom { .. }
            | Command::PublishVCard(_)
            | Command::ChangePassword { .. }
            | Command::PublishAvatar(_)
            | Command::RequestUploadSlot { .. }
            | Command::SendAttachment { .. } => {
                if let Command::RequestUploadSlot { id, .. } = &cmd {
                    self.emit(Event::UploadFailed {
                        id: id.clone(),
                        reason: "Ta sieć nie obsługuje wysyłania plików".into(),
                    });
                }
                return self.unsupported();
            }
            // Katalog sieci – jedyna „usługa” wtyczki (okno wyszukiwania).
            Command::Query { query, jid, .. } if self.is_directory(&jid) => {
                return self.directory_query(query);
            }
            Command::Submit {
                query: hejka_xmpp::Query::Search,
                jid,
                answer,
                ..
            } if self.is_directory(&jid) => {
                let Some(ev) = self.directory_search(&answer) else {
                    return;
                };
                ev
            }
            // Zapytania i funkcje XMPP, o które program prosi sam (konsola, wizytówki, usługi) –
            // w tej sieci ich nie ma.
            _ => return,
        };
        self.deliver(msg);
    }

    fn socket_event(&mut self, ev: SocketEvent) {
        let msg = match ev {
            ev @ (SocketEvent::WsOpen(..)
            | SocketEvent::WsMessage(..)
            | SocketEvent::WsClosed(..)) => match self.ws_event(ev) {
                Some(m) => m,
                None => return,
            },
            SocketEvent::Open(id) => self.event("socket-open", json!({ "socket": id })),
            SocketEvent::Data(id, data) => self.event(
                "socket-data",
                json!({ "socket": id, "data": B64.encode(data) }),
            ),
            SocketEvent::Closed(id, err) => {
                self.sockets.remove(&id);
                self.event("socket-closed", json!({ "socket": id, "error": err }))
            }
            SocketEvent::Http(id, result) => {
                self.http.retain(|r| *r != id);
                match result {
                    Ok((data, kind)) => self.event(
                        "http-response",
                        json!({ "request": id, "ok": true, "type": kind, "data": B64.encode(data) }),
                    ),
                    Err(e) => self.event(
                        "http-response",
                        json!({ "request": id, "ok": false, "error": contact::clean_text(&e, MAX_REASON) }),
                    ),
                }
            }
            SocketEvent::HttpRequest(id, result) => {
                self.http.retain(|r| *r != id);
                // Ciasteczka odpowiedzi do słoika sesji (`cookies: true`) – wtyczka ich nie dostaje.
                if let Some(url) = self.cookie_requests.remove(&id)
                    && let Ok(r) = &result
                {
                    self.jar.store(
                        &url,
                        r.headers.iter().map(|(n, v)| (n.as_str(), v.as_str())),
                    );
                }
                self.event("http-response", httpreq::response(id, result))
            }
            SocketEvent::Keypair(id, key) => match self.keys.done(id, *key) {
                Some(data) => self.event("keypair", data),
                None => return,
            },
            SocketEvent::Udp(port, from, data) => self.event(
                "udp-data",
                json!({ "port": port, "from": from.to_string(), "data": B64.encode(data) }),
            ),
            SocketEvent::Accepted(port, from, stream) => {
                match self.lan_accepted(port, from, stream) {
                    Some(ev) => ev,
                    None => return,
                }
            }
            SocketEvent::LanFailed(port, kind, error) => {
                self.lan.forget(port, kind);
                self.event(
                    "lan-error",
                    json!({ "port": port, "kind": kind, "error": contact::clean_text(&error, MAX_REASON) }),
                )
            }
            SocketEvent::Untrusted(id, info) => {
                // Jak przy koncie XMPP: okno certyfikatu, połączenie kończy się bez ponawiania;
                // po zaufaniu użytkownik łączy się ponownie.
                self.sockets.remove(&id);
                self.ws.remove(&id);
                self.emit(Event::CertificateUntrusted(info));
                let ev = self.event("disconnect", json!({}));
                self.deliver(ev);
                return self.finish();
            }
        };
        self.deliver(msg);
    }

    fn open_socket(&mut self, args: &Value) -> Result<(), String> {
        let id = u32_arg(args, "socket").ok_or("socket-open: brak „socket”")?;
        let host = args
            .get("host")
            .and_then(Value::as_str)
            .map(|h| h.trim().trim_end_matches('.').to_ascii_lowercase())
            .filter(|h| !h.is_empty() && h.len() <= 253)
            .ok_or("socket-open: zły „host”")?;
        let port = args
            .get("port")
            .and_then(Value::as_u64)
            .and_then(|p| u16::try_from(p).ok())
            .filter(|p| *p != 0)
            .ok_or("socket-open: zły „port”")?;
        let tls = args.get("tls").and_then(Value::as_bool).unwrap_or(true);
        if self.sockets.contains_key(&id) {
            return Err(format!("gniazdo {id} jest już otwarte"));
        }
        if self.lan_enabled() && id >= lan::ACCEPT_BASE {
            return Err(format!(
                "numery gniazd od {} nadaje program (połączenia przychodzące)",
                lan::ACCEPT_BASE
            ));
        }
        if self.ws.contains_key(&id) {
            return Err(format!("gniazdo {id} jest już otwarte"));
        }
        if self.open_count() >= MAX_SOCKETS {
            return Err(format!("najwięcej {MAX_SOCKETS} połączeń naraz"));
        }
        let (tx, rx) = mpsc::unbounded_channel::<Vec<u8>>();
        let events = self.sock_tx.clone();
        // Adres w sieci lokalnej (`protocol.lan`): zwykłe TCP wprost, bez pośrednika z ustawień
        // sieci programu (pośrednik nie sięga do sieci domowej).
        if let Some(ip) = self.lan_target(&host, port) {
            if tls {
                return Err("w sieci lokalnej – tylko połączenie bez szyfrowania".into());
            }
            let task = tokio::spawn(async move {
                let addr = std::net::SocketAddr::from((ip, port));
                let stream = match tokio::time::timeout(
                    lan::CONNECT_TIMEOUT,
                    tokio::net::TcpStream::connect(addr),
                )
                .await
                {
                    Ok(Ok(s)) => s,
                    Ok(Err(e)) => {
                        let _ = events
                            .send(SocketEvent::Closed(id, Some(e.to_string())))
                            .await;
                        return;
                    }
                    Err(_) => {
                        let err = "przekroczony czas połączenia".to_owned();
                        let _ = events.send(SocketEvent::Closed(id, Some(err))).await;
                        return;
                    }
                };
                if events.send(SocketEvent::Open(id)).await.is_err() {
                    return;
                }
                pump(id, stream, rx, events).await;
            });
            self.sockets.insert(id, Socket { tx, task });
            return Ok(());
        }
        self.cfg.check_target(&host, port, tls)?;
        let network = self.cfg.network.clone();
        let task = tokio::spawn(async move {
            let stream = match stream::open(&host, port, tls, &network).await {
                Ok(s) => s,
                Err(OpenError::Untrusted(info)) => {
                    let _ = events.send(SocketEvent::Untrusted(id, info)).await;
                    return;
                }
                Err(OpenError::Failed(e)) => {
                    let _ = events.send(SocketEvent::Closed(id, Some(e))).await;
                    return;
                }
            };
            if events.send(SocketEvent::Open(id)).await.is_err() {
                return;
            }
            pump(id, stream, rx, events).await;
        });
        self.sockets.insert(id, Socket { tx, task });
        Ok(())
    }

    fn action(&mut self, a: Value) {
        // Moduł API 2 może jeszcze wysyłać akcje w wersji 1 (te same nazwy i pola).
        if !a
            .get("api")
            .and_then(Value::as_u64)
            .is_some_and(|v| (MIN_API..=self.cfg.api).contains(&v))
            || a.get("type").and_then(Value::as_str) != Some("action")
        {
            return;
        }
        let name = a.get("name").and_then(Value::as_str).unwrap_or("");
        let empty = Value::Null;
        let args = a.get("args").unwrap_or(&empty);
        if let Err(e) = self.run_action(name, args) {
            // Zła akcja nie zatrzymuje sesji – trafia do dziennika.
            eprintln!("wtyczka {}: akcja {name}: {e}", self.cfg.plugin);
            self.action_refused(name, args, &e);
        }
    }

    /// Odrzucona akcja, na którą ktoś czeka, nie przepada po cichu: żądanie HTTP dostaje
    /// `http-response` z błędem (wtyczka nie czeka w nieskończoność), a okno, strona i okno pliku
    /// po działaniu użytkownika – komunikat programu (użytkownik kliknął i powinien wiedzieć,
    /// czemu nic się nie otworzyło).
    fn action_refused(&mut self, name: &str, args: &Value, e: &str) {
        match name {
            "http-get" | "http-post" | "http-request" if self.v2() => {
                // Ten sam numer w toku – odpowiedź należy do tamtego żądania.
                if let Some(id) = u32_arg(args, "request").filter(|id| !self.http.contains(id)) {
                    let ev = self.event(
                        "http-response",
                        json!({ "request": id, "ok": false, "error": contact::clean_text(e, MAX_REASON) }),
                    );
                    self.queue.push_back(ev);
                }
            }
            "dialog" | "open" | "open-url" | "save-file" | "open-file" if self.v3() => {
                self.emit(Event::Error(format!(
                    "Wtyczka „{}”: {}",
                    self.cfg.name,
                    contact::clean_text(e, MAX_REASON)
                )));
            }
            _ => {}
        }
    }

    fn run_action(&mut self, name: &str, args: &Value) -> Result<(), String> {
        match name {
            "socket-open" => {
                if let Err(e) = self.open_socket(args) {
                    // Odmowa – wtyczka dostaje zamknięcie gniazda z powodem.
                    if let Some(id) = u32_arg(args, "socket")
                        && !self.sockets.contains_key(&id)
                    {
                        let tx = self.sock_tx.clone();
                        let err = e.clone();
                        tokio::spawn(async move {
                            let _ = tx.send(SocketEvent::Closed(id, Some(err))).await;
                        });
                    }
                    return Err(e);
                }
            }
            "udp-bind" | "udp-send" | "tcp-listen" => self.lan_action(name, args)?,
            "socket-send" => {
                let id = u32_arg(args, "socket").ok_or("brak „socket”")?;
                let data = args
                    .get("data")
                    .and_then(Value::as_str)
                    .and_then(|d| B64.decode(d).ok())
                    .ok_or("zły „data”")?;
                let sock = self.sockets.get(&id).ok_or("gniazdo nie jest otwarte")?;
                let _ = sock.tx.send(data);
            }
            "socket-close" => {
                let id = u32_arg(args, "socket").ok_or("brak „socket”")?;
                // Zamknięcie kanału kończy zadanie po wysłaniu zaległych danych.
                self.sockets.remove(&id);
            }
            "timer-set" => {
                let id = u32_arg(args, "timer").ok_or("brak „timer”")?;
                let ms = args
                    .get("ms")
                    .and_then(Value::as_u64)
                    .ok_or("brak „ms”")?
                    .clamp(10, 24 * 3600 * 1000);
                if !self.timers.contains_key(&id) && self.timers.len() >= MAX_TIMERS {
                    return Err(format!("najwięcej {MAX_TIMERS} zegarów"));
                }
                self.timers
                    .insert(id, Instant::now() + Duration::from_millis(ms));
            }
            "timer-clear" => {
                let id = u32_arg(args, "timer").ok_or("brak „timer”")?;
                self.timers.remove(&id);
            }
            "connection" => self.connection(args)?,
            "roster" => {
                let list = args
                    .get("contacts")
                    .and_then(Value::as_array)
                    .ok_or("brak „contacts”")?;
                let mut contacts: Vec<Contact> = Vec::new();
                for c in list.iter().take(MAX_CONTACTS) {
                    let Some(c) = self.contact_of(c) else {
                        continue;
                    };
                    if contacts.iter().any(|x| x.jid == c.jid) {
                        continue;
                    }
                    contacts.push(c);
                }
                self.emit(Event::Roster(contacts));
            }
            "presence" => {
                let id = str_id(args, "id")?;
                let availability = availability(args)?;
                let status = args
                    .get("description")
                    .and_then(Value::as_str)
                    .map(clean_status)
                    .unwrap_or_default();
                let priority = presence_priority(args)?;
                self.emit(Event::Presence {
                    jid: self.jid(id),
                    resource: self.cfg.plugin.clone(),
                    availability,
                    status,
                    priority,
                });
            }
            "message" => {
                let body = args
                    .get("body")
                    .and_then(Value::as_str)
                    .ok_or("brak „body”")?;
                let (body, truncated) = clean_message(body);
                // API 3: obrazki w wiadomości (`images`).
                let body = self.with_images(args, &body)?;
                if body.trim().is_empty() {
                    return Ok(());
                }
                // API 3 (od 0.9.4): identyfikator wiadomości w sieci, odpowiedź, bez powiadomienia.
                let ids = self.message_ids(args)?;
                let extra = self.message_extra(args);
                // API 2: wiadomość wysłana z innego programu na tym samym koncie.
                if self.v2() && args.get("sent").and_then(Value::as_bool) == Some(true) {
                    let id = str_id(args, "to")?;
                    self.emit(Event::MessageSent {
                        to: self.jid(id),
                        body,
                        ids,
                        extra,
                    });
                    return Ok(());
                }
                let id = str_id(args, "from")?;
                let sent = if self.v2() { sent_time(args)? } else { None };
                // API 3: obrazki i nagrania z odnośników (`media`) – pobierane po wierszu wiadomości.
                // Zły odnośnik nie gubi wiadomości – tylko wpis w dzienniku.
                let links = match self.media_links(args) {
                    _ if !self.v3() => Vec::new(),
                    Ok(l) => l,
                    Err(e) => {
                        eprintln!("wtyczka {}: {e}", self.cfg.plugin);
                        Vec::new()
                    }
                };
                if !links.is_empty() {
                    self.fetch_media(self.jid(id), links);
                }
                self.emit(Event::Message {
                    from: self.jid(id),
                    resource: self.cfg.plugin.clone(),
                    body,
                    truncated,
                    sent,
                    ids,
                    extra,
                });
            }
            "chat-state" => {
                let id = str_id(args, "from")?;
                let state = match args.get("state").and_then(Value::as_str) {
                    Some("composing") => ChatState::Composing,
                    Some("paused") => ChatState::Paused,
                    _ => return Err("zły „state”".into()),
                };
                self.emit(Event::ChatState {
                    from: self.jid(id),
                    resource: self.cfg.plugin.clone(),
                    state,
                });
            }
            "error" => {
                let text = reason(args, "text");
                if !text.is_empty() {
                    self.emit(Event::Error(text));
                }
            }
            "log" => eprintln!("wtyczka {}: {}", self.cfg.plugin, reason(args, "text")),
            other if self.v2() => return self.action_v2(other, args),
            other => return Err(format!("nieznana akcja „{other}”")),
        }
        Ok(())
    }

    /// Kontakt z akcji wtyczki (`id`, `name`, `groups`); zły identyfikator – `None`.
    fn contact_of(&self, c: &Value) -> Option<Contact> {
        let id = c
            .get("id")
            .and_then(Value::as_str)
            .filter(|i| valid_id(i))?;
        let groups = c
            .get("groups")
            .and_then(Value::as_array)
            .map(|g| {
                g.iter()
                    .filter_map(Value::as_str)
                    .map(str::to_owned)
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        let name = c.get("name").and_then(Value::as_str);
        Some(Contact::new(
            self.jid(id),
            name,
            groups,
            Subscription::Both,
            false,
        ))
    }

    /// Akcje API 2.
    fn action_v2(&mut self, name: &str, args: &Value) -> Result<(), String> {
        match name {
            "roster-update" => {
                let c = self.contact_of(args).ok_or("zły „id”")?;
                self.emit(Event::RosterChanged {
                    jid: c.jid.clone(),
                    contact: Some(c),
                });
            }
            "roster-remove" => {
                let id = str_id(args, "id")?;
                self.emit(Event::RosterChanged {
                    jid: self.jid(id),
                    contact: None,
                });
            }
            "auth-request" => {
                let id = str_id(args, "from")?;
                let nick = args
                    .get("nick")
                    .and_then(Value::as_str)
                    .map(|n| contact::clean_text(n, contact::MAX_NAME))
                    .filter(|n| !n.is_empty());
                self.emit(Event::AuthorizationRequest {
                    from: self.jid(id),
                    nick,
                });
            }
            "auth-revoked" => {
                let id = str_id(args, "from")?;
                self.emit(Event::AuthorizationRevoked { from: self.jid(id) });
            }
            "blocklist" => {
                let ids = args
                    .get("ids")
                    .and_then(Value::as_array)
                    .ok_or("brak „ids”")?;
                let jids: Vec<String> = ids
                    .iter()
                    .take(MAX_CONTACTS)
                    .filter_map(Value::as_str)
                    .filter(|i| valid_id(i))
                    .map(|i| self.jid(i))
                    .collect();
                self.emit(Event::Blocklist(jids));
            }
            "avatar-hint" => {
                let jid = self.avatar_jid(args)?;
                // Sieć bez skrótów obrazków (GG) podaje wersję awatara – klucz pamięci awatarów
                // liczy rdzeń z adresu i wersji, więc obrazek pobiera się tylko po zmianie wersji.
                let hash = match (args.get("hash"), version_arg(args)?) {
                    (_, Some(v)) => {
                        let key = avatar_key(&jid, &v);
                        if self.avatar_versions.len() < MAX_CONTACTS {
                            self.avatar_versions.insert(key.clone(), v);
                        }
                        Some(key)
                    }
                    (None | Some(Value::Null), None) => None,
                    (Some(Value::String(h)), None) if is_sha1(h) => Some(h.to_ascii_lowercase()),
                    _ => return Err("zły „hash” (SHA-1, 40 znaków szesnastkowych)".into()),
                };
                self.emit(Event::AvatarHint {
                    jid,
                    hash,
                    pep: false,
                });
            }
            "avatar" => {
                let jid = self.avatar_jid(args)?;
                match args.get("data") {
                    None | Some(Value::Null) => self.emit(Event::AvatarHint {
                        jid,
                        hash: None,
                        pep: false,
                    }),
                    Some(Value::String(d)) => {
                        if d.len() > hejka_core::media::MAX_AVATAR * 4 / 3 + 4 {
                            return Err("awatar jest za duży".into());
                        }
                        let data = B64.decode(d).map_err(|_| "zły „data” (base64)")?;
                        if hejka_core::media::check_avatar(&data).is_none() {
                            return Err(
                                "awatar nie jest obrazkiem PNG, JPEG, GIF ani WebP w limicie"
                                    .into(),
                            );
                        }
                        let hash = match version_arg(args)? {
                            Some(v) => avatar_key(&jid, &v),
                            None => hejka_xmpp::sha1_hex(&data),
                        };
                        self.emit(Event::Avatar { jid, hash, data });
                    }
                    Some(_) => return Err("zły „data”".into()),
                }
            }
            "notify" => {
                let title = args
                    .get("title")
                    .and_then(Value::as_str)
                    .map(|t| contact::clean_text(t, MAX_NOTIFY_TITLE))
                    .unwrap_or_default();
                let text = args
                    .get("text")
                    .and_then(Value::as_str)
                    .map(|t| contact::clean_text(t, MAX_NOTIFY_TEXT))
                    .filter(|t| !t.is_empty())
                    .ok_or("brak „text”")?;
                self.notify(title, text)?;
            }
            "news-source" | "news-item" if self.v3() => {
                let host = self
                    .cfg
                    .host
                    .clone()
                    .ok_or("widok powiadomień niedostępny")?;
                host.news(name, args)?;
            }
            "info" => {
                let rows = info_rows(args)?;
                let host = self.cfg.host.clone().ok_or("strona wtyczki niedostępna")?;
                host.info(&rows)?;
            }
            "storage-get" | "storage-set" => {
                let host = self.cfg.host.clone().ok_or("dane wtyczki niedostępne")?;
                let key = args
                    .get("key")
                    .and_then(Value::as_str)
                    .filter(|k| !k.is_empty() && k.len() <= MAX_STORAGE_KEY)
                    .ok_or("zły „key”")?;
                if name == "storage-set" {
                    let value = match args.get("value") {
                        None | Some(Value::Null) => None,
                        Some(Value::String(v)) => Some(v.clone()),
                        Some(_) => return Err("wartość musi być tekstem albo null".into()),
                    };
                    host.storage_set(key, value)?;
                } else {
                    let value = host.storage_get(key)?;
                    let ev = self.event("storage", json!({ "key": key, "value": value }));
                    self.queue.push_back(ev);
                }
            }
            "http-get" => self.http(args, false)?,
            "http-post" => self.http(args, true)?,
            "directory-result" => self.directory_result(args)?,
            other if self.v3() => return self.action_v3(other, args),
            other => return Err(format!("nieznana akcja „{other}”")),
        }
        Ok(())
    }

    /// Akcje API 3.
    fn action_v3(&mut self, name: &str, args: &Value) -> Result<(), String> {
        match name {
            "keypair-create" => {
                // Klucz liczony natywnie poza wątkiem sesji (losowość systemu); wynik – zdarzenie
                // `keypair`.
                let id = self.keys.begin(args)?;
                let tx = self.sock_tx.clone();
                tokio::spawn(async move {
                    let key = tokio::task::spawn_blocking(keypair::generate)
                        .await
                        .unwrap_or_else(|e| Err(format!("RSA: {e}")));
                    let _ = tx.send(SocketEvent::Keypair(id, Box::new(key))).await;
                });
            }
            "keypair-decrypt" => {
                let ev = self.event("keypair-decrypted", self.keys.decrypt(args)?);
                self.queue.push_back(ev);
            }
            "keypair-drop" => self.keys.drop_key(args)?,
            "dialog" => {
                let host = self.cfg.host.clone().ok_or("okna wtyczki niedostępne")?;
                let d = Dialog::parse(args)?;
                // Nowe okno tylko po zamknięciu poprzedniego; ten sam `request` – odświeżenie.
                if self.dialog.as_ref().is_some_and(|o| o.request != d.request) {
                    return Err("okno wtyczki już jest otwarte (najpierw „dialog-close”)".into());
                }
                host.dialog(Some(&d))?;
                self.dialog = Some(d);
                self.kept = None;
            }
            "hook-register" | "hook-send" => {
                let host = self.cfg.host.clone().ok_or("zaczepy niedostępne")?;
                let hook = args
                    .get("name")
                    .and_then(Value::as_str)
                    .ok_or("brak „name”")?;
                if name == "hook-register" {
                    host.hook_register(hook)?;
                } else {
                    let data = args.get("data").cloned().unwrap_or(Value::Null);
                    host.hook_send(hook, data)?;
                }
            }
            "account-password" => {
                let host = self.cfg.host.clone().ok_or("zmiana hasła niedostępna")?;
                let password = args
                    .get("password")
                    .and_then(Value::as_str)
                    .ok_or("brak „password”")?;
                if args.get("source").and_then(Value::as_str) == Some("network") {
                    // Hasło z sieci (np. token po logowaniu w oknie wtyczki) – tylko niedługo po
                    // potwierdzeniu przez użytkownika w oknie tej sesji i raz na takie działanie.
                    check_network_password(password)?;
                    if !self
                        .network_grant
                        .is_some_and(|t| t.elapsed() <= NETWORK_PASSWORD_GRANT)
                    {
                        return Err(
                            "hasło z sieci bez wcześniejszego potwierdzenia w oknie wtyczki".into(),
                        );
                    }
                    self.network_grant = None;
                } else {
                    // Tylko hasło wpisane przez użytkownika w oknie wtyczki (po jego potwierdzeniu
                    // przyciskiem) – wtyczka nie podmieni hasła po cichu.
                    if !self.typed_passwords.iter().any(|p| p == password) {
                        return Err("hasło nie pochodzi z okna wtyczki".into());
                    }
                    self.typed_passwords.clear();
                }
                let secret = Secret::new(password.to_owned()).map_err(|e| e.to_string())?;
                host.account_password(secret)?;
            }
            "vcard" => {
                let id = str_id(args, "id")?;
                let mut card: hejka_core::vcard::VCard = match args.get("card") {
                    None | Some(Value::Null) => Default::default(),
                    Some(c) => {
                        serde_json::from_value(c.clone()).map_err(|e| format!("zła „card”: {e}"))?
                    }
                };
                card.clean();
                let jid = (id != self.cfg.login).then(|| self.jid(id));
                self.emit(Event::VCard {
                    jid,
                    card: Box::new(card),
                });
            }
            // Sieć zapisała własną wizytówkę (`vcard-set`).
            "vcard-saved" => {
                if !self.has("vcard") {
                    return Err("sieć bez funkcji „vcard” w protocol.features".into());
                }
                self.emit(Event::VCardSaved);
            }
            // Sieć zapisała (albo usunęła) własny awatar (`avatar-set`).
            "avatar-saved" => {
                if !self.has("avatar") {
                    return Err("sieć bez funkcji „avatar” w protocol.features".into());
                }
                let pending = self.own_avatar.take().ok_or("brak zapisu awatara w toku")?;
                self.emit(Event::AvatarPublished);
                let jid = self.jid(&self.cfg.login.clone());
                match pending {
                    Some(data) => {
                        let hash = hejka_xmpp::sha1_hex(&data);
                        self.emit(Event::Avatar { jid, hash, data });
                    }
                    None => self.emit(Event::AvatarHint {
                        jid,
                        hash: None,
                        pep: false,
                    }),
                }
            }
            "message-ack" => {
                let from = self.jid(str_id(args, "from")?);
                let id = args
                    .get("id")
                    .and_then(Value::as_str)
                    .filter(|i| hejka_xmpp::valid_message_id(i))
                    .ok_or("zły „id”")?
                    .to_owned();
                match args.get("state").and_then(Value::as_str) {
                    Some("delivered") => self.emit(Event::Delivered { from, id }),
                    Some("read") => self.emit(Event::Displayed { from, id }),
                    _ => return Err("„state”: delivered albo read".into()),
                }
            }
            "message-error" => {
                let to = str_id(args, "to")?;
                let text = reason(args, "text");
                // Na razie komunikat programu – okno rozmowy nie ma błędów przy pojedynczych wiadomościach.
                self.emit(Event::Error(if text.is_empty() {
                    format!("Wiadomość do {to} nie została wysłana")
                } else {
                    format!("Wiadomość do {to} nie została wysłana: {text}")
                }));
            }
            "attention" => {
                let from = self.jid(str_id(args, "from")?);
                self.emit(Event::Attention { from });
            }
            // Przeczytane w innym programie na tym koncie: rozmowa (`from`) albo konferencja
            // (`room`, w której jesteśmy). Nieznaną konferencję pomijamy po cichu.
            "read-elsewhere" => {
                let peer = match (args.get("from"), args.get("room")) {
                    (Some(_), None) => self.jid(str_id(args, "from")?),
                    (None, Some(_)) => {
                        let room = str_id(args, "room")?;
                        if !(self.rooms_on() && self.rooms.contains(room)) {
                            return Ok(());
                        }
                        format!("{room}@rooms.{}", self.cfg.domain)
                    }
                    _ => return Err("„from” albo „room”".into()),
                };
                self.emit(Event::ReadElsewhere { peer });
            }
            "file-offer" | "file-data" | "file-next" | "file-done" | "file-error" => {
                self.file_action(name, args)?
            }
            "room-joined" | "room-participant" | "room-message" | "room-left"
            | "room-invitation" | "room-subject" => self.room_action(name, args)?,
            "room-list" => self.room_list_result(args)?,
            // Drzewo kanałów (funkcja `channels`, od 0.9.5): całe, sprawdzone w hejka-core.
            "channels" => {
                if !self.room_list_on() || !self.has("channels") {
                    return Err("sieć bez funkcji „channels” w protocol.features".into());
                }
                let items = args.get("items").ok_or("brak „items”")?;
                let nodes = hejka_core::channels::parse(items, &self.cfg.conversation)?;
                self.emit(Event::Channels { nodes });
            }
            "save-file" | "open-file" => self.user_file_action(name, args)?,
            "http-request" => self.http_request(args)?,
            "ws-open" | "ws-send" | "ws-close" => self.ws_action(name, args)?,
            "call-incoming" | "call-proceed" | "call-sdp" | "call-candidate" | "call-servers"
            | "call-ended" => self.call_action(name, args)?,
            "store-get" | "store-set" | "store-keys" => self.store_action(name, args)?,
            "message-correct" | "message-retract" | "message-react" | "history-message"
            | "history-done" | "own-status" | "random-get" => self.change_action(name, args)?,
            "history-page" => self.history_page(args)?,
            "open" | "open-url" => self.open_action(name, args)?,
            "dialog-close" => {
                let request = u32_arg(args, "request").ok_or("brak „request”")?;
                if self.dialog.as_ref().is_some_and(|d| d.request == request)
                    || self.kept.is_some_and(|(r, _)| r == request)
                {
                    self.close_dialog();
                }
            }
            other => return Err(format!("nieznana akcja „{other}”")),
        }
        Ok(())
    }

    /// Zamyka okno wtyczki (koniec sesji, `dialog-close`).
    fn close_dialog(&mut self) {
        let open = self.dialog.take().is_some();
        if (self.kept.take().is_some() || open)
            && let Some(host) = &self.cfg.host
        {
            let _ = host.dialog(None);
        }
    }

    /// `http-get` i `http-post` (`post`): `https://` do hostów z `plugin.http` (`http://` – tylko
    /// z hostów `plain`, bez podanego portu), bez przekierowań i adresów lokalnych; odpowiedź
    /// przychodzi później jako `http-response` z tym samym `request`. `http-post` wysyła tekst
    /// `body` (do [`HTTP_POST_MAX`] bajtów) z typem `type` (domyślnie zwykły tekst w UTF-8).
    fn http(&mut self, args: &Value, post: bool) -> Result<(), String> {
        let id = u32_arg(args, "request").ok_or("brak „request”")?;
        let body = if post { Some(post_body(args)?) } else { None };
        let url = args
            .get("url")
            .and_then(Value::as_str)
            .filter(|u| u.len() <= hejka_xmpp::http::MAX_URL)
            .ok_or("zły „url”")?;
        let max = match args.get("max") {
            None | Some(Value::Null) => HTTP_DEFAULT,
            Some(v) => v
                .as_u64()
                .filter(|n| (1..=HTTP_MAX as u64).contains(n))
                .ok_or_else(|| format!("„max”: od 1 do {HTTP_MAX} bajtów"))?
                as usize,
        };
        let (host, plain) = url_host(url)?;
        if !self.cfg.http.iter().any(|p| host_matches(p, &host)) {
            return Err(format!("serwer „{host}” nie jest na liście „http” wtyczki"));
        }
        if plain && !self.cfg.http_plain.iter().any(|p| host_matches(p, &host)) {
            return Err(format!(
                "z serwera „{host}” tylko przez https:// (bez „plain” w opisie wtyczki)"
            ));
        }
        if self.http.contains(&id) {
            return Err(format!("prośba {id} już trwa"));
        }
        if self.http.len() >= MAX_HTTP {
            return Err(format!("najwięcej {MAX_HTTP} pobrań naraz"));
        }
        self.http.push(id);
        let tx = self.sock_tx.clone();
        let url = url.to_owned();
        let opts = hejka_xmpp::http::Options {
            proxy: self.cfg.network.proxy.clone(),
            allow_local: false,
            no_redirects: true,
            connect_to: self.cfg.http_test,
        };
        tokio::spawn(async move {
            let r = match body {
                Some((body, kind)) => {
                    hejka_xmpp::http::post(&url, body.as_bytes(), &kind, max, &opts).await
                }
                None => hejka_xmpp::http::fetch(&url, max, &opts).await,
            }
            .map(|(data, f)| (data, f.content_type));
            let _ = tx.send(SocketEvent::Http(id, r)).await;
        });
        Ok(())
    }

    fn connection(&mut self, args: &Value) -> Result<(), String> {
        match args.get("state").and_then(Value::as_str) {
            Some("connecting") => self.emit(Event::Connecting),
            Some("online") => self.emit(Event::Online {
                jid: self.jid(&self.cfg.login),
            }),
            Some("retrying") => {
                let secs = args
                    .get("retry_in")
                    .and_then(Value::as_u64)
                    .unwrap_or(30)
                    .clamp(1, 3600);
                self.emit(Event::Retrying {
                    reason: reason(args, "reason"),
                    retry_in: Duration::from_secs(secs),
                });
            }
            Some("auth-failed") => self.emit(Event::AuthFailed {
                reason: reason(args, "reason"),
            }),
            Some("closed") => self.finish(),
            _ => return Err("zły „state”".into()),
        }
        Ok(())
    }
}

/// Treść i typ treści `http-post` (sprawdzone).
pub(crate) fn post_body(args: &Value) -> Result<(String, String), String> {
    let body = match args.get("body") {
        None | Some(Value::Null) => String::new(),
        Some(Value::String(b)) if b.len() <= HTTP_POST_MAX => b.clone(),
        Some(Value::String(_)) => {
            return Err(format!("„body”: najwięcej {HTTP_POST_MAX} bajtów"));
        }
        Some(_) => return Err("„body” musi być tekstem".into()),
    };
    let kind = match args.get("type") {
        None | Some(Value::Null) => POST_TYPE.to_owned(),
        Some(Value::String(t)) if hejka_xmpp::http::content_type_ok(t) => t.clone(),
        Some(_) => return Err("zły „type” (typ/podtyp, opcjonalnie „; charset=…”)".into()),
    };
    Ok((body, kind))
}

/// Przekazywanie danych otwartego gniazda: odebrane – zdarzeniami sesji, od wtyczki – do gniazda;
/// zamknięcie kanału przez wtyczkę kończy połączenie po wysłaniu zaległych danych.
async fn pump<S>(
    id: u32,
    stream: S,
    mut rx: mpsc::UnboundedReceiver<Vec<u8>>,
    events: mpsc::Sender<SocketEvent>,
) where
    S: tokio::io::AsyncRead + tokio::io::AsyncWrite,
{
    let (mut rd, mut wr) = tokio::io::split(stream);
    let mut buf = vec![0u8; READ_CHUNK];
    let result = loop {
        tokio::select! {
            n = rd.read(&mut buf) => match n {
                Ok(0) => break None,
                Ok(n) => {
                    if events.send(SocketEvent::Data(id, buf[..n].to_vec())).await.is_err() {
                        return;
                    }
                }
                Err(e) => break Some(e.to_string()),
            },
            data = rx.recv() => match data {
                Some(d) => {
                    if let Err(e) = wr.write_all(&d).await {
                        break Some(e.to_string());
                    }
                }
                // Wtyczka zamknęła gniazdo.
                None => {
                    let _ = wr.shutdown().await;
                    return;
                }
            },
        }
    };
    let _ = events.send(SocketEvent::Closed(id, result)).await;
}

fn u32_arg(d: &Value, key: &str) -> Option<u32> {
    d.get(key)
        .and_then(Value::as_u64)
        .and_then(|v| u32::try_from(v).ok())
}

/// Najdłuższa wersja awatara (`avatar-hint`, `avatar`).
pub const MAX_AVATAR_VERSION: usize = 64;

/// Wersja awatara z akcji: tekst ASCII bez znaków sterujących, do [`MAX_AVATAR_VERSION`].
fn version_arg(d: &Value) -> Result<Option<String>, String> {
    match d.get("version") {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(v))
            if !v.is_empty()
                && v.len() <= MAX_AVATAR_VERSION
                && v.bytes().all(|b| b.is_ascii_graphic()) =>
        {
            Ok(Some(v.clone()))
        }
        Some(_) => Err(format!(
            "zła „version” (do {MAX_AVATAR_VERSION} znaków ASCII bez spacji)"
        )),
    }
}

/// Klucz pamięci awatarów dla wersji awatara kontaktu sieci bez skrótów obrazków.
fn avatar_key(jid: &str, version: &str) -> String {
    hejka_xmpp::sha1_hex(format!("hejka-avatar-version\0{jid}\0{version}").as_bytes())
}

/// Wiadomość `start`: `host.utc_offset` (od 0.9.3) – przesunięcie strefy czasowej systemu w minutach
/// (moduł nie zna strefy, a sieci podają czas w UTC, np. znaczniki dat Discorda).
fn start_message(cfg: &Config, utc_offset: i32) -> Value {
    json!({
        "api": cfg.api, "type": "start",
        "plugin": { "id": cfg.plugin, "name": cfg.name, "version": cfg.version },
        "settings": cfg.settings,
        "host": {
            "api": API,
            "version": env!("CARGO_PKG_VERSION"),
            "utc_offset": utc_offset.clamp(-MAX_UTC_OFFSET, MAX_UTC_OFFSET),
        },
    })
}

/// Strefy czasowe mieszczą się w UTC−12 … UTC+14.
const MAX_UTC_OFFSET: i32 = 14 * 60;

fn utc_offset_minutes() -> i32 {
    chrono::Local::now().offset().local_minus_utc() / 60
}

fn str_id<'a>(d: &'a Value, key: &str) -> Result<&'a str, String> {
    d.get(key)
        .and_then(Value::as_str)
        .filter(|i| valid_id(i))
        .ok_or_else(|| format!("zły „{key}”"))
}

fn availability(d: &Value) -> Result<Availability, String> {
    d.get("status")
        .cloned()
        .and_then(|s| serde_json::from_value(s).ok())
        .ok_or_else(|| "zły „status”".into())
}

/// Czas wysłania wiadomości zaległej (`time`, sekundy od 1970 UTC); `None` – bez czasu.
fn sent_time(d: &Value) -> Result<Option<i64>, String> {
    match d.get("time") {
        None | Some(Value::Null) => Ok(None),
        Some(v) => {
            let t = v.as_i64().ok_or("zły „time”")?;
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_secs() as i64);
            // Czas spoza rozsądnego zakresu – wiadomość bez czasu (jak bieżąca).
            Ok((MIN_TIME..=now + FUTURE_SLACK).contains(&t).then_some(t))
        }
    }
}

/// Dane `contact-add` z zaproszeniem od programu (obce – sprawdzane): adres, nazwa do 64 znaków,
/// grupy (teksty do 64 znaków, najwyżej `MAX_GROUPS`, bez pustych i powtórzeń); bez adresu – `None`.
fn add_with_invite(d: &Value) -> Option<(String, String, Vec<String>)> {
    let jid = d.get("jid")?.as_str()?.to_owned();
    let name = d
        .get("name")
        .and_then(Value::as_str)
        .map(|n| contact::clean_text(n, 64))
        .unwrap_or_default();
    let mut groups: Vec<String> = Vec::new();
    for g in d
        .get("groups")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let g = g
            .as_str()
            .map(|g| contact::clean_text(g, 64))
            .unwrap_or_default();
        if !g.is_empty() && !groups.contains(&g) && groups.len() < contact::MAX_GROUPS {
            groups.push(g);
        }
    }
    Some((jid, name, groups))
}

fn is_sha1(h: &str) -> bool {
    h.len() == 40 && h.bytes().all(|b| b.is_ascii_hexdigit())
}

/// Host z adresu `https://host[:port]/…` (małymi literami); inny schemat, dane logowania
/// w adresie albo zły host – błąd.
/// Host adresu pobrania i czy to zwykłe HTTP (wtedy bez portu – tylko 80).
fn url_host(url: &str) -> Result<(String, bool), String> {
    let (rest, plain) = if let Some(r) = url.strip_prefix("https://") {
        (r, false)
    } else if let Some(r) = url.strip_prefix("http://") {
        (r, true)
    } else {
        return Err("tylko adresy https:// (albo http:// z hostów „plain”)".into());
    };
    let auth = rest.split(['/', '?', '#']).next().unwrap_or("");
    if auth.contains('@') || auth.contains('[') || (plain && auth.contains(':')) {
        return Err("zły host w adresie".into());
    }
    let host = auth.split(':').next().unwrap_or("").to_ascii_lowercase();
    let ok = !host.is_empty()
        && host.len() <= 253
        && host.contains('.')
        && host.parse::<std::net::IpAddr>().is_err()
        && host
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-'));
    if ok {
        Ok((host, plain))
    } else {
        Err("zły host w adresie".into())
    }
}

/// Host pasuje do wzoru `plugin.http`: nazwa dokładna albo `*.domena` (tylko poddomeny).
fn host_matches(pattern: &str, host: &str) -> bool {
    match pattern.strip_prefix("*.") {
        Some(d) => host
            .strip_suffix(d)
            .is_some_and(|rest| rest.len() > 1 && rest.ends_with('.')),
        None => host == pattern,
    }
}

fn reason(d: &Value, key: &str) -> String {
    d.get(key)
        .and_then(Value::as_str)
        .map(|t| contact::clean_text(t, MAX_REASON))
        .unwrap_or_default()
}

#[cfg(test)]
mod tests;

/// Priorytet obecności z argumentów wtyczki (`priority`, -128..127 jak RFC 6121; brak – 0).
fn presence_priority(args: &Value) -> Result<i8, String> {
    match args.get("priority") {
        None | Some(Value::Null) => Ok(0),
        Some(v) => v
            .as_i64()
            .and_then(|n| i8::try_from(n).ok())
            .ok_or_else(|| "„priority” poza zakresem -128..127".to_owned()),
    }
}

/// Jak długo po potwierdzeniu w oknie wtyczki można zapisać hasło konta uzyskane z sieci
/// (`account-password` z `source: "network"` – np. logowanie kodem QR trwa, aż użytkownik
/// zeskanuje kod telefonem).
pub const NETWORK_PASSWORD_GRANT: Duration = Duration::from_secs(600);
/// Najdłuższe hasło konta z sieci (bajty).
pub const MAX_NETWORK_PASSWORD: usize = 4096;

/// Hasło konta uzyskane z sieci: niepuste, do [`MAX_NETWORK_PASSWORD`] bajtów, bez znaków
/// sterujących.
fn check_network_password(p: &str) -> Result<(), String> {
    if p.is_empty() || p.len() > MAX_NETWORK_PASSWORD || p.chars().any(char::is_control) {
        return Err("złe hasło z sieci (puste, za długie albo ze znakami sterującymi)".into());
    }
    Ok(())
}
