//! Powiadomienia push (XEP-0357): serwer konta, gdy nie ma połączenia z programem (telefon
//! uśpiony), publikuje powiadomienie do usługi push („app server” – bramki), a ta budzi program
//! przez UnifiedPush. Program włącza je po każdym połączeniu (`enable` z węzłem bramki i adresem
//! UnifiedPush w opcjach publikacji) i wyłącza (`disable`), gdy push przestaje być potrzebny.
//!
//! Bramka dostaje adres UnifiedPush w polu `endpoint` formularza
//! `http://jabber.org/protocol/pubsub#publish-options` – to umowa Hejki z bramką (XEP-0357 zostawia
//! treść opcji bramce). Serwer bez XEP-0357 odpowiada błędem – stan [`PushState::Unsupported`]
//! i program zostaje przy stałym połączeniu.

use tokio_xmpp::jid::BareJid;
use tokio_xmpp::parsers::data_forms::{DataForm, DataFormType, Field};
use tokio_xmpp::parsers::iq::Iq;
use tokio_xmpp::parsers::push::{Disable, Enable};
use tokio_xmpp::parsers::stanza_error::{DefinedCondition, StanzaError};

use super::{Pending, Session};
use crate::Event;

/// Przestrzeń nazw XEP-0357.
#[cfg(any(test, feature = "testserver"))]
pub(crate) const NS_PUSH: &str = "urn:xmpp:push:0";
/// Typ formularza opcji publikacji przekazywanych bramce.
const FORM_TYPE: &str = "http://jabber.org/protocol/pubsub#publish-options";
/// Najdłuższy węzeł bramki.
const MAX_NODE: usize = 256;

/// Bramka push i adres, pod który ma budzić program.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PushTarget {
    /// Adres bramki (XEP-0357 „XMPP Push Service”), bez zasobu.
    pub service: String,
    /// Węzeł bramki dla tego urządzenia i konta.
    pub node: String,
    /// Adres UnifiedPush (`https://…`), który bramka wywołuje przy powiadomieniu.
    pub endpoint: String,
}

impl PushTarget {
    /// Sprawdza dane z zewnątrz (ustawienia, dystrybutor UnifiedPush): adres bramki bez zasobu,
    /// węzeł – 1–256 drukowalnych znaków ASCII, adres UnifiedPush – `https` (albo `http` tylko
    /// z `allow_http`, serwer testowy).
    pub fn validate(&self, allow_http: bool) -> Result<(), String> {
        let service = self
            .service
            .parse::<BareJid>()
            .map_err(|_| "Nieprawidłowy adres bramki powiadomień".to_owned())?;
        if service.as_str() != self.service {
            return Err("Nieprawidłowy adres bramki powiadomień".into());
        }
        if self.node.is_empty()
            || self.node.len() > MAX_NODE
            || !self.node.bytes().all(|b| b.is_ascii_graphic())
        {
            return Err("Nieprawidłowy węzeł bramki powiadomień".into());
        }
        let url = crate::http::Url::parse(&self.endpoint)?;
        if !url.https && !allow_http {
            return Err("Adres powiadomień musi zaczynać się od https://".into());
        }
        Ok(())
    }
}

/// Węzeł bramki dla konta `account` i adresu UnifiedPush `endpoint`: 32 znaki szesnastkowe
/// skrótu SHA-256 – stały dla pary (ponowne włączenie zastępuje poprzednie) i bez danych konta.
pub fn push_node(endpoint: &str, account: &str) -> String {
    let mut ctx = ring::digest::Context::new(&ring::digest::SHA256);
    ctx.update(endpoint.as_bytes());
    ctx.update(b"\n");
    ctx.update(account.to_lowercase().as_bytes());
    ctx.finish().as_ref()[..16]
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// Stan powiadomień push konta.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(tag = "state", content = "reason", rename_all = "snake_case")]
pub enum PushState {
    /// Serwer przyjął włączenie – budzi program, gdy ten nie jest połączony.
    Enabled,
    /// Wyłączone (na prośbę programu).
    Disabled,
    /// Serwer albo bramka nie obsługuje powiadomień push (powód dla użytkownika).
    Unsupported(String),
}

/// Stan push jednej sesji.
#[derive(Default)]
pub(super) struct Push {
    /// Żądana bramka (przetrwa ponowne połączenie).
    want: Option<PushTarget>,
    /// Bramka włączona na serwerze w tym połączeniu.
    on: Option<PushTarget>,
}

fn enable_iq(id: String, t: &PushTarget) -> Option<Iq> {
    let jid = t.service.parse::<BareJid>().ok()?;
    let form = DataForm::new(
        DataFormType::Submit,
        FORM_TYPE,
        vec![Field::text_single("endpoint", &t.endpoint)],
    );
    Some(Iq::from_set(
        id,
        Enable {
            jid,
            node: Some(t.node.clone()),
            form: Some(form),
        },
    ))
}

fn disable_iq(id: String, t: &PushTarget) -> Option<Iq> {
    let jid = t.service.parse::<BareJid>().ok()?;
    Some(Iq::from_set(
        id,
        Disable {
            jid,
            node: Some(t.node.clone()),
        },
    ))
}

impl Session {
    /// Nowa bramka (albo jej brak) z programu: wyłączenie poprzedniej i włączenie nowej.
    pub(super) async fn set_push(&mut self, target: Option<PushTarget>) {
        if let Some(t) = &target
            && let Err(e) = t.validate(self.allow_local_http)
        {
            self.emit(Event::Push(PushState::Unsupported(e)));
            return;
        }
        if self.push.want == target && (target.is_none() || self.push.on == target) {
            return;
        }
        self.push.want = target;
        if !self.online {
            return;
        }
        if let Some(old) = self.push.on.take()
            && self.push.want.as_ref() != Some(&old)
        {
            let id = self.track(Pending::Push(false), None);
            if let Some(iq) = disable_iq(id, &old) {
                self.send(iq).await;
            }
        }
        self.push_online().await;
    }

    /// Po połączeniu (i po zmianie): włączenie żądanej bramki. Wznowiona sesja (XEP-0198) –
    /// włączenie trwa, nic do wysłania.
    pub(super) async fn push_online(&mut self) {
        self.push.on = None;
        let Some(t) = self.push.want.clone() else {
            return;
        };
        let id = self.track(Pending::Push(true), None);
        if let Some(iq) = enable_iq(id, &t) {
            self.send(iq).await;
        }
    }

    /// Ping serwera konta (odpowiedź bez znaczenia – liczy się, czy łącze przyjmie zapis).
    pub(super) async fn ping_server(&mut self) {
        if !self.online && !self.suspended {
            return;
        }
        let id = self.new_id();
        self.send(Iq::from_get(id, tokio_xmpp::parsers::ping::Ping))
            .await;
    }

    /// Odpowiedź serwera na `enable`/`disable`; `error` – odmowa.
    pub(super) fn push_result(&mut self, enable: bool, error: Option<&StanzaError>) {
        match (enable, error) {
            (true, None) => {
                self.push.on = self.push.want.clone();
                if self.push.on.is_some() {
                    self.emit(Event::Push(PushState::Enabled));
                }
            }
            (true, Some(e)) => {
                self.push.on = None;
                let reason = match e.defined_condition {
                    DefinedCondition::FeatureNotImplemented
                    | DefinedCondition::ServiceUnavailable => {
                        "Serwer konta nie obsługuje powiadomień push (XEP-0357)".to_owned()
                    }
                    _ => format!(
                        "Serwer odrzucił powiadomienia push: {}",
                        super::services::error_text(e)
                    ),
                };
                self.emit(Event::Push(PushState::Unsupported(reason)));
            }
            (false, _) => {
                if self.push.want.is_none() {
                    self.emit(Event::Push(PushState::Disabled));
                }
            }
        }
    }
}

/// Adres bramki z opcji publikacji (serwer testowy): pole `endpoint` formularza `enable`.
#[cfg(any(test, feature = "testserver"))]
pub(crate) fn endpoint_of(enable: &Enable) -> Option<String> {
    let form = enable.form.as_ref()?;
    if form.form_type() != Some(FORM_TYPE) {
        return None;
    }
    form.fields
        .iter()
        .find(|f| f.var.as_deref() == Some("endpoint"))
        .and_then(|f| f.values.first().cloned())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn target() -> PushTarget {
        PushTarget {
            service: "push.example.org".into(),
            node: "abc123".into(),
            endpoint: "https://ntfy.example.org/upXYZ?up=1".into(),
        }
    }

    #[test]
    fn node_is_stable_per_account_and_endpoint() {
        let a = push_node("https://up.example/x", "Jan@Example.org");
        assert_eq!(a.len(), 32);
        assert_eq!(a, push_node("https://up.example/x", "jan@example.org"));
        assert_ne!(a, push_node("https://up.example/y", "jan@example.org"));
        assert_ne!(a, push_node("https://up.example/x", "ola@example.org"));
        assert!(!a.contains("jan"));
    }

    #[test]
    fn target_validation() {
        assert!(target().validate(false).is_ok());
        let mut t = target();
        t.service = "push.example.org/zasob".into();
        assert!(t.validate(false).is_err());
        let mut t = target();
        t.node = "z odstępem".into();
        assert!(t.validate(false).is_err());
        let mut t = target();
        t.node = String::new();
        assert!(t.validate(false).is_err());
        let mut t = target();
        t.endpoint = "http://127.0.0.1:8080/up".into();
        assert!(t.validate(false).is_err());
        assert!(t.validate(true).is_ok());
        let mut t = target();
        t.endpoint = "javascript:alert(1)".into();
        assert!(t.validate(true).is_err());
    }

    #[test]
    fn enable_carries_endpoint_in_publish_options() {
        let iq = enable_iq("p1".into(), &target()).unwrap();
        let el = tokio_xmpp::minidom::Element::from(iq);
        let enable = Enable::try_from(el.get_child("enable", NS_PUSH).unwrap().clone()).unwrap();
        assert_eq!(enable.node.as_deref(), Some("abc123"));
        assert_eq!(
            endpoint_of(&enable).as_deref(),
            Some("https://ntfy.example.org/upXYZ?up=1")
        );
        assert_eq!(enable.jid.as_str(), "push.example.org");
    }
}
