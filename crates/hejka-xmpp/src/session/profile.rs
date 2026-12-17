//! Pseudonim (XEP-0172) i słuchany utwór (XEP-0118) kontaktów: pseudonim z prośby o autoryzację
//! i z powiadomień PEP, utwór z powiadomień PEP. Własny utwór publikuje program, gdy poda go
//! wtyczka (API 3, `now-playing`; wzór brał go z odtwarzaczy Windows).

use hejka_core::contact;
use tokio_xmpp::minidom::Element;
use tokio_xmpp::parsers::message::Message;

use super::Session;
use super::files::NS_PUBSUB_EVENT;
use crate::{Event, Tune};

pub(crate) const NS_NICK: &str = "http://jabber.org/protocol/nick";
pub(crate) const NS_TUNE: &str = "http://jabber.org/protocol/tune";
/// Najdłuższy pseudonim (znaki).
pub const MAX_NICK: usize = 64;
/// Najdłuższe pole utworu (wykonawca, tytuł, źródło; znaki).
pub const MAX_TUNE_FIELD: usize = 128;
/// Najdłuższy adres utworu (znaki).
pub const MAX_TUNE_URI: usize = 500;

/// Adres utworu: tylko `http`/`https`, bez odstępów i znaków sterujących; inny – pusty.
pub fn clean_tune_uri(raw: &str) -> String {
    let u = raw.trim();
    let lower = u.to_ascii_lowercase();
    let ok = (lower.starts_with("https://") || lower.starts_with("http://"))
        && u.chars().count() <= MAX_TUNE_URI
        && !u.chars().any(|c| c.is_whitespace() || c.is_control());
    if ok { u.to_owned() } else { String::new() }
}

/// Utwór oczyszczony jak przy odbiorze; bez wykonawcy i tytułu – `None` (koniec słuchania).
pub fn clean_tune(t: &Tune) -> Option<Tune> {
    let tune = Tune {
        artist: contact::clean_text(&t.artist, MAX_TUNE_FIELD),
        title: contact::clean_text(&t.title, MAX_TUNE_FIELD),
        source: contact::clean_text(&t.source, MAX_TUNE_FIELD),
        length: t.length.filter(|l| *l > 0),
        uri: clean_tune_uri(&t.uri),
    };
    (!tune.artist.is_empty() || !tune.title.is_empty()).then_some(tune)
}

/// Element `<tune/>` do publikacji (XEP-0118 §4); `None` – pusty (koniec słuchania).
pub(crate) fn tune_element(tune: Option<&Tune>) -> Element {
    let mut el = Element::builder("tune", NS_TUNE);
    if let Some(t) = tune.and_then(clean_tune) {
        let length = t.length.map(|l| l.to_string()).unwrap_or_default();
        for (name, value) in [
            ("artist", &t.artist),
            ("length", &length),
            ("source", &t.source),
            ("title", &t.title),
            ("uri", &t.uri),
        ] {
            if !value.is_empty() {
                el = el.append(
                    Element::builder(name, NS_TUNE)
                        .append(value.clone())
                        .build(),
                );
            }
        }
    }
    el.build()
}

/// Pseudonim po oczyszczeniu; pusty – brak.
fn clean_nick(s: &str) -> Option<String> {
    let n = contact::clean_text(s, MAX_NICK);
    (!n.is_empty()).then_some(n)
}

/// Pseudonim z dodatków obecności (`<nick/>` w prośbie o autoryzację, XEP-0172 §4.2).
pub(crate) fn presence_nick(payloads: &[Element]) -> Option<String> {
    payloads
        .iter()
        .find(|p| p.is("nick", NS_NICK))
        .and_then(|p| clean_nick(&p.text()))
}

fn tune_of(el: &Element) -> Option<Tune> {
    let field = |name: &str| {
        el.get_child(name, NS_TUNE)
            .map(|c| contact::clean_text(&c.text(), MAX_TUNE_FIELD))
            .unwrap_or_default()
    };
    let tune = Tune {
        artist: field("artist"),
        title: field("title"),
        source: field("source"),
        length: el
            .get_child("length", NS_TUNE)
            .and_then(|c| c.text().trim().parse::<u16>().ok())
            .filter(|l| *l > 0),
        uri: el
            .get_child("uri", NS_TUNE)
            .map(|c| clean_tune_uri(&c.text()))
            .unwrap_or_default(),
    };
    // Pusty `<tune/>` – kontakt przestał słuchać (XEP-0118 §4.2).
    (!tune.artist.is_empty() || !tune.title.is_empty()).then_some(tune)
}

/// Co niesie powiadomienie PEP.
#[derive(Debug, PartialEq)]
enum Notice {
    Nick(Option<String>),
    Tune(Option<Tune>),
}

fn notice(m: &Message) -> Option<Notice> {
    let event = m.payloads.iter().find(|p| p.is("event", NS_PUBSUB_EVENT))?;
    let items = event.get_child("items", NS_PUBSUB_EVENT)?;
    let node = items.attr("node")?;
    if node != NS_NICK && node != NS_TUNE {
        return None;
    }
    // Usunięcie elementu (`<retract/>`) albo brak treści – nic nie publikuje.
    let payload = items
        .get_child("item", NS_PUBSUB_EVENT)
        .and_then(|i| i.children().next());
    Some(if node == NS_NICK {
        Notice::Nick(
            payload
                .filter(|p| p.is("nick", NS_NICK))
                .and_then(|p| clean_nick(&p.text())),
        )
    } else {
        Notice::Tune(payload.filter(|p| p.is("tune", NS_TUNE)).and_then(tune_of))
    })
}

impl Session {
    /// Publikuje własny utwór w PEP (węzeł XEP-0118, pozycja `current`); odpowiedź serwera
    /// (także błąd – serwer bez PEP) nie jest potrzebna.
    pub(crate) async fn publish_tune(&mut self, tune: Option<Tune>) {
        let id = self.new_id();
        let payload = super::files::publish(NS_TUNE, "current", tune_element(tune.as_ref()));
        self.send(super::files::iq_set(id, payload)).await;
    }

    /// Powiadomienie PEP o pseudonimie albo utworze kontaktu; `true` – obsłużone.
    pub(crate) fn profile_message_in(&self, m: &Message) -> bool {
        let Some(notice) = notice(m) else {
            return false;
        };
        // PEP przychodzi z adresu bez zasobu.
        let Some(from) = m.from.as_ref().filter(|f| f.resource().is_none()) else {
            return true;
        };
        let jid = from.to_bare().to_string();
        self.emit(match notice {
            Notice::Nick(nick) => Event::Nick { jid, nick },
            Notice::Tune(tune) => Event::Tune { jid, tune },
        });
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn msg(xml: &str) -> Message {
        let el: Element = format!(
            "<message xmlns='jabber:client' from='ala@example.org'>\
             <event xmlns='{NS_PUBSUB_EVENT}'>{xml}</event></message>"
        )
        .parse()
        .unwrap();
        Message::try_from(el).unwrap()
    }

    #[test]
    fn presence_nick_is_cleaned() {
        let el: Element = format!("<nick xmlns='{NS_NICK}'> Ala\u{85} </nick>")
            .parse()
            .unwrap();
        assert_eq!(presence_nick(&[el]).as_deref(), Some("Ala"));
        let empty: Element = format!("<nick xmlns='{NS_NICK}'>  </nick>")
            .parse()
            .unwrap();
        assert_eq!(presence_nick(&[empty]), None);
        let long: Element = format!("<nick xmlns='{NS_NICK}'>{}</nick>", "x".repeat(500))
            .parse()
            .unwrap();
        assert_eq!(presence_nick(&[long]).unwrap().chars().count(), MAX_NICK);
    }

    #[test]
    fn pep_nick_and_retraction() {
        let m = msg(&format!(
            "<items node='{NS_NICK}'><item id='current'><nick xmlns='{NS_NICK}'>Ala</nick></item></items>"
        ));
        assert_eq!(notice(&m), Some(Notice::Nick(Some("Ala".into()))));
        let m = msg(&format!(
            "<items node='{NS_NICK}'><retract id='current'/></items>"
        ));
        assert_eq!(notice(&m), Some(Notice::Nick(None)));
    }

    #[test]
    fn pep_tune_fields_and_stop() {
        let m = msg(&format!(
            "<items node='{NS_TUNE}'><item id='current'><tune xmlns='{NS_TUNE}'>\
             <artist>Yes</artist><length>686</length><source>Yessongs</source>\
             <title>Heart of the Sunrise</title><track>3</track></tune></item></items>"
        ));
        assert_eq!(
            notice(&m),
            Some(Notice::Tune(Some(Tune {
                artist: "Yes".into(),
                title: "Heart of the Sunrise".into(),
                source: "Yessongs".into(),
                length: Some(686),
                uri: String::new(),
            })))
        );
        let stop = msg(&format!(
            "<items node='{NS_TUNE}'><item id='current'><tune xmlns='{NS_TUNE}'/></item></items>"
        ));
        assert_eq!(notice(&stop), Some(Notice::Tune(None)));
        // Długość spoza zakresu – pominięta, utwór zostaje.
        let bad = msg(&format!(
            "<items node='{NS_TUNE}'><item><tune xmlns='{NS_TUNE}'>\
             <title>{}</title><length>-5</length></tune></item></items>",
            "t".repeat(400)
        ));
        let Some(Notice::Tune(Some(t))) = notice(&bad) else {
            panic!("utwór");
        };
        assert_eq!(t.length, None);
        assert_eq!(t.title.chars().count(), MAX_TUNE_FIELD);
    }

    #[test]
    fn own_tune_element() {
        let t = Tune {
            artist: " Yes\u{7} ".into(),
            title: "Roundabout".into(),
            source: String::new(),
            length: Some(510),
            uri: "javascript:alert(1)".into(),
        };
        let el = tune_element(Some(&t));
        assert!(el.is("tune", NS_TUNE));
        let names: Vec<&str> = el.children().map(|c| c.name()).collect();
        assert_eq!(names, ["artist", "length", "title"]);
        assert_eq!(el.get_child("artist", NS_TUNE).unwrap().text(), "Yes");
        // Bez wykonawcy i tytułu – pusty utwór (koniec słuchania).
        let empty = Tune::default();
        assert_eq!(tune_element(Some(&empty)).children().count(), 0);
        assert_eq!(tune_element(None).children().count(), 0);
        assert_eq!(clean_tune_uri(" https://x.pl/a "), "https://x.pl/a");
        assert_eq!(clean_tune_uri("https://x.pl/a b"), "");
        assert_eq!(clean_tune_uri("ftp://x.pl/"), "");
    }

    #[test]
    fn other_nodes_are_not_ours() {
        let m = msg("<items node='urn:xmpp:avatar:metadata'><item/></items>");
        assert_eq!(notice(&m), None);
    }
}
