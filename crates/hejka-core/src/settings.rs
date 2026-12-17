//! Ustawienia programu (`settings.json`). Plik pochodzi z dysku, więc po wczytaniu każda
//! wartość przechodzi przez [`Settings::sanitize`]: wartości spoza zakresu wracają do domyślnych
//! albo są przycinane. Nieznane pola są pomijane (zgodność z nowszymi wersjami).

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::contact::{MAX_NAME, clean_status, clean_text};
use crate::room::clean_nick;
use crate::roster::SortKey;

/// Najmniejszy i największy rozmiar okna listy kontaktów (piksele CSS).
pub const MAIN_WIDTH: (u32, u32) = (200, 4000);
pub const MAIN_HEIGHT: (u32, u32) = (300, 4000);
/// Najdłuższy identyfikator dodatku (skórki, zestawu emotikon, zestawu dźwięków).
pub const MAX_ADDON_ID: usize = 64;
/// Najwięcej zestawów emotikon i wyłączonych zdarzeń dźwiękowych w ustawieniach.
pub const MAX_ADDON_LIST: usize = 64;
/// Najdłuższy próg automatycznej zmiany stanu (minuty).
pub const MAX_AUTO_MINUTES: u32 = 999;
/// Najwięcej pozycji na listach grup w ustawieniach.
pub const MAX_GROUP_LIST: usize = 256;
/// Najwięcej zapamiętanych opisów.
pub const MAX_RECENT_STATUSES: usize = 20;
/// Najwięcej zaufanych certyfikatów, oznaczonych kontaktów (na listę) i ulubionych pokoi.
pub const MAX_TRUSTED_CERTS: usize = 100;
pub const MAX_MARKED: usize = 1000;
pub const MAX_FAVORITE_ROOMS: usize = 100;
/// Najwięcej serwerów rozmów listy pokoi i najdłuższa nazwa serwera (znaki).
pub const MAX_CHAT_SERVERS: usize = 100;
pub const MAX_CHAT_SERVER_NAME: usize = 64;
/// Najdłuższy czas wyświetlania dymka (sekundy).
pub const MAX_POPUP_SECONDS: u32 = 60;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// Język interfejsu (na razie tylko „pl”).
    pub language: String,
    /// Identyfikator skórki (dodatek albo wbudowana „standard”).
    pub skin: String,
    /// Wygląd systemowy (bez skórki) i przezroczystość okien Windows.
    pub appearance: AppearanceSettings,
    /// Pokazywanie niedostępnych kontaktów na liście.
    pub show_offline: bool,
    /// Etap 12a: kontakty sieci z dodatków (GG, IRC…) w jednej grupie na konto (nazwa sieci; przy kilku
    /// kontach sieci – „Sieć (login)”) zamiast grup z listy sieci. Tylko widok. Nie-logiczna – wyłączone.
    #[serde(deserialize_with = "bool_or_default")]
    pub net_groups: bool,
    /// Opisy kontaktów pod nazwą na liście.
    pub show_descriptions: bool,
    /// Klucze sortowania kontaktów (okno sortowania).
    pub sort: Vec<SortKey>,
    /// Grupy na szczycie listy, w tej kolejności.
    pub group_order: Vec<String>,
    /// Zwinięte grupy.
    pub collapsed_groups: Vec<String>,
    /// Grupy, w których widać tylko dostępne kontakty – przełącznik w nagłówku grupy (wzór: `CC_GROUPVIS`,
    /// „Pokaż/Ukryj kontakty rozłączone”); kontakty „zawsze widoczne” zostają.
    pub online_groups: Vec<String>,
    /// Grupy dodane bez kontaktów (serwer XMPP pustych grup nie przechowuje).
    pub extra_groups: Vec<String>,
    pub chat: ChatSettings,
    /// Transfery plików i obrazki z odnośników (etap 6).
    pub transfers: TransferSettings,
    pub emoticons: EmoticonSettings,
    pub sounds: SoundSettings,
    /// Urządzenia rozmów audio/wideo (strona „Kamera i mikrofon”).
    pub media: MediaSettings,
    pub auto: AutoSettings,
    pub network: NetworkSettings,
    pub statuses: StatusSettings,
    pub notify: NotifySettings,
    pub marks: ContactMarks,
    /// Ulubione pokoje rozmów (widok „Czaty”).
    pub favorite_rooms: Vec<FavoriteRoom>,
    /// Usunięte ulubione pokoje, których zakładki czekają na usunięcie z serwerów.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub removed_rooms: Vec<RemovedRoom>,
    /// Lista pokoi rozmów: serwery spoza kont i filtr.
    pub room_list: RoomListSettings,
    /// Zamknięcie okna listy chowa je do zasobnika (domyślnie nie: nie każdy pulpit pokazuje ikony).
    pub hide_on_close: bool,
    /// „Pokazuj ekran powitalny” – przy starcie obrazek skórki (`skin.splash`), jeśli go ma; domyślnie
    /// nie (jak AQQ-RS).
    pub show_splash: bool,
    pub main_window: WindowGeometry,
    /// Opcje skórek (zakładka „Aktywna skórka” okna „Dostosuj wygląd”), osobno dla każdej skórki.
    pub skin_options: SkinOptionValues,
    /// Telefon: nowy interfejs dotykowy (etap 13, eksperyment) i jego opcje.
    pub touch: TouchSettings,
}

/// Wielkość czcionki wiadomości w rozmowie na telefonie (szczypanie, etap 13 D) – procent, zakres.
pub const CHAT_FONT_MIN: u32 = 80;
pub const CHAT_FONT_MAX: u32 = 160;

/// Interfejs dotykowy telefonu (etap 13, ponad wzór – wzór nie miał wersji na telefon). Opcje działają
/// tylko na telefonie; na komputerze program ich nie czyta. Odczyt tolerancyjny: brak pola albo wartość
/// nie-logiczna – domyślna (`modern` – wyłączony), liczba spoza zakresu – przycięta w [`Settings::sanitize`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "serde_json::Value")]
pub struct TouchSettings {
    /// „Nowy interfejs telefonu (eksperyment)”: arkusze, dolny pasek, gesty. Wyłączony – telefon jak w 0.6.0.
    pub modern: bool,
    /// „Gesty przesuwania” (wiersze, widoki, wiadomości); przytrzymanie działa zawsze.
    pub swipes: bool,
    /// „Pasek widoków na dole ekranu” (wariant B – decyzja użytkownika 2026-12-10); wyłączony – u góry.
    pub bottom_bar: bool,
    /// Wielkość czcionki wiadomości w rozmowie (procent, [`CHAT_FONT_MIN`]–[`CHAT_FONT_MAX`]).
    pub chat_font: u32,
}

impl Default for TouchSettings {
    fn default() -> Self {
        Self {
            modern: false,
            swipes: true,
            bottom_bar: true,
            chat_font: 100,
        }
    }
}

impl From<serde_json::Value> for TouchSettings {
    fn from(v: serde_json::Value) -> Self {
        let d = Self::default();
        let flag = |key: &str, default: bool| {
            v.get(key)
                .and_then(serde_json::Value::as_bool)
                .unwrap_or(default)
        };
        let font = v
            .get("chat_font")
            .and_then(serde_json::Value::as_u64)
            .map_or(d.chat_font, |n| {
                n.clamp(u64::from(CHAT_FONT_MIN), u64::from(CHAT_FONT_MAX)) as u32
            });
        Self {
            modern: flag("modern", d.modern),
            swipes: flag("swipes", d.swipes),
            bottom_bar: flag("bottom_bar", d.bottom_bar),
            chat_font: font,
        }
    }
}

/// Najwięcej skórek z zapisanymi opcjami i opcji jednej skórki.
pub const MAX_SKINS_WITH_OPTIONS: usize = 64;
pub const MAX_SKIN_OPTIONS: usize = 32;

/// Wartości opcji skórek: skórka → opcja → `true` / `false` albo identyfikator wyboru. Czy wartość
/// pasuje do opcji, sprawdza skórka (`hejka-theme`); tutaj – tylko kształt. Odczyt tolerancyjny: zły
/// kształt, nazwa albo wartość – pomijane.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "serde_json::Value")]
pub struct SkinOptionValues(pub BTreeMap<String, BTreeMap<String, serde_json::Value>>);

/// Identyfikator opcji albo wyboru skórki (jak w `hejka-theme`): małe litery, cyfry, `-`, od litery.
fn is_skin_option_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 32
        && id.as_bytes()[0].is_ascii_lowercase()
        && id
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

impl From<serde_json::Value> for SkinOptionValues {
    fn from(v: serde_json::Value) -> Self {
        let mut out = BTreeMap::new();
        let Some(skins) = v.as_object() else {
            return Self(out);
        };
        for (skin, opts) in skins.iter().take(MAX_SKINS_WITH_OPTIONS) {
            let Some(opts) = opts.as_object().filter(|_| is_valid_addon_id(skin)) else {
                continue;
            };
            let values: BTreeMap<_, _> = opts
                .iter()
                .filter(|(id, v)| {
                    is_skin_option_id(id)
                        && (v.is_boolean() || v.as_str().is_some_and(is_skin_option_id))
                })
                .take(MAX_SKIN_OPTIONS)
                .map(|(id, v)| (id.clone(), v.clone()))
                .collect();
            if !values.is_empty() {
                out.insert(skin.clone(), values);
            }
        }
        Self(out)
    }
}

/// Przezroczystość okien Windows (efekt systemu za tłem okna) przy wyglądzie systemowym.
/// Odczyt z pliku jest tolerancyjny: nieznana wartość to [`Fluent::None`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", from = "String")]
pub enum Fluent {
    #[default]
    None,
    Mica,
    Acrylic,
    MicaAlt,
}

impl From<String> for Fluent {
    fn from(v: String) -> Self {
        match v.as_str() {
            "mica" => Self::Mica,
            "acrylic" => Self::Acrylic,
            "mica-alt" => Self::MicaAlt,
            _ => Self::None,
        }
    }
}

/// Sortowanie trybu Kontakty centrum akcji (wzór: menu „Sortowanie:” centrum akcji). „Sieć”
/// i „Ulubione” – na razie alfabetycznie (jedna sieć, bez statystyk rozmów). Odczyt z pliku jest
/// tolerancyjny: nieznana wartość to [`ContactSort::Status`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase", from = "String")]
pub enum ContactSort {
    Name,
    #[default]
    Status,
    Network,
    Recent,
    Favorites,
}

impl From<String> for ContactSort {
    fn from(v: String) -> Self {
        match v.as_str() {
            "name" => Self::Name,
            "network" => Self::Network,
            "recent" => Self::Recent,
            "favorites" => Self::Favorites,
            _ => Self::Status,
        }
    }
}

/// Widok okna głównego po uruchomieniu (etap 11, ponad wzór). `Auto` – według platformy: na komputerze
/// Kontakty (jak wzór), na telefonie Powiadomienia (decyzja użytkownika 2026-12-08). Odczyt z pliku
/// jest tolerancyjny: nieznana wartość to [`StartView::Auto`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase", from = "String")]
pub enum StartView {
    #[default]
    Auto,
    Contacts,
    Events,
}

impl From<String> for StartView {
    fn from(v: String) -> Self {
        match v.as_str() {
            "contacts" => Self::Contacts,
            "events" => Self::Events,
            _ => Self::Auto,
        }
    }
}

/// Styl okna głównego (wzór: „Styl okna głównego” w oknie dostosowania wyglądu AQQ 3.0).
/// `Auto` – według platformy: na komputerze Normalny, na Androidzie Kompaktowy. Odczyt
/// z pliku jest tolerancyjny: nieznana wartość to [`MainStyle::Auto`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase", from = "String")]
pub enum MainStyle {
    #[default]
    Auto,
    /// Pasek menu i pasek widoków.
    Normal,
    /// Bez paska menu: przycisk menu kompaktowego z ikoną stanu obok przycisków widoków.
    Compact,
    /// Pasek menu zostaje, a przycisk menu kompaktowego i przyciski widoków są też w pasku tytułu
    /// własnej ramki; bez własnej ramki – jak [`MainStyle::Normal`].
    Hybrid,
}

impl From<String> for MainStyle {
    fn from(v: String) -> Self {
        match v.as_str() {
            "normal" => Self::Normal,
            "compact" => Self::Compact,
            "hybrid" => Self::Hybrid,
            _ => Self::Auto,
        }
    }
}

/// Kolorystyka skórki: barwa 0..359°, nasycenie i jasność −100..100 % (wzór: suwaki
/// „Kolorystyka stylizacji okien”). Odczyt z pliku sprowadza wartości do zakresu, a wartość
/// nie-liczbową zamienia na 0.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "serde_json::Value")]
pub struct SkinColors {
    pub hue: i16,
    pub saturation: i16,
    pub brightness: i16,
}

impl SkinColors {
    /// Wartości sprowadzone do zakresu (barwa – modulo 360).
    pub fn new(hue: i64, saturation: i64, brightness: i64) -> Self {
        Self {
            hue: hue.rem_euclid(360) as i16,
            saturation: saturation.clamp(-100, 100) as i16,
            brightness: brightness.clamp(-100, 100) as i16,
        }
    }

    /// Kolorystyka domyślna – skórka bez zmian.
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

impl From<serde_json::Value> for SkinColors {
    fn from(v: serde_json::Value) -> Self {
        let num = |key: &str| {
            v.get(key)
                .and_then(serde_json::Value::as_f64)
                .filter(|f| f.is_finite())
                .unwrap_or(0.0)
                .round() as i64 // poza zakresem i64 – nasycenie, potem `new` sprowadza do zakresu
        };
        Self::new(num("hue"), num("saturation"), num("brightness"))
    }
}

/// Wygląd okien. `system` – skórkowanie wyłączone (barwy, czcionka i kontrolki systemu); wybrana
/// skórka zostaje w [`Settings::skin`] i wraca po wyłączeniu.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AppearanceSettings {
    pub system: bool,
    /// Działa tylko na Windows i tylko przy wyglądzie systemowym.
    pub fluent: Fluent,
    /// Styl okna głównego (okno „Dostosuj wygląd”).
    pub main_style: MainStyle,
    /// Kolorystyka skórki (okno „Dostosuj wygląd”); nie działa przy wyglądzie systemowym
    /// i w skórce, która ją blokuje (`skin.recolor: false`).
    pub colors: SkinColors,
    /// Pozostałe opcje okna „Dostosuj wygląd” (lista, okno rozmowy, efekty).
    pub options: WindowOptions,
    /// „Własna ramka okien” wyłączona – okna z ramką systemu, choć skórka ma własną (`skin.frame`).
    /// Domyślnie (`false`) ramka skórki, gdy skórka ją ma. Nie-logiczna wartość – domyślna.
    #[serde(deserialize_with = "bool_or_default")]
    pub system_frame: bool,
}

/// Wartość logiczna z pliku; inna – `false` (plik ustawień nie przepada).
fn bool_or_default<'de, D: serde::Deserializer<'de>>(d: D) -> Result<bool, D::Error> {
    Ok(serde_json::Value::deserialize(d)?
        .as_bool()
        .unwrap_or(false))
}

/// Wartość logiczna z pliku; inna – `true` (opcja domyślnie włączona).
fn bool_or_true<'de, D: serde::Deserializer<'de>>(d: D) -> Result<bool, D::Error> {
    Ok(serde_json::Value::deserialize(d)?.as_bool().unwrap_or(true))
}

/// Opcje wyglądu okien (wzór: okno dostosowania wyglądu kompozycji AQQ 3.0 – „Lista kontaktów”, „Okno
/// rozmowy”, „Efekty wizualne”; domyślne jak w świeżej instalacji wzoru, za AQQ-RS `ContactsOptions`
/// i `ThemeOptions`). W oknach jako atrybuty `data-hk-opt-*`. Odczyt tolerancyjny: brak albo wartość
/// nie-logiczna – domyślna.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "serde_json::Value")]
pub struct WindowOptions {
    /// „Wyświetlaj awatary” (działanie – z awatarami etapu 6).
    pub avatars: bool,
    /// Awatar tylko przy zaznaczonym kontakcie (inaczej – zawsze).
    pub avatars_selected_only: bool,
    /// „Nie wyświetlaj pustych awatarów”.
    pub hide_empty_avatars: bool,
    /// „Wyświetlaj identyfikator JID”.
    pub jid: bool,
    /// JID tylko przy zaznaczonym kontakcie (inaczej – zawsze).
    pub jid_selected_only: bool,
    /// „Wyświetlaj nagłówek z informacjami o kontach” – karta konta nad listą.
    pub account_header: bool,
    /// „Wyświetlaj przycisk »Kontakty«” na pasku widoków.
    pub contacts_button: bool,
    /// Okno rozmowy: „Wyświetlaj pasek statusu”.
    pub chat_statusbar: bool,
    /// Okno rozmowy: „Wyświetlaj przycisk z listą zakładek”.
    pub chat_tab_list: bool,
    /// „Rozszerzone efekty wizualne” – cienie i poświaty skórki.
    pub effects: bool,
    /// „Podświetlanie kontrolek” pod kursorem.
    pub glow: bool,
    /// „Animacja okien” – przejścia i animacje.
    pub animations: bool,
}

impl Default for WindowOptions {
    fn default() -> Self {
        Self {
            avatars: true,
            avatars_selected_only: true,
            hide_empty_avatars: false,
            jid: true,
            jid_selected_only: true,
            account_header: true,
            contacts_button: true,
            chat_statusbar: true,
            chat_tab_list: true,
            effects: true,
            glow: true,
            animations: true,
        }
    }
}

impl From<serde_json::Value> for WindowOptions {
    fn from(v: serde_json::Value) -> Self {
        let d = Self::default();
        let flag = |key: &str, default: bool| {
            v.get(key)
                .and_then(serde_json::Value::as_bool)
                .unwrap_or(default)
        };
        Self {
            avatars: flag("avatars", d.avatars),
            avatars_selected_only: flag("avatars_selected_only", d.avatars_selected_only),
            hide_empty_avatars: flag("hide_empty_avatars", d.hide_empty_avatars),
            jid: flag("jid", d.jid),
            jid_selected_only: flag("jid_selected_only", d.jid_selected_only),
            account_header: flag("account_header", d.account_header),
            contacts_button: flag("contacts_button", d.contacts_button),
            chat_statusbar: flag("chat_statusbar", d.chat_statusbar),
            chat_tab_list: flag("chat_tab_list", d.chat_tab_list),
            effects: flag("effects", d.effects),
            glow: flag("glow", d.glow),
            animations: flag("animations", d.animations),
        }
    }
}

/// Rodzaj serwera pośredniczącego (proxy).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ProxyKind {
    #[default]
    None,
    Http,
    Socks5,
    Socks4,
}

/// Serwer pośredniczący. Hasło jest w `secrets.json`, nie tutaj.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ProxySettings {
    pub kind: ProxyKind,
    pub host: String,
    pub port: u16,
    pub login: String,
}

/// Sieć: pośrednik i zaufane certyfikaty (odciski SHA-256 `AA:BB:…`).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct NetworkSettings {
    pub proxy: ProxySettings,
    pub trusted_certs: Vec<String>,
    /// Bramka powiadomień push (XEP-0357, Android): adres usługi bez zasobu (`push.example.org`);
    /// pusty – bez push, stałe połączenie w usłudze w tle.
    pub push_gateway: String,
}

/// Adres bramki push: domena albo `nazwa@domena`, małe litery, cyfry, `.`, `-`, `_`, do 255 znaków.
pub fn valid_push_gateway(s: &str) -> bool {
    let (local, domain) = s.split_once('@').unwrap_or(("x", s));
    let part = |p: &str, dots: bool| {
        !p.is_empty()
            && p.chars().all(|c| {
                c.is_ascii_lowercase()
                    || c.is_ascii_digit()
                    || c == '-'
                    || c == '_'
                    || (dots && c == '.')
            })
    };
    s.len() <= 255
        && part(local, true)
        && part(domain, true)
        && domain.contains('.')
        && !domain.starts_with('.')
        && !domain.ends_with('.')
        && !domain.contains("..")
}

/// Zapamiętane opisy (lista w oknie zmiany opisu).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct StatusSettings {
    /// Nowe opisy trafiają na listę same.
    pub remember: bool,
    /// Ostatnie opisy, najnowszy pierwszy.
    pub recent: Vec<String>,
    /// „Pokazuj słuchany utwór”: utwór podany przez wtyczkę (API 3, `now-playing`) trafia do
    /// kontaktów kont Jabber (XEP-0118). Domyślnie wyłączone – to informacja o użytkowniku.
    pub publish_tune: bool,
}

impl Default for StatusSettings {
    fn default() -> Self {
        Self {
            remember: true,
            recent: Vec::new(),
            publish_tune: false,
        }
    }
}

/// Dymki powiadomień.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct NotifySettings {
    /// Dymki w ogóle.
    pub popups: bool,
    /// Czas wyświetlania (sekundy, 1–60).
    pub seconds: u32,
    /// Dymek przy wiadomości, gdy okno rozmów nie jest aktywne.
    pub on_message: bool,
    /// Dymek, gdy kontakt staje się dostępny (wszystkie kontakty; „Daj mi znać” – zawsze).
    pub on_online: bool,
    /// Rodzaje zdarzeń w widoku „Powiadomienia” i w jego liczniku (etap 11).
    pub events: crate::events::EventKinds,
    /// Telefon (etap 12d, ponad wzór): nadawca i treść wiadomości w powiadomieniu także na zablokowanym
    /// ekranie; wyłączone – tam tylko „Nowa wiadomość”. Nie-logiczna wartość – włączone.
    #[serde(deserialize_with = "bool_or_true")]
    pub lock_screen_content: bool,
}

impl Default for NotifySettings {
    fn default() -> Self {
        Self {
            popups: true,
            seconds: 6,
            on_message: true,
            on_online: false,
            events: crate::events::EventKinds::default(),
            lock_screen_content: true,
        }
    }
}

/// Oznaczenia kontaktów (adresy bez zasobu, małe litery).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ContactMarks {
    /// VIP – na szczycie grupy, z wyróżnieniem.
    pub vip: Vec<String>,
    /// Widoczni także przy ukrywaniu niedostępnych.
    pub always_visible: Vec<String>,
    /// „Daj mi znać”, gdy będzie dostępny – jednorazowo.
    pub notify_online: Vec<String>,
}

/// Ulubiony pokój rozmów.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct FavoriteRoom {
    /// Adres pokoju (`pokoj@usluga`).
    pub room: String,
    /// Nazwa na liście (pusta – adres).
    pub name: String,
    /// Pseudonim (pusty – domyślny konta).
    pub nick: String,
    /// Wejście po połączeniu.
    pub autojoin: bool,
    /// Konta, na których serwerze zakładka (XEP-0402) była taka sama przy ostatnim porównaniu –
    /// brak jej tam później znaczy, że usunięto ją na innym urządzeniu.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub synced: Vec<u32>,
}

/// Ulubiony pokój usunięty w programie, którego zakładkę trzeba jeszcze usunąć z serwerów kont
/// `accounts` (rozłączonych w chwili usunięcia).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct RemovedRoom {
    pub room: String,
    pub accounts: Vec<u32>,
}

/// Najwięcej kont przy jednym wpisie (zakładki).
const MAX_ROOM_ACCOUNTS: usize = 32;

fn clean_accounts(list: &mut Vec<u32>) {
    let mut out: Vec<u32> = Vec::new();
    for a in list.drain(..) {
        if !out.contains(&a) && out.len() < MAX_ROOM_ACCOUNTS {
            out.push(a);
        }
    }
    *list = out;
}

/// Odcisk SHA-256: 32 bajty szesnastkowo, wielkie litery, rozdzielone `:` (`AA:BB:…`).
pub fn is_fingerprint(s: &str) -> bool {
    s.len() == 95
        && s.split(':').count() == 32
        && s.split(':').all(|b| {
            b.len() == 2
                && b.bytes()
                    .all(|c| c.is_ascii_digit() || (b'A'..=b'F').contains(&c))
        })
}

/// Lista adresów: znormalizowane, bez powtórzeń, najwyżej `max`.
fn clean_jid_list(list: &mut Vec<String>, max: usize) {
    let mut out: Vec<String> = Vec::new();
    for j in list.drain(..) {
        if let Ok(j) = crate::jid::normalize_bare(&j).map(|j| j.to_lowercase())
            && !out.contains(&j)
            && out.len() < max
        {
            out.push(j);
        }
    }
    *list = out;
}

impl FavoriteRoom {
    /// Oczyszczony wpis albo `None`, gdy adres jest błędny.
    pub fn clean(mut self) -> Option<Self> {
        self.room = crate::jid::normalize_bare(self.room.trim())
            .ok()?
            .to_lowercase();
        if !self.room.contains('@') {
            return None;
        }
        self.name = clean_text(&self.name, MAX_NAME);
        self.nick = if self.nick.trim().is_empty() {
            String::new()
        } else {
            clean_nick(&self.nick).unwrap_or_default()
        };
        clean_accounts(&mut self.synced);
        Some(self)
    }
}

/// Serwer rozmów spoza kont (okno „Edycja serwerów rozmów”, wzór `frmChatEditor`).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ChatServer {
    /// Nazwa na liście serwerów.
    pub name: String,
    /// Serwer (domena), na którym szukamy usługi pokoi.
    pub host: String,
    /// Preferowane konto (adres bez zasobu, małe litery); puste – dowolne połączone.
    pub account: String,
}

impl ChatServer {
    /// Domyślna lista serwerów (wzór też miał jeden publiczny serwer rozmów na start): jix.im.
    pub fn defaults() -> Vec<Self> {
        vec![Self {
            name: "jix.im (domyślny)".into(),
            host: "jix.im".into(),
            account: String::new(),
        }]
    }

    /// Oczyszczony wpis albo `None`, gdy nazwa jest pusta albo serwer lub konto są błędne.
    pub fn clean(mut self) -> Option<Self> {
        self.name = clean_text(&self.name, MAX_CHAT_SERVER_NAME);
        self.host = crate::jid::normalize_domain(self.host.trim()).ok()?;
        self.account = match self.account.trim() {
            "" => String::new(),
            a => crate::jid::normalize_bare(a).ok()?.to_lowercase(),
        };
        (!self.name.is_empty()).then_some(self)
    }
}

/// Filtr listy pokoi (menu ustawień listy): „Wszystkie” albo połączenie pozostałych warunków;
/// „Stałe” i „Tymczasowe” wykluczają się. `normalize` – czytelniejsze nazwy pokoi.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct RoomFilter {
    pub all: bool,
    /// Pokoje, których jesteśmy właścicielem albo administratorem.
    pub own: bool,
    pub persistent: bool,
    pub temporary: bool,
    pub no_empty: bool,
    pub normalize: bool,
}

impl Default for RoomFilter {
    fn default() -> Self {
        Self {
            all: true,
            own: false,
            persistent: false,
            temporary: false,
            no_empty: false,
            normalize: false,
        }
    }
}

impl RoomFilter {
    /// Pozycja menu filtra: `all` zdejmuje pozostałe warunki, `persistent`/`temporary`
    /// wykluczają się, pozostałe się przełączają; bez żadnego warunku – wszystkie pokoje.
    pub fn apply(&mut self, action: &str) -> Result<(), String> {
        match action {
            "all" => {
                *self = Self {
                    normalize: self.normalize,
                    ..Self::default()
                }
            }
            "own" => self.own = !self.own,
            "no_empty" => self.no_empty = !self.no_empty,
            "persistent" => {
                self.persistent = !self.persistent;
                self.temporary = false;
            }
            "temporary" => {
                self.temporary = !self.temporary;
                self.persistent = false;
            }
            "normalize" => self.normalize = !self.normalize,
            _ => return Err("Nieznany filtr pokoi".into()),
        }
        if action != "all" && action != "normalize" {
            self.all = false;
        }
        self.sanitize();
        Ok(())
    }

    fn sanitize(&mut self) {
        if self.persistent && self.temporary {
            self.temporary = false;
        }
        if self.all {
            *self = Self {
                normalize: self.normalize,
                ..Self::default()
            };
        }
        if !(self.own || self.persistent || self.temporary || self.no_empty) {
            self.all = true;
        }
    }
}

/// Lista pokoi rozmów.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct RoomListSettings {
    /// Serwery spoza kont; bez zapisanej listy – [`ChatServer::defaults`] (zapisana pusta zostaje pusta).
    pub servers: Vec<ChatServer>,
    pub filter: RoomFilter,
}

impl Default for RoomListSettings {
    fn default() -> Self {
        Self {
            servers: ChatServer::defaults(),
            filter: RoomFilter::default(),
        }
    }
}

/// Emotikony (strona „Emotikony”).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct EmoticonSettings {
    /// Emotki w treści rozmów.
    pub in_chat: bool,
    /// Emotki w opisach kontaktów na liście.
    pub in_descriptions: bool,
    /// Restrykcyjnie: emotka tylko jako osobne słowo (nie wewnątrz wyrażeń).
    pub strict: bool,
    /// Włączone zestawy, od najwyższego priorytetu.
    pub sets: Vec<String>,
    /// Co wstawia okno wyboru emotek (etap 12d, ponad wzór).
    pub insert: EmoticonInsert,
}

/// Co wstawia do pola pisania okno wyboru emotek (etap 12d, ponad wzór – decyzja użytkownika
/// 2026-12-16: oba warianty). `Auto` – według platformy: na komputerze kod tekstowy (jak wzór),
/// na telefonie znak emoji. `Char` dotyczy tylko emotek ze znakiem – obrazkowe zawsze wstawiają kod.
/// Odczyt z pliku jest tolerancyjny: nieznana wartość to [`EmoticonInsert::Auto`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase", from = "String")]
pub enum EmoticonInsert {
    #[default]
    Auto,
    Code,
    Char,
}

impl From<String> for EmoticonInsert {
    fn from(v: String) -> Self {
        match v.as_str() {
            "code" => Self::Code,
            "char" => Self::Char,
            _ => Self::Auto,
        }
    }
}

impl Default for EmoticonSettings {
    fn default() -> Self {
        Self {
            in_chat: true,
            in_descriptions: true,
            strict: false,
            sets: vec!["standard".into()],
            insert: EmoticonInsert::Auto,
        }
    }
}

/// Dźwięki (strona „Dźwięki”).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SoundSettings {
    pub enabled: bool,
    /// Głośność 0–100.
    pub volume: u8,
    /// Zestaw dźwięków.
    pub set: String,
    /// Zdarzenia bez dźwięku.
    pub muted: Vec<String>,
    /// Dźwięki skórki (`skin.sound_set`) – grają tam, gdzie wybrany zestaw nie ma swojego dźwięku.
    pub from_skin: bool,
}

impl Default for SoundSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            volume: 70,
            set: "standard".into(),
            muted: vec!["message_out".into(), "room_out".into()],
            from_skin: true,
        }
    }
}

/// Najdłuższy identyfikator urządzenia audio/wideo (znaki).
pub const MAX_DEVICE_ID: usize = 256;

/// Urządzenia rozmów audio/wideo (strona „Kamera i mikrofon”; wzór: „Korzystaj z urządzenia” na
/// stronie „Rozmowa Audio/Video” – tam tylko kamera, tu także mikrofon i głośnik). Puste – urządzenie
/// domyślne systemu. Identyfikator zależy od obiegu mediów: na Linuksie nazwa urządzenia GStreamera,
/// gdzie indziej `deviceId` widoku (WebRTC); nieznany przy rozmowie – domyślne urządzenie.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct MediaSettings {
    pub microphone: String,
    pub speaker: String,
    pub camera: String,
}

impl MediaSettings {
    /// Identyfikator urządzenia z pliku albo okna: bez znaków sterujących, do [`MAX_DEVICE_ID`]
    /// znaków; inny – urządzenie domyślne (pusty).
    pub fn clean_id(id: &str) -> String {
        if id.chars().count() > MAX_DEVICE_ID || id.chars().any(char::is_control) {
            String::new()
        } else {
            id.trim().to_owned()
        }
    }

    fn sanitize(&mut self) {
        for f in [&mut self.microphone, &mut self.speaker, &mut self.camera] {
            *f = Self::clean_id(f);
        }
    }
}

/// Automatyczna zmiana stanu przy bezczynności (minuty; 0 – wyłączone).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AutoSettings {
    /// Po tylu minutach „Połączony”/„Wolny” przechodzi w „Oddalony”.
    pub away_minutes: u32,
    /// Po tylu minutach – w „Nieobecny”.
    pub xa_minutes: u32,
}

impl Default for AutoSettings {
    fn default() -> Self {
        Self {
            away_minutes: 5,
            xa_minutes: 15,
        }
    }
}

/// Ustawienia rozmowy.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ChatSettings {
    /// Enter wysyła (Ctrl+Enter – nowy wiersz); inaczej odwrotnie.
    pub send_on_enter: bool,
    /// Wysyłanie rozmówcy informacji, że piszemy.
    pub send_typing: bool,
    /// Pokazywanie, że rozmówca pisze.
    pub show_typing: bool,
    /// Nowa wiadomość otwiera okno rozmów na wierzchu (inaczej w tle).
    pub focus_on_message: bool,
    /// Zapisywanie rozmów w archiwum.
    pub archive: bool,
    /// Ile ostatnich wiadomości z archiwum pokazać przy otwarciu rozmowy (0 – żadnej).
    pub recent_lines: u32,
    /// Prośby o uwagę (XEP-0224) w obie strony: wyłączone – nie przyjmujemy ich i sami nie wysyłamy.
    pub allow_attention: bool,
    /// Rozszerzenia ponad wzór (domyślnie włączone – odstępstwo od wzoru, decyzja użytkownika
    /// 2026-12-16, etap 12d): znaczniki „przeczytane” (XEP-0333), poprawianie (XEP-0308),
    /// odpowiedzi z cytatem (XEP-0461), reakcje (XEP-0444), wycofywanie (XEP-0424).
    pub read_markers: bool,
    pub corrections: bool,
    pub replies: bool,
    pub reactions: bool,
    pub retraction: bool,
    /// Etap 11 (ponad wzór): nieprzeczytane pamiętane po zamknięciu programu.
    pub remember_unread: bool,
    /// Widok „Powiadomienia” (ostatnie rozmowy i zdarzenia) na pasku widoków.
    pub notifications_view: bool,
    /// Ile ostatnich rozmów pokazuje widok „Powiadomienia” ([`MIN_RECENT_CHATS`]–[`MAX_RECENT_CHATS`]).
    pub recent_chats: u32,
    /// Sortowanie trybu Kontakty centrum akcji.
    pub contact_sort: ContactSort,
    /// Widok okna głównego po uruchomieniu (opcja tylko na telefonie).
    pub start_view: StartView,
    /// Etap 12c (ponad wzór): nowy widok rozmowy – nagłówek z siecią, stanem i akcjami, dni w treści,
    /// uczestnicy pokoju według ról; wyłączony – okno jak we wzorze. Nie-logiczna wartość – włączony.
    #[serde(deserialize_with = "bool_or_true")]
    pub header: bool,
    /// Etap 12c (ponad wzór): wejścia i wyjścia uczestników jako wpisy w pokoju. Nie-logiczna – włączone.
    #[serde(deserialize_with = "bool_or_true")]
    pub room_notices: bool,
}

/// Zakres liczby ostatnich rozmów w widoku „Powiadomienia”.
pub const MIN_RECENT_CHATS: u32 = 10;
pub const MAX_RECENT_CHATS: u32 = 200;

/// Transfery plików (wzór: okno „Transfery plików” – „Zawsze usuwaj przy zamykaniu okna”).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct TransferSettings {
    /// Zamknięcie okna transferów usuwa z listy zakończone.
    pub auto_clear: bool,
    /// Obrazki z odnośników w rozmowie pokazywane od razu (pobierane z serwera nadawcy).
    pub image_previews: bool,
}

impl Default for TransferSettings {
    fn default() -> Self {
        Self {
            auto_clear: false,
            image_previews: true,
        }
    }
}

/// Najwięcej wiadomości z archiwum przy otwarciu rozmowy.
pub const MAX_RECENT_LINES: u32 = 100;

impl Default for ChatSettings {
    fn default() -> Self {
        Self {
            send_on_enter: true,
            send_typing: true,
            show_typing: true,
            focus_on_message: false,
            archive: true,
            recent_lines: 10,
            allow_attention: true,
            read_markers: true,
            corrections: true,
            replies: true,
            reactions: true,
            retraction: true,
            remember_unread: true,
            notifications_view: true,
            recent_chats: 50,
            contact_sort: ContactSort::Status,
            start_view: StartView::Auto,
            header: true,
            room_notices: true,
        }
    }
}

/// Rozmiar i położenie okna. Położenie `None` – okno ustawia system.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct WindowGeometry {
    pub width: u32,
    pub height: u32,
    pub x: Option<i32>,
    pub y: Option<i32>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            language: "pl".into(),
            skin: "standard".into(),
            appearance: AppearanceSettings::default(),
            show_offline: true,
            net_groups: false,
            show_descriptions: true,
            sort: vec![SortKey::Status, SortKey::Name],
            group_order: Vec::new(),
            collapsed_groups: Vec::new(),
            online_groups: Vec::new(),
            extra_groups: Vec::new(),
            chat: ChatSettings::default(),
            transfers: TransferSettings::default(),
            emoticons: EmoticonSettings::default(),
            sounds: SoundSettings::default(),
            media: MediaSettings::default(),
            auto: AutoSettings::default(),
            network: NetworkSettings::default(),
            statuses: StatusSettings::default(),
            notify: NotifySettings::default(),
            marks: ContactMarks::default(),
            favorite_rooms: Vec::new(),
            removed_rooms: Vec::new(),
            room_list: RoomListSettings::default(),
            hide_on_close: false,
            show_splash: false,
            main_window: WindowGeometry::default(),
            skin_options: SkinOptionValues::default(),
            touch: TouchSettings::default(),
        }
    }
}

impl Default for WindowGeometry {
    fn default() -> Self {
        Self {
            width: 310,
            height: 640,
            x: None,
            y: None,
        }
    }
}

/// Identyfikator dodatku: małe litery ASCII, cyfry, `-`, `_`; zaczyna się literą lub cyfrą
/// (ta sama reguła co w `hejka-theme` – to nazwa katalogu dodatku).
pub fn is_valid_addon_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= MAX_ADDON_ID
        && id.as_bytes()[0].is_ascii_alphanumeric()
        && id
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'_')
}

/// Lista identyfikatorów: poprawne, bez powtórzeń, najwyżej [`MAX_ADDON_LIST`].
pub fn clean_id_list(list: &mut Vec<String>, valid: impl Fn(&str) -> bool) {
    let mut out: Vec<String> = Vec::new();
    for id in list.drain(..) {
        if valid(&id) && !out.contains(&id) && out.len() < MAX_ADDON_LIST {
            out.push(id);
        }
    }
    *list = out;
}

impl Settings {
    /// Poprawia wartości wczytane z pliku. Zwraca `true`, gdy coś zmieniono.
    pub fn sanitize(&mut self) -> bool {
        let before = self.clone();
        let defaults = Settings::default();
        if self.language != "pl" {
            self.language = defaults.language;
        }
        if !is_valid_addon_id(&self.skin) {
            self.skin = defaults.skin;
        }
        clean_id_list(&mut self.emoticons.sets, is_valid_addon_id);
        if !is_valid_addon_id(&self.sounds.set) {
            self.sounds.set = defaults.sounds.set;
        }
        self.sounds.volume = self.sounds.volume.min(100);
        self.media.sanitize();
        clean_id_list(&mut self.sounds.muted, |e| {
            !e.is_empty() && e.len() <= 32 && e.bytes().all(|b| b.is_ascii_lowercase() || b == b'_')
        });
        self.auto.away_minutes = self.auto.away_minutes.min(MAX_AUTO_MINUTES);
        self.auto.xa_minutes = self.auto.xa_minutes.min(MAX_AUTO_MINUTES);
        self.chat.recent_lines = self.chat.recent_lines.min(MAX_RECENT_LINES);
        self.chat.recent_chats = self
            .chat
            .recent_chats
            .clamp(MIN_RECENT_CHATS, MAX_RECENT_CHATS);
        let p = &mut self.network.proxy;
        p.host = p.host.trim().to_lowercase();
        if p.host.len() > 255 || p.host.chars().any(|c| c.is_whitespace() || c.is_control()) {
            p.host.clear();
        }
        p.login = clean_text(&p.login, 255);
        if p.host.is_empty() || p.port == 0 {
            p.kind = ProxyKind::None;
        }
        let gw = self.network.push_gateway.trim().to_lowercase();
        self.network.push_gateway = if valid_push_gateway(&gw) {
            gw
        } else {
            String::new()
        };
        let certs = &mut self.network.trusted_certs;
        certs.iter_mut().for_each(|c| *c = c.trim().to_uppercase());
        certs.retain(|c| is_fingerprint(c));
        certs.dedup();
        certs.truncate(MAX_TRUSTED_CERTS);
        let mut recent: Vec<String> = Vec::new();
        for st in self.statuses.recent.drain(..) {
            let st = clean_status(&st);
            if !st.trim().is_empty() && !recent.contains(&st) && recent.len() < MAX_RECENT_STATUSES
            {
                recent.push(st);
            }
        }
        self.statuses.recent = recent;
        self.notify.seconds = self.notify.seconds.clamp(1, MAX_POPUP_SECONDS);
        for list in [
            &mut self.marks.vip,
            &mut self.marks.always_visible,
            &mut self.marks.notify_online,
        ] {
            clean_jid_list(list, MAX_MARKED);
        }
        let mut rooms: Vec<FavoriteRoom> = Vec::new();
        for r in self
            .favorite_rooms
            .drain(..)
            .filter_map(FavoriteRoom::clean)
        {
            if !rooms.iter().any(|x| x.room == r.room) && rooms.len() < MAX_FAVORITE_ROOMS {
                rooms.push(r);
            }
        }
        self.favorite_rooms = rooms;
        let mut removed: Vec<RemovedRoom> = Vec::new();
        for mut r in self.removed_rooms.drain(..) {
            let Ok(room) = crate::jid::normalize_bare(r.room.trim()).map(|j| j.to_lowercase())
            else {
                continue;
            };
            r.room = room;
            clean_accounts(&mut r.accounts);
            if r.room.contains('@')
                && !r.accounts.is_empty()
                && !removed.iter().any(|x| x.room == r.room)
                && !self.favorite_rooms.iter().any(|f| f.room == r.room)
                && removed.len() < MAX_FAVORITE_ROOMS
            {
                removed.push(r);
            }
        }
        self.removed_rooms = removed;
        let mut servers: Vec<ChatServer> = Vec::new();
        for c in self
            .room_list
            .servers
            .drain(..)
            .filter_map(ChatServer::clean)
        {
            if servers.len() < MAX_CHAT_SERVERS {
                servers.push(c);
            }
        }
        self.room_list.servers = servers;
        self.room_list.filter.sanitize();
        // Każdy klucz sortowania najwyżej raz.
        let mut keys = Vec::new();
        for k in self.sort.drain(..) {
            if !keys.contains(&k) {
                keys.push(k);
            }
        }
        self.sort = keys;
        for list in [
            &mut self.group_order,
            &mut self.collapsed_groups,
            &mut self.online_groups,
            &mut self.extra_groups,
        ] {
            clean_group_list(list);
        }
        self.touch.chat_font = self.touch.chat_font.clamp(CHAT_FONT_MIN, CHAT_FONT_MAX);
        let g = &mut self.main_window;
        g.width = g.width.clamp(MAIN_WIDTH.0, MAIN_WIDTH.1);
        g.height = g.height.clamp(MAIN_HEIGHT.0, MAIN_HEIGHT.1);
        // Położenie daleko poza ekranami – niech ustawi system.
        const FAR: i32 = 100_000;
        if g.x.is_some_and(|x| x.abs() > FAR) || g.y.is_some_and(|y| y.abs() > FAR) {
            g.x = None;
            g.y = None;
        }
        *self != before
    }
}

/// Lista nazw grup: oczyszczone, bez pustych i powtórzeń, najwyżej [`MAX_GROUP_LIST`].
pub fn clean_group_list(list: &mut Vec<String>) {
    let mut out: Vec<String> = Vec::new();
    for g in list.drain(..) {
        let g = clean_text(&g, MAX_NAME);
        if !g.is_empty() && !out.contains(&g) && out.len() < MAX_GROUP_LIST {
            out.push(g);
        }
    }
    *list = out;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn push_gateway_is_checked() {
        for ok in ["push.example.org", "up@push.example.org", "p-2.x_y.pl"] {
            assert!(valid_push_gateway(ok), "{ok}");
        }
        for bad in [
            "",
            "example",
            "push.example.org/zasob",
            ".x.pl",
            "x..pl",
            "a@b@c.pl",
            "Push.pl",
            "x .pl",
        ] {
            assert!(!valid_push_gateway(bad), "{bad}");
        }
        let mut s = Settings::default();
        s.network.push_gateway = "  Push.Example.ORG ".into();
        s.sanitize();
        assert_eq!(s.network.push_gateway, "push.example.org");
        s.network.push_gateway = "zła bramka".into();
        s.sanitize();
        assert_eq!(s.network.push_gateway, "");
    }

    #[test]
    fn tune_publishing_is_off_by_default() {
        assert!(!Settings::default().statuses.publish_tune);
        // Stary plik bez pola – wyłączone; włączone – zostaje.
        let old: StatusSettings = serde_json::from_str(r#"{"remember":false}"#).unwrap();
        assert!(!old.publish_tune && !old.remember);
        let on: StatusSettings = serde_json::from_str(r#"{"publish_tune":true}"#).unwrap();
        assert!(on.publish_tune);
    }

    #[test]
    fn modern_messages_default_on() {
        let c = ChatSettings::default();
        assert!(c.read_markers && c.corrections && c.replies && c.reactions && c.retraction);
        let old: Settings = serde_json::from_str(r#"{"chat":{"send_on_enter":true}}"#).unwrap();
        assert!(old.chat.read_markers && old.chat.retraction);
        let off: Settings = serde_json::from_str(r#"{"chat":{"reactions":false}}"#).unwrap();
        assert!(!off.chat.reactions && off.chat.replies);
    }

    #[test]
    fn emoticon_insert_variant() {
        assert_eq!(EmoticonSettings::default().insert, EmoticonInsert::Auto);
        let old: Settings = serde_json::from_str(r#"{"emoticons":{"strict":true}}"#).unwrap();
        assert_eq!(old.emoticons.insert, EmoticonInsert::Auto);
        for (raw, want) in [
            ("code", EmoticonInsert::Code),
            ("char", EmoticonInsert::Char),
            ("emoji", EmoticonInsert::Auto),
            ("", EmoticonInsert::Auto),
        ] {
            let s: Settings =
                serde_json::from_str(&format!(r#"{{"emoticons":{{"insert":"{raw}"}}}}"#)).unwrap();
            assert_eq!(s.emoticons.insert, want, "{raw}");
        }
        assert_eq!(
            serde_json::to_value(EmoticonInsert::Char).unwrap(),
            serde_json::json!("char")
        );
    }

    #[test]
    fn lock_screen_content_defaults_on() {
        assert!(NotifySettings::default().lock_screen_content);
        // Stary plik bez pola i wartość nie-logiczna – włączone; wyłączone – zostaje.
        let old: NotifySettings = serde_json::from_str(r#"{"popups":true}"#).unwrap();
        assert!(old.lock_screen_content);
        let bad: NotifySettings = serde_json::from_str(r#"{"lock_screen_content":"nie"}"#).unwrap();
        assert!(bad.lock_screen_content);
        let off: NotifySettings = serde_json::from_str(r#"{"lock_screen_content":false}"#).unwrap();
        assert!(!off.lock_screen_content);
    }

    #[test]
    fn network_marks_statuses_and_rooms_are_cleaned() {
        let fp = vec!["AB"; 32].join(":");
        let mut s: Settings = serde_json::from_str(&format!(
            r#"{{"network":{{"proxy":{{"kind":"socks5","host":" Proxy.Example ","port":0}},
                 "trusted_certs":["{}","zle","{fp}"]}},
                "statuses":{{"recent":["Na obiedzie","  ","Na obiedzie","x\u0007y"]}},
                "notify":{{"seconds":0}},
                "marks":{{"vip":["Ola@X.pl","ola@x.pl","zly@"]}},
                "favorite_rooms":[{{"room":"Kawa@muc.x","nick":"  ","synced":[1,1,2]}},{{"room":"bez-malpy"}},{{"room":"kawa@muc.x"}}],
                "removed_rooms":[{{"room":"Sok@muc.x","accounts":[3,3]}},{{"room":"pusty@muc.x"}},
                                 {{"room":"kawa@muc.x","accounts":[1]}},{{"room":"zly","accounts":[1]}}]}}"#,
            fp.to_lowercase()
        ))
        .unwrap();
        s.sanitize();
        assert_eq!(s.network.proxy.host, "proxy.example");
        assert_eq!(s.network.proxy.kind, ProxyKind::None, "bez portu");
        assert_eq!(s.network.trusted_certs, [fp]);
        assert_eq!(s.statuses.recent, ["Na obiedzie", "xy"]);
        assert_eq!(s.notify.seconds, 1);
        assert_eq!(s.marks.vip, ["ola@x.pl"]);
        assert_eq!(s.favorite_rooms.len(), 1);
        assert_eq!(s.favorite_rooms[0].room, "kawa@muc.x");
        assert_eq!(s.favorite_rooms[0].synced, [1, 2]);
        // Usunięte: tylko z kontami do usunięcia, nie ulubione, z poprawnym adresem.
        assert_eq!(
            s.removed_rooms,
            [RemovedRoom {
                room: "sok@muc.x".into(),
                accounts: vec![3],
            }]
        );
    }

    #[test]
    fn group_lists_and_sort_keys_are_cleaned() {
        let mut s: Settings = serde_json::from_str(
            r#"{"sort":["name","name","status"],"group_order":["A"," ","A","B\u0007"],"extra_groups":[]}"#,
        )
        .unwrap();
        assert!(s.sanitize());
        assert_eq!(s.sort, [SortKey::Name, SortKey::Status]);
        assert_eq!(s.group_order, ["A", "B"]);
        let many: Vec<String> = (0..1000).map(|i| format!("g{i}")).collect();
        s.collapsed_groups = many.clone();
        s.online_groups = many;
        s.sanitize();
        assert_eq!(s.collapsed_groups.len(), MAX_GROUP_LIST);
        assert_eq!(s.online_groups.len(), MAX_GROUP_LIST);
        s.online_groups = vec!["A".into(), "A".into(), " ".into(), "B\u{7}".into()];
        s.sanitize();
        assert_eq!(s.online_groups, ["A", "B"]);
    }

    #[test]
    fn addon_settings_are_cleaned() {
        let mut s: Settings = serde_json::from_str(
            r#"{"emoticons":{"sets":["standard","../x","standard","Duze","moje"]},
                "sounds":{"volume":250,"set":"a/b","muted":["message_in","ZLE",""]},
                "auto":{"away_minutes":5000}}"#,
        )
        .unwrap();
        assert!(s.sanitize());
        assert_eq!(s.emoticons.sets, ["standard", "moje"]);
        assert_eq!(s.sounds.volume, 100);
        assert_eq!(s.sounds.set, "standard");
        assert_eq!(s.sounds.muted, ["message_in"]);
        // Ustawienia sprzed opcji dźwięków skórki – włączona.
        assert!(s.sounds.from_skin);
        let off: Settings = serde_json::from_str(r#"{"sounds":{"from_skin":false}}"#).unwrap();
        assert!(!off.sounds.from_skin);
        assert!(serde_json::from_str::<Settings>(r#"{"sounds":{"from_skin":"tak"}}"#).is_err());
        assert_eq!(s.auto.away_minutes, MAX_AUTO_MINUTES);
        assert!(is_valid_addon_id("nocny-granat"));
        assert!(!is_valid_addon_id("Nocny granat"));
    }

    #[test]
    fn missing_and_unknown_fields() {
        let s: Settings = serde_json::from_str(r#"{"show_offline":false,"cos_nowego":1}"#).unwrap();
        assert!(!s.show_offline);
        assert_eq!(s.skin, "standard");
    }

    #[test]
    fn room_filter_and_chat_servers() {
        let mut f = RoomFilter::default();
        f.apply("persistent").unwrap();
        assert!(!f.all && f.persistent);
        f.apply("temporary").unwrap();
        assert!(f.temporary && !f.persistent);
        f.apply("temporary").unwrap();
        assert!(f.all, "bez warunku – wszystkie pokoje");
        f.apply("no_empty").unwrap();
        f.apply("normalize").unwrap();
        assert!(!f.all && f.no_empty && f.normalize);
        f.apply("all").unwrap();
        assert!(f.all && !f.no_empty && f.normalize);
        assert!(f.apply("cokolwiek").is_err());

        let mut s: Settings = serde_json::from_str(
            r#"{"room_list":{"servers":[
                {"name":"Znajomy","host":"Konf.Example.ORG"},
                {"name":"","host":"a.pl"},
                {"name":"Zły","host":"a b.pl"},
                {"name":"Konto","host":"b.pl","account":"Ja@B.pl"},
                {"name":"Złe konto","host":"b.pl","account":"@@"}],
                "filter":{"all":true,"persistent":true,"temporary":true}}}"#,
        )
        .unwrap();
        s.sanitize();
        let hosts: Vec<_> = s
            .room_list
            .servers
            .iter()
            .map(|c| c.host.as_str())
            .collect();
        assert_eq!(hosts, ["konf.example.org", "b.pl"]);
        assert_eq!(s.room_list.servers[1].account, "ja@b.pl");
        assert_eq!(s.room_list.filter, RoomFilter::default());

        // Bez zapisanej listy – serwer domyślny; zapisana pusta lista zostaje pusta.
        let s: Settings = serde_json::from_str("{}").unwrap();
        assert_eq!(s.room_list.servers, ChatServer::defaults());
        assert_eq!(s.room_list.servers[0].host, "jix.im");
        let s: Settings = serde_json::from_str(r#"{"room_list":{"servers":[]}}"#).unwrap();
        assert!(s.room_list.servers.is_empty());
    }

    #[test]
    fn media_devices_are_cleaned() {
        let mut s = Settings::default();
        s.media.microphone = "Mikrofon USB".into();
        s.media.camera = "kamera\u{0}".into();
        s.media.speaker = "x".repeat(MAX_DEVICE_ID + 1);
        assert!(s.sanitize());
        assert_eq!(s.media.microphone, "Mikrofon USB");
        assert_eq!(
            (s.media.camera.as_str(), s.media.speaker.as_str()),
            ("", "")
        );
        // Stary plik bez sekcji – urządzenia domyślne.
        let old: Settings = serde_json::from_str("{}").unwrap();
        assert_eq!(old.media, MediaSettings::default());
    }

    #[test]
    fn sanitize_fixes_out_of_range() {
        let mut s: Settings = serde_json::from_str(
            r#"{"language":"xx","skin":"../../etc","main_window":{"width":5,"height":99999,"x":999999,"y":3}}"#,
        )
        .unwrap();
        assert!(s.sanitize());
        assert_eq!(s.language, "pl");
        assert_eq!(s.skin, "standard");
        assert_eq!(s.main_window.width, MAIN_WIDTH.0);
        assert_eq!(s.main_window.height, MAIN_HEIGHT.1);
        assert_eq!((s.main_window.x, s.main_window.y), (None, None));
        assert!(!Settings::default().clone().sanitize());
    }

    #[test]
    fn chat_view_options_default_on() {
        let s: Settings = serde_json::from_str("{}").unwrap();
        assert!(s.chat.header && s.chat.room_notices);
        let s: Settings =
            serde_json::from_str(r#"{"chat":{"header":"nie","room_notices":0}}"#).unwrap();
        assert!(s.chat.header && s.chat.room_notices);
        let s: Settings =
            serde_json::from_str(r#"{"chat":{"header":false,"room_notices":false}}"#).unwrap();
        assert!(!s.chat.header && !s.chat.room_notices);
    }

    #[test]
    fn recent_chats_are_limited() {
        let mut s = Settings::default();
        assert_eq!(s.chat.recent_chats, 50);
        s.chat.recent_chats = 5;
        assert!(s.sanitize());
        assert_eq!(s.chat.recent_chats, MIN_RECENT_CHATS);
        s.chat.recent_chats = 100_000;
        s.sanitize();
        assert_eq!(s.chat.recent_chats, MAX_RECENT_CHATS);
        // Stary plik ustawień bez nowych pól – wartości domyślne.
        let old: Settings = serde_json::from_str(r#"{"chat":{"archive":false}}"#).unwrap();
        assert!(old.chat.remember_unread && old.chat.notifications_view);
        assert_eq!(old.chat.contact_sort, ContactSort::Status);
        let odd: Settings = serde_json::from_str(r#"{"chat":{"contact_sort":"x"}}"#).unwrap();
        assert_eq!(odd.chat.contact_sort, ContactSort::Status);
        let recent: Settings =
            serde_json::from_str(r#"{"chat":{"contact_sort":"recent"}}"#).unwrap();
        assert_eq!(recent.chat.contact_sort, ContactSort::Recent);
        // Widok po uruchomieniu: brak i nieznana wartość – według platformy.
        assert_eq!(old.chat.start_view, StartView::Auto);
        let odd: Settings = serde_json::from_str(r#"{"chat":{"start_view":"x"}}"#).unwrap();
        assert_eq!(odd.chat.start_view, StartView::Auto);
        let ev: Settings = serde_json::from_str(r#"{"chat":{"start_view":"events"}}"#).unwrap();
        assert_eq!(ev.chat.start_view, StartView::Events);
        assert_eq!(
            serde_json::to_value(StartView::Contacts).unwrap(),
            serde_json::json!("contacts")
        );
    }

    #[test]
    fn touch_settings_read_tolerantly() {
        // Brak pola – eksperyment wyłączony, gesty i dolny pasek włączone, czcionka 100 %.
        let old: Settings = serde_json::from_str("{}").unwrap();
        assert_eq!(old.touch, TouchSettings::default());
        assert!(!old.touch.modern && old.touch.swipes && old.touch.bottom_bar);
        // Nieznana wartość – domyślna (nowy interfejs wyłączony).
        let odd: Settings = serde_json::from_str(
            r#"{"touch":{"modern":"tak","swipes":1,"bottom_bar":null,"chat_font":"duża"}}"#,
        )
        .unwrap();
        assert_eq!(odd.touch, TouchSettings::default());
        let odd: Settings = serde_json::from_str(r#"{"touch":[true]}"#).unwrap();
        assert_eq!(odd.touch, TouchSettings::default());
        let on: Settings = serde_json::from_str(
            r#"{"touch":{"modern":true,"swipes":false,"bottom_bar":false,"chat_font":120}}"#,
        )
        .unwrap();
        assert_eq!(
            on.touch,
            TouchSettings {
                modern: true,
                swipes: false,
                bottom_bar: false,
                chat_font: 120
            }
        );
        // Czcionka: zakres 80–160 % (z pliku i z okna).
        let big: Settings = serde_json::from_str(r#"{"touch":{"chat_font":100000}}"#).unwrap();
        assert_eq!(big.touch.chat_font, CHAT_FONT_MAX);
        let small: Settings = serde_json::from_str(r#"{"touch":{"chat_font":-5}}"#).unwrap();
        assert_eq!(small.touch.chat_font, 100);
        let mut s = Settings::default();
        s.touch.chat_font = 10;
        assert!(s.sanitize());
        assert_eq!(s.touch.chat_font, CHAT_FONT_MIN);
        s.touch.chat_font = 161;
        s.sanitize();
        assert_eq!(s.touch.chat_font, CHAT_FONT_MAX);
        // Zapis i odczyt – bez zmian.
        let back: Settings = serde_json::from_str(&serde_json::to_string(&on).unwrap()).unwrap();
        assert_eq!(back.touch, on.touch);
    }

    #[test]
    fn recent_lines_are_limited() {
        let mut s = Settings::default();
        s.chat.recent_lines = 100_000;
        assert!(s.sanitize());
        assert_eq!(s.chat.recent_lines, MAX_RECENT_LINES);
    }

    #[test]
    fn addon_ids() {
        assert!(is_valid_addon_id("standard"));
        assert!(is_valid_addon_id("czarna-magia_2"));
        for bad in [
            "",
            ".",
            "..",
            ".ukryta",
            "a/b",
            "a\\b",
            "Czarna Magia 2.0",
            "-a",
            &"x".repeat(MAX_ADDON_ID + 1),
        ] {
            assert!(!is_valid_addon_id(bad), "{bad:?}");
        }
    }

    #[test]
    fn appearance_reads_tolerantly() {
        let s: Settings =
            serde_json::from_str(r#"{"appearance":{"system":true,"fluent":"mica-alt"}}"#).unwrap();
        assert!(s.appearance.system);
        assert_eq!(s.appearance.fluent, Fluent::MicaAlt);
        // Wartość spoza listy nie psuje pliku – przezroczystości nie ma.
        for bad in [r#""blur""#, r#""MICA""#, r#""""#] {
            let json = format!(r#"{{"appearance":{{"fluent":{bad}}}}}"#);
            let s: Settings = serde_json::from_str(&json).unwrap();
            assert_eq!(s.appearance.fluent, Fluent::None, "{bad}");
        }
        let s: Settings = serde_json::from_str("{}").unwrap();
        assert_eq!(s.appearance, AppearanceSettings::default());
        assert!(!s.appearance.system);
        let ap = AppearanceSettings {
            system: true,
            fluent: Fluent::Acrylic,
            main_style: MainStyle::Compact,
            colors: SkinColors::new(200, -30, 10),
            options: WindowOptions {
                jid: false,
                ..WindowOptions::default()
            },
            system_frame: true,
        };
        let back = serde_json::to_string(&ap).unwrap();
        assert!(
            back.starts_with(
                r#"{"system":true,"fluent":"acrylic","main_style":"compact","colors":{"hue":200,"saturation":-30,"brightness":10},"options":{"#
            ),
            "{back}"
        );
        assert_eq!(
            serde_json::from_str::<AppearanceSettings>(&back).unwrap(),
            ap
        );
        let again: AppearanceSettings = serde_json::from_str(&back).unwrap();
        assert_eq!(again.main_style, MainStyle::Compact);
        assert_eq!(again.colors, SkinColors::new(200, -30, 10));
        assert!(again.system_frame);
        // Ramka: brak – ramka skórki, wartość nie-logiczna – też, plik nie przepada.
        for (json, want) in [
            ("true", true),
            ("false", false),
            (r#""tak""#, false),
            ("1", false),
        ] {
            let s: Settings =
                serde_json::from_str(&format!(r#"{{"appearance":{{"system_frame":{json}}}}}"#))
                    .unwrap();
            assert_eq!(s.appearance.system_frame, want, "{json}");
        }
    }

    #[test]
    fn main_style_and_colors_read_tolerantly() {
        for (json, want) in [
            (r#""normal""#, MainStyle::Normal),
            (r#""compact""#, MainStyle::Compact),
            (r#""auto""#, MainStyle::Auto),
            (r#""hybrid""#, MainStyle::Hybrid),
            (r#""hybryda""#, MainStyle::Auto),
            (r#""Compact""#, MainStyle::Auto),
        ] {
            let s: Settings =
                serde_json::from_str(&format!(r#"{{"appearance":{{"main_style":{json}}}}}"#))
                    .unwrap();
            assert_eq!(s.appearance.main_style, want, "{json}");
        }
        // Wartości spoza zakresu – do zakresu; nie-liczby i braki – 0; plik nie przepada.
        let s: Settings = serde_json::from_str(
            r#"{"appearance":{"colors":{"hue":725,"saturation":-400,"brightness":1e30}}}"#,
        )
        .unwrap();
        assert_eq!(s.appearance.colors, SkinColors::new(5, -100, 100));
        let s: Settings = serde_json::from_str(
            r#"{"appearance":{"colors":{"hue":"czerwony","saturation":null,"x":1}}}"#,
        )
        .unwrap();
        assert!(s.appearance.colors.is_default());
        let s: Settings = serde_json::from_str(r#"{"appearance":{"colors":"x"}}"#).unwrap();
        assert!(s.appearance.colors.is_default());
        // Opcje okien: brak – domyślne (jak wzór), wartość nie-logiczna – domyślna, reszta z pliku.
        let s: Settings = serde_json::from_str(r#"{"appearance":{}}"#).unwrap();
        assert_eq!(s.appearance.options, WindowOptions::default());
        assert!(s.appearance.options.jid_selected_only && !s.appearance.options.hide_empty_avatars);
        let s: Settings = serde_json::from_str(
            r#"{"appearance":{"options":{"jid":false,"chat_statusbar":"nie","animations":0,"glow":false}}}"#,
        )
        .unwrap();
        let o = s.appearance.options;
        assert!(!o.jid && !o.glow && o.chat_statusbar && o.animations && o.account_header);
        let s: Settings = serde_json::from_str(r#"{"appearance":{"options":[1,2]}}"#).unwrap();
        assert_eq!(s.appearance.options, WindowOptions::default());
        // Opcje skórek: tylko poprawne nazwy i wartości (logiczne albo identyfikator wyboru).
        let s: Settings = serde_json::from_str(
            r#"{"skin_options":{"linie":{"tlo":"plaskie","cienie":false,"Zla":true,"x":"<b>","n":5},
                "Zla Skorka":{"a":true},"pusta":{},"nocny-granat":[1]}}"#,
        )
        .unwrap();
        let o = &s.skin_options.0;
        assert_eq!(o.len(), 1);
        assert_eq!(o["linie"].len(), 2);
        assert_eq!(o["linie"]["tlo"], "plaskie");
        let s: Settings = serde_json::from_str(r#"{"skin_options":"x"}"#).unwrap();
        assert!(s.skin_options.0.is_empty());
        let s: Settings =
            serde_json::from_str(r#"{"appearance":{"colors":{"hue":-30.4}}}"#).unwrap();
        assert_eq!(s.appearance.colors.hue, 330);
    }
}
