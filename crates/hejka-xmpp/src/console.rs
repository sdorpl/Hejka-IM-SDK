//! Konsola XML: strofy jako tekst (z maskowaniem haseł) i strofy wpisane ręcznie.
//! Logowanie SASL odbywa się przed sesją, więc nie trafia do konsoli; maskujemy jeszcze
//! elementy `<password>` (rejestracja i zmiana hasła, XEP-0077) i hasła pokojów.

use tokio_xmpp::Stanza;
use tokio_xmpp::minidom::Element;
use tokio_xmpp::parsers::iq::Iq;
use tokio_xmpp::parsers::message::Message;
use tokio_xmpp::parsers::presence::Presence;

/// Najdłuższa strofa wpisana w konsoli.
pub const MAX_RAW: usize = 64 * 1024;
/// Najdłuższy tekst strofy pokazany w konsoli (dłuższy – przycięty).
pub const MAX_SHOWN: usize = 256 * 1024;

const MASK: &str = "********";

/// Strofa jako tekst XML do konsoli, z zamaskowanymi hasłami.
pub fn render(stanza: &Stanza) -> String {
    let el: Element = match stanza {
        Stanza::Iq(iq) => iq.clone().into(),
        Stanza::Message(m) => m.clone().into(),
        Stanza::Presence(p) => p.clone().into(),
    };
    render_element(&el)
}

pub(crate) fn render_element(el: &Element) -> String {
    let mut el = el.clone();
    mask(&mut el);
    let mut out = Vec::new();
    if el.write_to(&mut out).is_err() {
        return "(nie można pokazać strofy)".into();
    }
    let mut text = String::from_utf8_lossy(&out).into_owned();
    if text.len() > MAX_SHOWN {
        let mut cut = MAX_SHOWN;
        while !text.is_char_boundary(cut) {
            cut -= 1;
        }
        text.truncate(cut);
        text.push_str("… (przycięto)");
    }
    text
}

/// Zastępuje treść każdego elementu `password` (w dowolnej przestrzeni nazw).
fn mask(el: &mut Element) {
    if el.name() == "password" {
        let has_text = el.texts().any(|t| !t.is_empty());
        let mut fresh = Element::builder("password", el.ns()).build();
        if has_text {
            fresh.append_text_node(MASK);
        }
        *el = fresh;
        return;
    }
    for child in el.children_mut() {
        mask(child);
    }
}

/// Strofa wpisana w konsoli: poprawny XML, jeden element `message`, `presence` albo `iq`
/// w przestrzeni `jabber:client`.
pub fn parse_raw(xml: &str) -> Result<Stanza, String> {
    if xml.len() > MAX_RAW {
        return Err(format!(
            "Strofa jest za długa (limit {} KiB)",
            MAX_RAW / 1024
        ));
    }
    let xml = xml.trim();
    // Bez przestrzeni nazw strofa i tak należy do strumienia klienta – dopisujemy ją.
    let el: Element = match xml.parse() {
        Ok(el) => el,
        Err(_) => with_client_ns(xml)
            .parse()
            .map_err(|e| format!("Nieprawidłowy XML: {e}"))?,
    };
    if el.ns() != "jabber:client" {
        return Err("Strofa musi być w przestrzeni nazw jabber:client".into());
    }
    match el.name() {
        "message" => Message::try_from(el)
            .map(Stanza::Message)
            .map_err(|e| e.to_string()),
        "presence" => Presence::try_from(el)
            .map(Stanza::Presence)
            .map_err(|e| e.to_string()),
        "iq" => Iq::try_from(el).map(Stanza::Iq).map_err(|e| e.to_string()),
        other => Err(format!(
            "Nieznana strofa <{other}> – dozwolone: message, presence, iq"
        )),
    }
}

/// Dopisuje `xmlns="jabber:client"` do pierwszego znacznika, jeśli go nie ma.
fn with_client_ns(xml: &str) -> String {
    let Some(rest) = xml.strip_prefix('<') else {
        return xml.to_owned();
    };
    let end = rest
        .find(|c: char| c.is_whitespace() || c == '>' || c == '/')
        .unwrap_or(rest.len());
    let (name, tail) = rest.split_at(end);
    let head: String = tail.chars().take_while(|c| *c != '>').collect();
    if head.contains("xmlns=") {
        return xml.to_owned();
    }
    format!("<{name} xmlns=\"jabber:client\"{tail}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn passwords_are_masked() {
        let el: Element =
            "<iq xmlns='jabber:client' type='set' id='1'><query xmlns='jabber:iq:register'>\
            <username>jan</username><password>tajne</password></query></iq>"
                .parse()
                .unwrap();
        let text = render_element(&el);
        assert!(!text.contains("tajne"), "{text}");
        assert!(text.contains(MASK));
        assert!(text.contains("jan"));
        let el: Element = "<presence xmlns='jabber:client' to='pokoj@muc.x/ja'>\
            <x xmlns='http://jabber.org/protocol/muc'><password>sekret</password></x></presence>"
            .parse()
            .unwrap();
        assert!(!render_element(&el).contains("sekret"));
    }

    #[test]
    fn raw_stanzas_are_checked() {
        let s = parse_raw("<message to='ola@hejka.test' type='chat'><body>hej</body></message>")
            .unwrap();
        assert!(matches!(s, Stanza::Message(_)));
        assert!(matches!(
            parse_raw("<presence/>").unwrap(),
            Stanza::Presence(_)
        ));
        assert!(parse_raw("<iq type='get' id='a'><ping xmlns='urn:xmpp:ping'/></iq>").is_ok());
        assert!(parse_raw("<stream:stream>").is_err());
        assert!(parse_raw("<auth xmlns='urn:ietf:params:xml:ns:xmpp-sasl'/>").is_err());
        assert!(parse_raw("<foo/>").is_err());
        assert!(parse_raw("nie xml").is_err());
        assert!(
            parse_raw(&format!(
                "<message><body>{}</body></message>",
                "x".repeat(MAX_RAW)
            ))
            .is_err()
        );
        // IQ bez id albo typu – odrzucone przez parser strof.
        assert!(parse_raw("<iq><ping xmlns='urn:xmpp:ping'/></iq>").is_err());
    }
}
