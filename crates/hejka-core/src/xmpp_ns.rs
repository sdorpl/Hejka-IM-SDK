//! Przestrzenie nazw XML rozszerzeń XMPP wtyczek (`xmpp.namespaces` w opisie wtyczki, API 3; wzór
//! `SendXML`, `Interpret/XML`, `SetAgent`). Wtyczka dostaje i wysyła tylko elementy ze swoich
//! przestrzeni; przestrzenie rdzenia (lista, logowanie, pokoje, archiwum, PEP, rozszerzenia
//! wiadomości…) są zabronione, żeby wtyczka nie podszyła się pod program ani nie przechwyciła jego
//! strof. Sprawdza je opis wtyczki przy instalacji i ponownie sesja XMPP.

/// Najwięcej przestrzeni nazw jednej wtyczki.
pub const MAX_PLUGIN_NAMESPACES: usize = 8;
/// Najdłuższa przestrzeń nazw.
pub const MAX_NAMESPACE: usize = 200;

/// Przestrzenie rdzenia – dokładnie.
const CORE: &[&str] = &[
    "vcard-temp",
    "vcard-temp:x:update",
    "storage:bookmarks",
    "urn:xmpp:ping",
    "urn:xmpp:time",
    "urn:xmpp:receipts",
    "urn:xmpp:blocking",
    "urn:xmpp:hints",
    "urn:xmpp:delay",
    "http://jabber.org/protocol/caps",
    "http://jabber.org/protocol/chatstates",
    "http://jabber.org/protocol/commands",
    "http://jabber.org/protocol/nick",
    "http://jabber.org/protocol/tune",
    "http://jabber.org/protocol/address",
    "http://jabber.org/protocol/rsm",
];

/// Przestrzenie rdzenia – początki (całe rodziny, także przyszłe wersje).
const CORE_PREFIXES: &[&str] = &[
    // RFC 6120/6121, logowanie, strumień, błędy strof, wizytówka vCard 4.
    "jabber:",
    "urn:ietf:params:xml:ns:",
    "http://etherx.jabber.org/",
    "http://jabber.org/protocol/disco",
    "http://jabber.org/protocol/muc",
    "http://jabber.org/protocol/pubsub",
    "http://jabber.org/protocol/si",
    "http://jabber.org/protocol/ibb",
    "http://jabber.org/features/",
    "urn:xmpp:attention:",
    "urn:xmpp:avatar:",
    "urn:xmpp:bind:",
    "urn:xmpp:bookmarks:",
    "urn:xmpp:captcha",
    "urn:xmpp:carbons:",
    "urn:xmpp:chat-markers:",
    "urn:xmpp:csi:",
    "urn:xmpp:fallback:",
    "urn:xmpp:features:",
    "urn:xmpp:forward:",
    "urn:xmpp:http:upload",
    "urn:xmpp:mam:",
    "urn:xmpp:message-correct:",
    "urn:xmpp:message-retract:",
    "urn:xmpp:muc:",
    "urn:xmpp:omemo:",
    "urn:xmpp:ping",
    "urn:xmpp:push:",
    "urn:xmpp:reactions:",
    "urn:xmpp:reply:",
    "urn:xmpp:sasl:",
    "urn:xmpp:sid:",
    "urn:xmpp:sm:",
    "urn:xmpp:mucsub:",
];

/// Przestrzeń wtyczki: `urn:`, `http://` albo `https://`, do [`MAX_NAMESPACE`] znaków ASCII bez
/// odstępów, spoza rdzenia. Błąd – opis dla autora wtyczki.
pub fn check_plugin_namespace(ns: &str) -> Result<(), String> {
    let lower = ns.to_ascii_lowercase();
    if CORE.contains(&lower.as_str()) || CORE_PREFIXES.iter().any(|p| lower.starts_with(p)) {
        let ns: String = ns
            .chars()
            .filter(|c| !c.is_control())
            .take(MAX_NAMESPACE)
            .collect();
        return Err(format!(
            "przestrzeń nazw „{ns}” należy do programu – wtyczka jej nie użyje"
        ));
    }
    if ns.is_empty()
        || ns.len() > MAX_NAMESPACE
        || !ns.bytes().all(|b| b.is_ascii_graphic())
        || !["urn:", "http://", "https://"]
            .iter()
            .any(|p| lower.starts_with(p) && lower.len() > p.len())
    {
        return Err(format!(
            "zła przestrzeń nazw (urn:, http:// albo https://, do {MAX_NAMESPACE} znaków ASCII)"
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plugin_namespaces_exclude_the_core() {
        for ok in [
            "urn:example:gra:1",
            "https://hejka.example/ns/gra",
            "http://example.org/protocol/whiteboard",
            "urn:xmpp:jingle-message:0",
        ] {
            assert_eq!(check_plugin_namespace(ok), Ok(()), "{ok}");
        }
        for core in [
            "jabber:iq:roster",
            "jabber:client",
            "JABBER:IQ:ROSTER",
            "urn:ietf:params:xml:ns:xmpp-sasl",
            "http://jabber.org/protocol/muc#admin",
            "http://jabber.org/protocol/disco#info",
            "http://jabber.org/protocol/pubsub#event",
            "urn:xmpp:mam:2",
            "urn:xmpp:carbons:2",
            "urn:xmpp:blocking",
            "urn:xmpp:receipts",
            "http://jabber.org/protocol/tune",
            "urn:xmpp:reactions:0",
        ] {
            assert!(
                check_plugin_namespace(core)
                    .unwrap_err()
                    .contains("programu"),
                "{core}"
            );
        }
        for bad in [
            "",
            "urn:",
            "gra",
            "ftp://x",
            "urn:a b",
            "urn:ą",
            &format!("urn:{}", "x".repeat(MAX_NAMESPACE)),
        ] {
            assert!(
                check_plugin_namespace(bad).unwrap_err().contains("zła"),
                "{bad}"
            );
        }
    }
}
