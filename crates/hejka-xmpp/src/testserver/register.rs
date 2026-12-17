//! Rejestracja konta przed zalogowaniem (XEP-0077) i obrazek do przepisania (CAPTCHA,
//! XEP-0158 z danymi XEP-0231) – dla konta i bramki GG serwera testowego.

use tokio_xmpp::minidom::Element;
use tokio_xmpp::minidom::rxml::xml_ncname;
use tokio_xmpp::parsers::stanza_error::DefinedCondition;

pub(super) const NS_REGISTER: &str = "jabber:iq:register";
const NS_DATA: &str = "jabber:x:data";
const NS_CAPTCHA: &str = "urn:xmpp:captcha";
const NS_MEDIA: &str = "urn:xmpp:media-element";
const NS_BOB: &str = "urn:xmpp:bob";
/// Odpowiedź na obrazek serwera testowego.
pub const CAPTCHA_ANSWER: &str = "hejka";
/// Obrazek z napisem „hejka” (PNG).
const PNG: &str = "iVBORw0KGgoAAAANSUhEUgAAAHwAAAAkCAAAAABuqAH4AAAAlElEQVR42u2XQQ6AIBADfQ4v9rtq4gVsi0AUMLZHYDuFbAIs20Athg+Dh0OtBnFtrY/h34SrIIbPC19BqUGIxGCq4a7rmU+y83OKxekGxyKM0xGO4zxNM5wVMgPRZOpwso35FBzrMnHeh6MgTU+43jmbDER3cAVmPobPCa95QJQ2quHzwnP3uRoruVgMHw/3F/lX8B0JcQLrpXK45AAAAABJRU5ErkJggg==";
const CID: &str = "sha1+8f2d1c0e@bob.xmpp.org";

fn field(var: &str, kind: &str, label: &str, value: &str) -> Element {
    let mut f = Element::builder("field", NS_DATA)
        .attr(xml_ncname!("var").into(), var)
        .attr(xml_ncname!("type").into(), kind)
        .attr(xml_ncname!("label").into(), label)
        .build();
    if !value.is_empty() {
        f.append_child(Element::builder("value", NS_DATA).append(value).build());
    }
    f
}

/// Formularz rejestracji: nazwa i hasło, z `captcha` – także obrazek (pole `ocr`) i dane BoB.
pub(super) fn form(instructions: &str, user_label: &str, captcha: bool) -> Element {
    let mut x = Element::builder("x", NS_DATA)
        .attr(xml_ncname!("type").into(), "form")
        .build();
    x.append_child(field(
        "FORM_TYPE",
        "hidden",
        "",
        if captcha { NS_CAPTCHA } else { NS_REGISTER },
    ));
    if captcha {
        x.append_child(field("challenge", "hidden", "", "c1"));
    }
    x.append_child(field("username", "text-single", user_label, ""));
    x.append_child(field("password", "text-private", "Hasło", ""));
    let mut q = Element::builder("query", NS_REGISTER)
        .append(
            Element::builder("instructions", NS_REGISTER)
                .append(instructions)
                .build(),
        )
        .build();
    if captcha {
        let mut ocr = field("ocr", "text-single", "Przepisz tekst z obrazka", "");
        ocr.append_child(
            Element::builder("media", NS_MEDIA)
                .append(
                    Element::builder("uri", NS_MEDIA)
                        .attr(xml_ncname!("type").into(), "image/png")
                        .append(format!("cid:{CID}"))
                        .build(),
                )
                .build(),
        );
        x.append_child(ocr);
        q.append_child(x);
        q.append_child(
            Element::builder("data", NS_BOB)
                .attr(xml_ncname!("cid").into(), CID)
                .attr(xml_ncname!("type").into(), "image/png")
                .append(PNG)
                .build(),
        );
    } else {
        q.append_child(x);
    }
    q
}

/// Wartość pola wysłanego formularza.
pub(super) fn value(query: &Element, var: &str) -> Option<String> {
    query
        .get_child("x", NS_DATA)?
        .children()
        .find(|f| f.is("field", NS_DATA) && f.attr("var") == Some(var))?
        .get_child("value", NS_DATA)
        .map(|v| v.text())
}

/// Sprawdza wysłany formularz: z `captcha` – typ formularza, wyzwanie i odpowiedź.
pub(super) fn check_captcha(query: &Element, captcha: bool) -> Result<(), DefinedCondition> {
    if !captcha {
        return Ok(());
    }
    let form_type = value(query, "FORM_TYPE");
    if form_type.as_deref() != Some(NS_CAPTCHA)
        || value(query, "challenge").as_deref() != Some("c1")
    {
        return Err(DefinedCondition::BadRequest);
    }
    if value(query, "ocr").as_deref() != Some(CAPTCHA_ANSWER) {
        return Err(DefinedCondition::NotAllowed);
    }
    Ok(())
}

/// Nowe konto: `Ok(nazwa, hasło)` albo warunek błędu z tekstem (jak ejabberd).
pub(super) fn new_account(
    query: &Element,
    captcha: bool,
    taken: impl Fn(&str) -> bool,
) -> Result<(String, String), (DefinedCondition, &'static str)> {
    check_captcha(query, captcha).map_err(|c| (c, "The CAPTCHA verification has failed"))?;
    let user = value(query, "username").unwrap_or_default();
    let password = value(query, "password").unwrap_or_default();
    if user.is_empty() || !user.chars().all(|c| c.is_ascii_alphanumeric() || c == '.') {
        return Err((DefinedCondition::NotAcceptable, "Malformed username"));
    }
    if taken(&user) {
        return Err((DefinedCondition::Conflict, "The account already exists"));
    }
    if password.chars().count() < 6 {
        return Err((DefinedCondition::NotAcceptable, "The password is too weak"));
    }
    Ok((user.to_lowercase(), password))
}
