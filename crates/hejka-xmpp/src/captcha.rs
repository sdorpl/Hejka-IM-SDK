//! Formularze rejestracji z obrazkiem do przepisania (CAPTCHA, XEP-0158): obrazek pola
//! (XEP-0221) z danymi dołączonymi do odpowiedzi (Bits of Binary, XEP-0231), typ formularza
//! do odesłania i komunikaty błędów rejestracji (wzór: AQQ 3.0, `Const.lng`).

use base64::Engine;
use hejka_core::contact::clean_text;
use hejka_core::room::{FieldMedia, Form, MAX_MEDIA_BYTES};
use tokio_xmpp::minidom::Element;
use tokio_xmpp::parsers::stanza_error::{DefinedCondition, StanzaError};

pub(crate) const NS_DATA: &str = "jabber:x:data";
const NS_MEDIA: &str = "urn:xmpp:media-element";
const NS_BOB: &str = "urn:xmpp:bob";
/// Typ formularza CAPTCHA (XEP-0158 §3).
#[cfg(test)]
const NS_CAPTCHA: &str = "urn:xmpp:captcha";

/// Typ formularza (`FORM_TYPE`) – odsyłany bez zmian; pusty – brak.
pub(crate) fn form_type(x: &Element) -> Option<String> {
    let field = x
        .children()
        .find(|f| f.is("field", NS_DATA) && f.attr("var") == Some("FORM_TYPE"))?;
    let v = clean_text(&field.get_child("value", NS_DATA)?.text(), 256);
    (!v.is_empty()).then_some(v)
}

/// Dane BoB o identyfikatorze `cid` spośród `holders` (zapytanie i jego rodzic).
fn bob_data(holders: &[&Element], cid: &str) -> Option<FieldMedia> {
    let data = holders
        .iter()
        .flat_map(|h| h.children())
        .find(|d| d.is("data", NS_BOB) && d.attr("cid") == Some(cid))?;
    let mime = data.attr("type").unwrap_or_default().to_ascii_lowercase();
    let raw: String = data
        .text()
        .chars()
        .filter(|c| !c.is_ascii_whitespace())
        .collect();
    if raw.len() > MAX_MEDIA_BYTES.div_ceil(3) * 4 {
        return None;
    }
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(raw.as_bytes())
        .ok()?;
    if bytes.is_empty() || bytes.len() > MAX_MEDIA_BYTES {
        return None;
    }
    let media = FieldMedia {
        mime,
        data: base64::engine::general_purpose::STANDARD.encode(bytes),
    };
    media.is_valid().then_some(media)
}

/// Dokłada obrazki pól formularza `x` z danych BoB w `holders`. Tylko odnośniki `cid:` –
/// adresów WWW program nie pobiera (obcy serwer poznałby adres użytkownika).
pub(crate) fn attach_media(x: &Element, holders: &[&Element], form: &mut Form) {
    for field in x.children().filter(|f| f.is("field", NS_DATA)) {
        let Some(var) = field.attr("var") else {
            continue;
        };
        let Some(media) = field.get_child("media", NS_MEDIA) else {
            continue;
        };
        let found = media
            .children()
            .filter(|u| u.is("uri", NS_MEDIA))
            .filter_map(|u| u.text().trim().strip_prefix("cid:").map(str::to_owned))
            .find_map(|cid| bob_data(holders, &cid));
        if let Some(target) = form.fields.iter_mut().find(|f| f.var == var) {
            target.media = found;
        }
    }
}

/// Formularz z obrazkiem do przepisania.
pub(crate) fn has_captcha(form: &Form) -> bool {
    form.fields.iter().any(|f| f.media.is_some())
}

/// Komunikat błędu rejestracji (wzór: teksty AQQ 3.0); `captcha` – formularz miał CAPTCHA.
pub(crate) fn register_error(e: &StanzaError, captcha: bool) -> String {
    let server = e
        .texts
        .values()
        .next()
        .map(|t| clean_text(t, 300))
        .unwrap_or_default();
    let lower = server.to_lowercase();
    let base = match e.defined_condition {
        DefinedCondition::Conflict => "Wybierz inny login. Wybrany przez Ciebie jest już zajęty.",
        DefinedCondition::NotAcceptable
            if lower.contains("password") || lower.contains("hasł") || lower.contains("weak") =>
        {
            "Wprowadzone hasło jest zbyt słabe."
        }
        DefinedCondition::NotAllowed | DefinedCondition::BadRequest if captcha => {
            "Podana CAPTCHA została przepisana z błędem. Spróbuj ponownie."
        }
        DefinedCondition::NotAcceptable | DefinedCondition::BadRequest => {
            "Serwer odrzucił login bądź hasło jako niepoprawne."
        }
        DefinedCondition::ResourceConstraint | DefinedCondition::PolicyViolation => {
            "Zakładasz na tym serwerze zbyt wiele kont zbyt szybko. Spróbuj później."
        }
        DefinedCondition::NotAllowed
        | DefinedCondition::Forbidden
        | DefinedCondition::ServiceUnavailable
        | DefinedCondition::FeatureNotImplemented => {
            "Serwer posiada wyłączony moduł rejestracji. Nowe rejestracje w tej chwili nie są możliwe."
        }
        _ => "Podczas rejestracji wynikł błąd.",
    };
    if server.is_empty() {
        base.to_owned()
    } else {
        format!("{base} ({server})")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hejka_core::room::{FieldKind, FormField};
    use tokio_xmpp::parsers::stanza_error::ErrorType;

    const PNG: &str = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==";

    fn query(data: &str) -> Element {
        format!(
            "<query xmlns='jabber:iq:register'>\
             <x xmlns='jabber:x:data' type='form'>\
             <field var='FORM_TYPE' type='hidden'><value>urn:xmpp:captcha</value></field>\
             <field var='ocr' label='Przepisz'><media xmlns='urn:xmpp:media-element'>\
             <uri type='image/png'>http://zly.example/x.png</uri>\
             <uri type='image/png'>cid:sha1+abc@bob.xmpp.org</uri></media></field></x>\
             {data}</query>"
        )
        .parse()
        .unwrap()
    }

    fn form() -> Form {
        Form {
            fields: vec![FormField {
                var: "ocr".into(),
                label: "Przepisz".into(),
                kind: FieldKind::TextSingle,
                desc: String::new(),
                required: false,
                values: Vec::new(),
                options: Vec::new(),
                media: None,
            }],
            ..Form::default()
        }
    }

    fn media_of(q: &Element) -> Option<FieldMedia> {
        let x = q.get_child("x", NS_DATA).unwrap();
        let mut f = form();
        attach_media(x, &[q], &mut f);
        f.fields[0].media.clone()
    }

    #[test]
    fn captcha_image_from_bob_data() {
        let q = query(&format!(
            "<data xmlns='urn:xmpp:bob' cid='sha1+abc@bob.xmpp.org' type='image/png'>\n{PNG}\n</data>"
        ));
        assert_eq!(
            form_type(q.get_child("x", NS_DATA).unwrap()).as_deref(),
            Some(NS_CAPTCHA)
        );
        let m = media_of(&q).unwrap();
        assert_eq!((m.mime.as_str(), m.data.as_str()), ("image/png", PNG));
    }

    #[test]
    fn bad_bob_data_is_dropped() {
        // Inny cid, zły rodzaj, nie-base64, za duże – bez obrazka (adresu WWW nie pobieramy).
        for data in [
            format!("<data xmlns='urn:xmpp:bob' cid='inny' type='image/png'>{PNG}</data>"),
            format!(
                "<data xmlns='urn:xmpp:bob' cid='sha1+abc@bob.xmpp.org' type='text/html'>{PNG}</data>"
            ),
            "<data xmlns='urn:xmpp:bob' cid='sha1+abc@bob.xmpp.org' type='image/png'>!!!</data>"
                .into(),
            format!(
                "<data xmlns='urn:xmpp:bob' cid='sha1+abc@bob.xmpp.org' type='image/png'>{}</data>",
                "A".repeat(MAX_MEDIA_BYTES / 3 * 4 + 400)
            ),
        ] {
            assert_eq!(media_of(&query(&data)), None, "{data:.80}");
        }
    }

    #[test]
    fn register_errors_follow_the_pattern() {
        let err = |c: DefinedCondition, text: &str| {
            let mut e = StanzaError::new(ErrorType::Modify, c, "en", text);
            if text.is_empty() {
                e.texts.clear();
            }
            e
        };
        assert!(
            register_error(&err(DefinedCondition::Conflict, ""), false)
                .starts_with("Wybierz inny login")
        );
        assert!(
            register_error(
                &err(DefinedCondition::NotAcceptable, "The password is too weak"),
                false
            )
            .starts_with("Wprowadzone hasło jest zbyt słabe.")
        );
        assert!(register_error(&err(DefinedCondition::NotAllowed, ""), true).contains("CAPTCHA"));
        assert!(
            register_error(&err(DefinedCondition::NotAllowed, ""), false).contains("wyłączony")
        );
        let long = register_error(
            &err(DefinedCondition::Forbidden, &"x\u{85}".repeat(400)),
            false,
        );
        assert!(long.chars().count() < 450 && !long.contains('\u{85}'));
    }
}
