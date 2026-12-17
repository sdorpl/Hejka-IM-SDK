//! Rejestracja nowego konta na serwerze przed zalogowaniem (XEP-0077 §3.1; wzór: kreator kont,
//! „Chcę założyć nowe konto Jabber”), z obrazkiem do przepisania (CAPTCHA, XEP-0158). Formularz
//! i jego wysłanie idą tym samym połączeniem – obrazek jest ważny tylko w nim.

use std::time::Duration;

use futures::{SinkExt, StreamExt};
use hejka_core::account::Secret;
use hejka_core::jid;
use hejka_core::room::{Form, clean_answer};
use serde::Serialize;
use tokio_xmpp::minidom::Element;
use tokio_xmpp::minidom::rxml::xml_ncname;
use tokio_xmpp::parsers::ns;
use tokio_xmpp::parsers::stanza_error::StanzaError;
use tokio_xmpp::xmlstream::{ReadError, Timeouts};

use crate::connect::{RawStream, open_unauthenticated};
use crate::session::muc::submit_typed;
use crate::session::services::{legacy_query, query_form};
use crate::{Config, Network, Security, Server, captcha};

const NS_REGISTER: &str = "jabber:iq:register";
const NS_OOB: &str = "jabber:x:oob";
const NS_FEATURE: &str = "http://jabber.org/features/iq-register";
/// Czas na odpowiedź serwera na jedno zapytanie.
const ANSWER: Duration = Duration::from_secs(30);
/// Najwięcej elementów odczytanych w oczekiwaniu na odpowiedź (obce, nieoczekiwane).
const MAX_SKIPPED: usize = 64;

/// Formularz rejestracji z serwera.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RegistrationForm {
    pub form: Form,
    /// Starsze pola (bez `jabber:x:data`).
    pub legacy: bool,
    /// Formularz ma obrazek do przepisania.
    pub captcha: bool,
    /// Strona rejestracji (XEP-0077 §5, `jabber:x:oob`) – gdy serwer ją podaje.
    pub web: Option<String>,
    #[serde(skip)]
    form_type: Option<String>,
}

/// Nieudana rejestracja: komunikat i – po błędnie przepisanym obrazku – nowy formularz.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RegistrationFailure {
    pub reason: String,
    pub form: Option<RegistrationForm>,
}

impl From<String> for RegistrationFailure {
    fn from(reason: String) -> Self {
        Self { reason, form: None }
    }
}

/// Konto założone na serwerze.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Registered {
    /// Adres nowego konta (`nazwa@serwer`).
    pub jid: String,
    pub password: Secret,
}

/// Połączenie rejestracji – trwa od pobrania formularza do wysłania albo porzucenia.
pub struct Registration {
    stream: RawStream,
    domain: String,
    form: RegistrationForm,
    next_id: u32,
}

impl std::fmt::Debug for Registration {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Registration")
            .field("domain", &self.domain)
            .finish_non_exhaustive()
    }
}

/// Adres strony rejestracji: tylko `https://` (albo `http://`), bez znaków sterujących.
fn web_url(q: &Element) -> Option<String> {
    let url = q.get_child("x", NS_OOB)?.get_child("url", NS_OOB)?.text();
    let url = url.trim();
    (url.len() <= 512
        && (url.starts_with("https://") || url.starts_with("http://"))
        && !url.chars().any(|c| c.is_control() || c.is_whitespace()))
    .then(|| url.to_owned())
}

fn form_of(q: &Element) -> RegistrationForm {
    let (form, legacy, form_type) = query_form(q);
    RegistrationForm {
        captcha: captcha::has_captcha(&form),
        web: web_url(q),
        form,
        legacy,
        form_type,
    }
}

impl Registration {
    /// Łączy się z serwerem `domain` (bez logowania) i pobiera formularz rejestracji.
    /// `server`, `security`, `network` – jak w [`Config`] konta.
    pub async fn open(
        domain: &str,
        server: Server,
        security: Security,
        network: Network,
    ) -> Result<(Self, RegistrationForm), String> {
        let domain = jid::normalize_domain(domain.trim()).map_err(|e| e.to_string())?;
        // Walidacja jak przy koncie; nazwa i hasło są tu bez znaczenia (wybiera je formularz).
        let cfg = Config {
            jid: format!("rejestracja@{domain}"),
            password: Secret::new("-".into()).map_err(|e| e.to_string())?,
            resource: "Hejka".into(),
            priority: 0,
            server,
            security,
            network,
            roster: None,
        }
        .validate()
        .map_err(|e| e.0)?;
        let timeouts = Timeouts {
            read_timeout: ANSWER,
            response_timeout: ANSWER,
        };
        let (features, stream) = open_unauthenticated(&cfg, timeouts).await?;
        let advertised = features.others.iter().any(|f| f.is("register", NS_FEATURE));
        let mut reg = Self {
            stream,
            domain,
            form: RegistrationForm {
                form: Form::default(),
                legacy: true,
                captcha: false,
                web: None,
                form_type: None,
            },
            next_id: 0,
        };
        let form = reg.fetch().await.map_err(|e| {
            if advertised {
                e
            } else {
                "Serwer posiada wyłączony moduł rejestracji. Nowe rejestracje w tej chwili nie są możliwe."
                    .to_owned()
            }
        })?;
        Ok((reg, form))
    }

    /// Serwer, na którym powstanie konto.
    pub fn domain(&self) -> &str {
        &self.domain
    }

    /// Pobiera (nowy) formularz – także nowy obrazek do przepisania.
    pub async fn fetch(&mut self) -> Result<RegistrationForm, String> {
        let q = Element::builder("query", NS_REGISTER).build();
        let q = match self.iq(false, q).await? {
            Ok(q) => q.unwrap_or_else(|| Element::builder("query", NS_REGISTER).build()),
            Err(e) => return Err(captcha::register_error(&e, false)),
        };
        let form = form_of(&q);
        if form.form.fields.is_empty() && form.web.is_none() {
            return Err(
                "Serwer posiada wyłączony moduł rejestracji. Nowe rejestracje w tej chwili nie są możliwe."
                    .into(),
            );
        }
        self.form = form.clone();
        Ok(form)
    }

    /// Wysyła wypełniony formularz. Odpowiedź – tylko pola z formularza serwera; nazwa
    /// użytkownika i hasło są potrzebne (adres i hasło nowego konta).
    pub async fn submit(
        &mut self,
        answer: Vec<(String, Vec<String>)>,
    ) -> Result<Registered, RegistrationFailure> {
        let answer = clean_answer(&self.form.form, answer);
        let first = |var: &str| {
            answer
                .iter()
                .find(|(v, _)| v == var)
                .and_then(|(_, vals)| vals.first())
                .cloned()
                .unwrap_or_default()
        };
        let user = first("username");
        let jid = jid::normalize_bare(&format!("{}@{}", user.trim(), self.domain))
            .map_err(|e| e.to_string())?;
        let password = first("password");
        if password.is_empty() {
            return Err("Wprowadź hasło.".to_owned().into());
        }
        let password = Secret::new(password).map_err(|e| e.to_string())?;
        let payload = if self.form.legacy {
            legacy_query(NS_REGISTER, &answer)
        } else {
            let form_type = self.form.form_type.as_deref().unwrap_or(NS_REGISTER);
            let mut q = Element::builder("query", NS_REGISTER).build();
            q.append_child(submit_typed(form_type, Some(&self.form.form), &answer).into());
            q
        };
        match self.iq(true, payload).await? {
            Ok(_) => Ok(Registered { jid, password }),
            Err(e) => {
                let captcha = self.form.captcha;
                let reason = captcha::register_error(&e, captcha);
                // Obrazek jest jednorazowy – po błędzie nowy formularz z nowym obrazkiem.
                let form = if captcha {
                    self.fetch().await.ok()
                } else {
                    None
                };
                Err(RegistrationFailure { reason, form })
            }
        }
    }

    /// Zapytanie IQ do serwera; wynik – treść odpowiedzi albo błąd serwera. `Err` – połączenie.
    async fn iq(
        &mut self,
        set: bool,
        payload: Element,
    ) -> Result<Result<Option<Element>, StanzaError>, String> {
        self.next_id += 1;
        let id = format!("reg{}", self.next_id);
        let iq = Element::builder("iq", ns::JABBER_CLIENT)
            .attr(xml_ncname!("type").into(), if set { "set" } else { "get" })
            .attr(xml_ncname!("id").into(), id.clone())
            .attr(xml_ncname!("to").into(), self.domain.clone())
            .append(payload)
            .build();
        let lost = |_| "Połączenie z serwerem zostało przerwane.".to_owned();
        tokio::time::timeout(ANSWER, self.stream.send(&iq))
            .await
            .map_err(|_| "Serwer nie odpowiada.".to_owned())?
            .map_err(lost)?;
        let wait = async {
            for _ in 0..MAX_SKIPPED {
                let el = match self.stream.next().await {
                    Some(Ok(el)) => el,
                    Some(Err(ReadError::SoftTimeout)) => continue,
                    _ => return Err("Serwer zakończył połączenie.".to_owned()),
                };
                if !el.is("iq", ns::JABBER_CLIENT) || el.attr("id") != Some(id.as_str()) {
                    continue;
                }
                return Ok(match el.attr("type") {
                    Some("result") => Ok(el.children().next().cloned()),
                    _ => Err(el
                        .get_child("error", ns::JABBER_CLIENT)
                        .and_then(|e| StanzaError::try_from(e.clone()).ok())
                        .unwrap_or_else(|| {
                            StanzaError::new(
                                tokio_xmpp::parsers::stanza_error::ErrorType::Cancel,
                                tokio_xmpp::parsers::stanza_error::DefinedCondition::UndefinedCondition,
                                "en",
                                "",
                            )
                        })),
                });
            }
            Err("Serwer przysłał nieoczekiwane dane.".to_owned())
        };
        tokio::time::timeout(ANSWER, wait)
            .await
            .map_err(|_| "Serwer nie odpowiada.".to_owned())?
    }
}
