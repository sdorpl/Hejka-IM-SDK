//! Adresy `xmpp:` (RFC 5122) z akcjami XEP-0147: `?message`, `?join`, `?roster`, `?subscribe`,
//! `?vcard`. Adres przychodzi z zewnątrz (odnośnik w rozmowie, wiersz poleceń, system) – limity
//! długości, kodowanie `%XX` tylko jako poprawny UTF-8, adres JID sprawdzany jak każdy inny.

use crate::contact::{MAX_MESSAGE, MAX_NAME, clean_message, clean_text};
use crate::jid::{check_resource, normalize_bare};

/// Najdłuższy przyjmowany adres `xmpp:` (znaki).
pub const MAX_URI: usize = 8192;

/// Co adres każe zrobić.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Action {
    /// Rozmowa (bez akcji, `?message` – z treścią do wpisania).
    Message { body: Option<String> },
    /// Wejście do pokoju rozmów.
    Join { password: Option<String> },
    /// Dodanie do listy kontaktów (z nazwą i grupą).
    Roster {
        name: Option<String>,
        group: Option<String>,
    },
    /// Prośba o autoryzację.
    Subscribe,
    /// Wizytówka.
    Vcard,
}

/// Rozebrany adres: JID (bez zasobu – `jid`, zasób osobno) i akcja.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct XmppUri {
    pub jid: String,
    pub resource: Option<String>,
    pub action: Action,
}

/// Błąd adresu – tekst do pokazania użytkownikowi.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UriError(pub &'static str);

impl std::fmt::Display for UriError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.0)
    }
}

impl std::error::Error for UriError {}

/// Odkodowanie `%XX`; wynik musi być poprawnym UTF-8 bez znaków sterujących (poza nowym wierszem
/// w treści, gdy `newlines`).
fn decode(s: &str, newlines: bool) -> Result<String, UriError> {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'%' => {
                let hex = s
                    .get(i + 1..i + 3)
                    .and_then(|h| u8::from_str_radix(h, 16).ok())
                    .ok_or(UriError("Błędne kodowanie %XX w adresie"))?;
                out.push(hex);
                i += 3;
            }
            c => {
                out.push(c);
                i += 1;
            }
        }
    }
    let text = String::from_utf8(out).map_err(|_| UriError("Adres nie jest poprawnym UTF-8"))?;
    if text
        .chars()
        .any(|c| c.is_control() && !(newlines && (c == '\n' || c == '\r' || c == '\t')))
    {
        return Err(UriError("Adres zawiera znaki sterujące"));
    }
    Ok(text)
}

/// Rozbiera adres `xmpp:`; nieznana akcja – zwykła rozmowa (jak każe XEP-0147).
pub fn parse(uri: &str) -> Result<XmppUri, UriError> {
    let uri = uri.trim();
    if uri.chars().count() > MAX_URI {
        return Err(UriError("Adres xmpp: jest za długi"));
    }
    let rest = uri
        .get(..5)
        .filter(|p| p.eq_ignore_ascii_case("xmpp:"))
        .map(|_| &uri[5..])
        .ok_or(UriError("To nie jest adres xmpp:"))?;
    // „xmpp://konto@serwer/…” – część „authority” (konto, którym otworzyć) pomijamy.
    let rest = match rest.strip_prefix("//") {
        Some(r) => r.split_once('/').map(|(_, p)| p).unwrap_or(""),
        None => rest,
    };
    let rest = rest.split('#').next().unwrap_or_default();
    let (path, query) = rest.split_once('?').unwrap_or((rest, ""));
    let path = decode(path, false)?;
    let (bare, resource) = match path.split_once('/') {
        Some((b, r)) => (b, Some(r)),
        None => (path.as_str(), None),
    };
    // Część lokalna JID nie rozróżnia wielkości liter (jak na listach kontaktów).
    let jid = normalize_bare(bare)
        .map_err(|e| UriError(e.0))?
        .to_lowercase();
    if let Some(r) = resource {
        check_resource(r).map_err(|e| UriError(e.0))?;
    }
    let mut parts = query.split(';');
    let kind = parts.next().unwrap_or_default().to_ascii_lowercase();
    let mut params: Vec<(String, String)> = Vec::new();
    for p in parts.filter(|p| !p.is_empty()).take(16) {
        let (k, v) = p.split_once('=').unwrap_or((p, ""));
        params.push((decode(k, false)?.to_ascii_lowercase(), decode(v, true)?));
    }
    let param = |name: &str| {
        params
            .iter()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v.clone())
            .filter(|v| !v.trim().is_empty())
    };
    let short = |name: &str| param(name).map(|v| clean_text(&v, MAX_NAME));
    let action = match kind.as_str() {
        "join" => Action::Join {
            password: short("password"),
        },
        "roster" => Action::Roster {
            name: short("name"),
            group: short("group"),
        },
        "subscribe" => Action::Subscribe,
        "vcard" => Action::Vcard,
        _ => Action::Message {
            body: match param("body") {
                Some(b) => {
                    let (body, truncated) = clean_message(&b);
                    if truncated || body.len() > MAX_MESSAGE {
                        return Err(UriError("Treść wiadomości w adresie jest za długa"));
                    }
                    Some(body)
                }
                None => None,
            },
        },
    };
    Ok(XmppUri {
        jid,
        resource: resource.map(str::to_owned),
        action,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn msg(body: Option<&str>) -> Action {
        Action::Message {
            body: body.map(str::to_owned),
        }
    }

    #[test]
    fn plain_and_actions() {
        let u = parse("xmpp:Ola@Hejka.test").unwrap();
        assert_eq!(u.jid, "ola@hejka.test");
        assert_eq!(u.action, msg(None));
        let u = parse("XMPP:ola@hejka.test/Telefon?message;body=Cze%C5%9B%C4%87%20Ola!").unwrap();
        assert_eq!(u.resource.as_deref(), Some("Telefon"));
        assert_eq!(u.action, msg(Some("Cześć Ola!")));
        assert_eq!(
            parse("xmpp:pokoj@muc.hejka.test?join;password=tajne")
                .unwrap()
                .action,
            Action::Join {
                password: Some("tajne".into())
            }
        );
        assert_eq!(
            parse("xmpp:ola@hejka.test?roster;name=Ola%20K;group=Znajomi")
                .unwrap()
                .action,
            Action::Roster {
                name: Some("Ola K".into()),
                group: Some("Znajomi".into())
            }
        );
        assert_eq!(
            parse("xmpp:ola@hejka.test?subscribe").unwrap().action,
            Action::Subscribe
        );
        assert_eq!(
            parse("xmpp:ola@hejka.test?vcard").unwrap().action,
            Action::Vcard
        );
        // Nieznana akcja i część „authority” – zwykła rozmowa z adresatem.
        assert_eq!(
            parse("xmpp:ola@hejka.test?nieznane").unwrap().action,
            msg(None)
        );
        assert_eq!(
            parse("xmpp://jan@hejka.test/ola@hejka.test").unwrap().jid,
            "ola@hejka.test"
        );
    }

    #[test]
    fn foreign_input_is_rejected() {
        for bad in [
            "http://ola@hejka.test",
            "xmpp:",
            "xmpp:ola@",
            "xmpp:ola%40hejka.test%ZZ",
            "xmpp:ola@hejka.test?message;body=%FF",
            "xmpp:ola@hejka.test?message;body=a%07b",
            "xmpp:ola%0A@hejka.test",
        ] {
            assert!(parse(bad).is_err(), "{bad}");
        }
        assert!(
            parse(&format!(
                "xmpp:ola@hejka.test?message;body={}",
                "a".repeat(MAX_URI)
            ))
            .is_err()
        );
        // Nowy wiersz w treści – dozwolony.
        assert_eq!(
            parse("xmpp:ola@hejka.test?message;body=a%0Ab")
                .unwrap()
                .action,
            msg(Some("a\nb"))
        );
    }
}
