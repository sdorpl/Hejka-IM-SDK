//! Publiczne serwery Jabber (XMPP) do wyboru przy zakładaniu konta. Lista sprawdzona 2026-12-13:
//! każdy serwer ogłasza rejestrację w programie (XEP-0077, `iq-register` po STARTTLS) albo podaje
//! stronę rejestracji. Serwery z listy to tylko podpowiedź – użytkownik może wpisać dowolny.

use serde::Serialize;

/// Jak założyć konto na serwerze.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Signup {
    /// W programie, formularzem serwera.
    InApp,
    /// W programie, z obrazkiem do przepisania (CAPTCHA).
    InAppCaptcha,
    /// Tylko na stronie WWW serwera (adres w `web`).
    Web,
}

/// Serwer z listy.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct PublicServer {
    pub domain: &'static str,
    /// Kraj serwera (kod ISO 3166-1, małe litery).
    pub country: &'static str,
    /// Serwer polski albo z polską domeną – na górze listy.
    pub polish: bool,
    pub signup: Signup,
    /// Strona rejestracji (zawsze przy `Web`, czasem jako druga droga).
    pub web: Option<&'static str>,
    pub about: &'static str,
}

const fn s(
    domain: &'static str,
    country: &'static str,
    polish: bool,
    signup: Signup,
    web: Option<&'static str>,
    about: &'static str,
) -> PublicServer {
    PublicServer {
        domain,
        country,
        polish,
        signup,
        web,
        about,
    }
}

use Signup::{InApp, InAppCaptcha, Web};

/// Lista w kolejności wyświetlania: najpierw polskie, potem popularne.
pub const PUBLIC_SERVERS: &[PublicServer] = &[
    s(
        "jabbim.pl",
        "cz",
        true,
        InAppCaptcha,
        None,
        "Polska domena sieci Jabbim – jeden z najstarszych serwerów w Europie",
    ),
    s(
        "jabster.pl",
        "cz",
        true,
        InAppCaptcha,
        None,
        "Polska domena sieci Jabbim",
    ),
    s(
        "jabber.de",
        "de",
        false,
        InApp,
        None,
        "Duży niemiecki serwer ogólnodostępny",
    ),
    s(
        "yax.im",
        "de",
        false,
        InApp,
        None,
        "Serwer twórców klienta yaxim, nastawiony na telefony",
    ),
    s(
        "xmpp.jp",
        "jp",
        false,
        InAppCaptcha,
        None,
        "Popularny serwer japoński",
    ),
    s(
        "jabber.ccc.de",
        "de",
        false,
        InAppCaptcha,
        None,
        "Serwer Chaos Computer Club",
    ),
    s(
        "jabber.fr",
        "fr",
        false,
        InApp,
        None,
        "Serwer francuskiej społeczności Jabber",
    ),
    s(
        "magicbroccoli.de",
        "de",
        false,
        InAppCaptcha,
        None,
        "Niewielki serwer z nowymi rozszerzeniami",
    ),
    s(
        "trashserver.net",
        "de",
        false,
        InApp,
        None,
        "Serwer prywatnościowy",
    ),
    s(
        "404.city",
        "ru",
        false,
        InApp,
        None,
        "Serwer ogólnodostępny",
    ),
    s(
        "jabber.cz",
        "cz",
        false,
        InAppCaptcha,
        None,
        "Czeski serwer sieci Jabbim",
    ),
    s(
        "jabb.im",
        "cz",
        false,
        InAppCaptcha,
        None,
        "Główna domena sieci Jabbim",
    ),
    s(
        "jabberes.org",
        "es",
        false,
        InAppCaptcha,
        None,
        "Hiszpański serwer społeczności",
    ),
    s(
        "hookipa.net",
        "de",
        false,
        InAppCaptcha,
        None,
        "Niewielki serwer ogólnodostępny",
    ),
    s(
        "xmpp.earth",
        "de",
        false,
        InApp,
        None,
        "Serwer ogólnodostępny",
    ),
    s(
        "jabber.hot-chilli.net",
        "de",
        false,
        Web,
        Some("https://jabber.hot-chilli.net/forms/create/"),
        "Duży serwer niemiecki – konto przez stronę WWW",
    ),
    s(
        "xmpp.is",
        "us",
        false,
        Web,
        Some("https://xmpp.is/account/register/"),
        "Serwer prywatnościowy – konto przez stronę WWW",
    ),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn list_is_valid() {
        let mut seen = std::collections::BTreeSet::new();
        assert!(PUBLIC_SERVERS.iter().any(|s| s.polish));
        // Polskie na górze.
        let first_other = PUBLIC_SERVERS.iter().position(|s| !s.polish).unwrap();
        assert!(PUBLIC_SERVERS[first_other..].iter().all(|s| !s.polish));
        for s in PUBLIC_SERVERS {
            assert_eq!(crate::jid::normalize_domain(s.domain).unwrap(), s.domain);
            assert!(seen.insert(s.domain), "dwa razy {}", s.domain);
            assert_eq!(s.country.len(), 2);
            assert!(!s.about.is_empty() && s.about.len() < 200);
            if s.signup == Signup::Web {
                assert!(s.web.is_some());
            }
            if let Some(w) = s.web {
                assert!(w.starts_with("https://"), "{w}");
            }
        }
    }
}
