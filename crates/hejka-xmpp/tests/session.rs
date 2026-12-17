//! Klient Hejka IM z serwerem testowym: logowanie, lista, obecność, wiadomości, błędy.

use std::time::Duration;

use hejka_core::account::Secret;
use hejka_core::contact::{Availability, ChatState, MAX_MESSAGE, Subscription};
use hejka_xmpp::testserver::TestServer;
use hejka_xmpp::{
    Bookmark, Command, Config, Event, Extras, Handle, Outgoing, Security, Server, spawn,
};
use tokio::sync::mpsc::UnboundedReceiver;
use tokio_xmpp::minidom::Element;

const WAIT: Duration = Duration::from_secs(10);

async fn server() -> TestServer {
    let s = TestServer::start("hejka.test").await.unwrap();
    s.add_user("jan", "tajne");
    s.add_user("ola", "haslo");
    s.add_contact("jan", "ola@hejka.test", Some("Ola"), &["Znajomi"]);
    s.add_contact("ola", "jan@hejka.test", None, &[]);
    s
}

fn config(server: &TestServer, local: &str, password: &str) -> Config {
    Config {
        jid: format!("{local}@hejka.test"),
        password: Secret::new(password.into()).unwrap(),
        resource: "Test".into(),
        priority: 0,
        server: Server::Host {
            host: "127.0.0.1".into(),
            port: server.addr().port(),
        },
        security: Security::PlainLocal,
        network: Default::default(),
        roster: None,
    }
}

/// Czeka na zdarzenie spełniające warunek; pozostałe pomija.
async fn wait_for(
    rx: &mut UnboundedReceiver<Event>,
    what: &str,
    f: impl Fn(&Event) -> bool,
) -> Event {
    let fut = async {
        while let Some(ev) = rx.recv().await {
            if f(&ev) {
                return ev;
            }
        }
        panic!("kanał zamknięty, brak: {what}");
    };
    tokio::time::timeout(WAIT, fut)
        .await
        .unwrap_or_else(|_| panic!("brak zdarzenia: {what}"))
}

async fn login(
    server: &TestServer,
    local: &str,
    password: &str,
) -> (Handle, UnboundedReceiver<Event>) {
    let (h, mut rx) = spawn(config(server, local, password)).unwrap();
    wait_for(&mut rx, "Online", |e| matches!(e, Event::Online { .. })).await;
    (h, rx)
}

#[tokio::test]
async fn login_roster_presence_and_messages() {
    let server = server().await;
    let (jan, mut jan_rx) = spawn(config(&server, "jan", "tajne")).unwrap();
    assert_eq!(jan_rx.recv().await, Some(Event::Connecting));
    let Event::Online { jid } =
        wait_for(&mut jan_rx, "Online", |e| matches!(e, Event::Online { .. })).await
    else {
        unreachable!()
    };
    assert_eq!(jid, "jan@hejka.test/Test");
    let Event::Roster(list) =
        wait_for(&mut jan_rx, "Roster", |e| matches!(e, Event::Roster(_))).await
    else {
        unreachable!()
    };
    assert_eq!(list.len(), 1);
    assert_eq!(list[0].jid, "ola@hejka.test");
    assert_eq!(list[0].name.as_deref(), Some("Ola"));
    assert_eq!(list[0].groups, ["Znajomi"]);
    assert_eq!(list[0].subscription, Subscription::Both);

    // Ola wchodzi z opisem – Jan widzi jej stan; Ola dostaje stan Jana.
    let (ola, mut ola_rx) = spawn(config(&server, "ola", "haslo")).unwrap();
    ola.send(Command::SetPresence {
        availability: Availability::Away,
        status: "Na kawie".into(),
    });
    let ev = wait_for(
        &mut jan_rx,
        "obecność Oli",
        |e| matches!(e, Event::Presence { jid, .. } if jid == "ola@hejka.test"),
    )
    .await;
    assert_eq!(
        ev,
        Event::Presence {
            jid: "ola@hejka.test".into(),
            resource: "Test".into(),
            availability: Availability::Away,
            status: "Na kawie".into(),
            priority: 0,
        }
    );
    let ev = wait_for(
        &mut ola_rx,
        "obecność Jana",
        |e| matches!(e, Event::Presence { jid, .. } if jid == "jan@hejka.test"),
    )
    .await;
    assert!(matches!(
        ev,
        Event::Presence {
            availability: Availability::Available,
            ..
        }
    ));

    // Wiadomość w obie strony.
    jan.send(Command::SendMessage {
        to: "ola@hejka.test".into(),
        body: "Hejka!".into(),
        id: None,
    });
    let ev = wait_for(&mut ola_rx, "wiadomość", |e| {
        matches!(e, Event::Message { .. })
    })
    .await;
    let Event::Message { ids, .. } = &ev else {
        unreachable!()
    };
    // Serwer nadał stały identyfikator dla adresata (XEP-0359).
    assert!(ids.sid.starts_with("arch-"), "{ids:?}");
    assert_eq!(
        ev,
        Event::Message {
            from: "jan@hejka.test".into(),
            resource: "Test".into(),
            body: "Hejka!".into(),
            truncated: false,
            sent: None,
            ids: ids.clone(),
            extra: Default::default(),
        }
    );

    // Wyjście Oli z opisem: Jan widzi „niedostępna”, Ola dostaje Closed.
    ola.send(Command::SetPresence {
        availability: Availability::Unavailable,
        status: "Pa".into(),
    });
    wait_for(&mut ola_rx, "Closed", |e| *e == Event::Closed).await;
    let ev = wait_for(
        &mut jan_rx,
        "wyjście Oli",
        // Wcześniej może dojść druga obecność „dostępna” – ze skrótem awatara (XEP-0153).
        |e| matches!(e, Event::Presence { jid, availability: Availability::Unavailable, .. } if jid == "ola@hejka.test"),
    )
    .await;
    assert!(matches!(ev, Event::Presence { ref status, .. } if status == "Pa"));

    jan.send(Command::Disconnect);
    wait_for(&mut jan_rx, "Closed", |e| *e == Event::Closed).await;
}

#[tokio::test]
async fn wrong_password_stops_without_retry() {
    let server = server().await;
    let (_h, mut rx) = spawn(config(&server, "jan", "zle")).unwrap();
    let ev = wait_for(&mut rx, "AuthFailed", |e| {
        matches!(e, Event::AuthFailed { .. } | Event::Online { .. })
    })
    .await;
    assert_eq!(
        ev,
        Event::AuthFailed {
            reason: "Nieprawidłowy identyfikator lub hasło".into()
        }
    );
    assert_eq!(wait_for(&mut rx, "Closed", |_| true).await, Event::Closed);
    // Kanał się zamyka – brak kolejnych prób.
    assert_eq!(tokio::time::timeout(WAIT, rx.recv()).await.unwrap(), None);
}

#[tokio::test]
async fn unreachable_server_reports_retry_and_disconnect_stops() {
    // Wolny port: zajmij i zwolnij.
    let port = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let cfg = Config {
        jid: "jan@hejka.test".into(),
        password: Secret::new("x".into()).unwrap(),
        resource: "Test".into(),
        priority: 0,
        server: Server::Host {
            host: "127.0.0.1".into(),
            port,
        },
        security: Security::PlainLocal,
        network: Default::default(),
        roster: None,
    };
    let (h, mut rx) = spawn(cfg).unwrap();
    let ev = wait_for(&mut rx, "Retrying", |e| matches!(e, Event::Retrying { .. })).await;
    let Event::Retrying { reason, retry_in } = ev else {
        unreachable!()
    };
    assert_eq!(reason, "Serwer odrzucił połączenie");
    assert_eq!(retry_in, Duration::from_secs(1));
    h.send(Command::Disconnect);
    wait_for(&mut rx, "Closed", |e| *e == Event::Closed).await;
}

#[tokio::test]
async fn commands_are_validated() {
    let server = server().await;
    let (jan, mut rx) = login(&server, "jan", "tajne").await;
    jan.send(Command::SendMessage {
        to: "nie jid@@".into(),
        body: "x".into(),
        id: None,
    });
    assert_eq!(
        wait_for(&mut rx, "Error", |e| matches!(e, Event::Error(_))).await,
        Event::Error("Nieprawidłowy adres odbiorcy".into())
    );
    jan.send(Command::SendMessage {
        to: "ola@hejka.test".into(),
        body: " \n ".into(),
        id: None,
    });
    assert_eq!(
        wait_for(&mut rx, "Error", |e| matches!(e, Event::Error(_))).await,
        Event::Error("Pusta wiadomość".into())
    );
    jan.send(Command::SendMessage {
        to: "ola@hejka.test".into(),
        body: "x".repeat(MAX_MESSAGE + 1),
        id: None,
    });
    assert_eq!(
        wait_for(&mut rx, "Error", |e| matches!(e, Event::Error(_))).await,
        Event::Error("Wiadomość jest za długa".into())
    );
}

#[tokio::test]
async fn foreign_stanzas_are_checked() {
    let server = server().await;
    let (_jan, mut rx) = login(&server, "jan", "tajne").await;
    wait_for(&mut rx, "Roster", |e| matches!(e, Event::Roster(_))).await;

    // Zmiana listy od obcego nadawcy – odrzucona (nie trafia do aplikacji).
    let push = |from: &str, jid: &str| -> Element {
        format!(
            "<iq xmlns='jabber:client' type='set' id='p1' {from}>\
             <query xmlns='jabber:iq:roster'><item jid='{jid}' name='X\u{85}Y'/></query></iq>"
        )
        .parse()
        .unwrap()
    };
    assert_eq!(
        server.inject("jan", push("from='zly@obcy.test'", "intruz@obcy.test")),
        1
    );
    // Prawidłowa zmiana od własnego serwera – przechodzi, nazwa oczyszczona (C1 → spacja).
    server.inject("jan", push("", "ewa@hejka.test"));
    let ev = wait_for(&mut rx, "RosterChanged", |e| {
        matches!(e, Event::RosterChanged { .. })
    })
    .await;
    let Event::RosterChanged {
        jid,
        contact: Some(c),
    } = ev
    else {
        panic!("{ev:?}")
    };
    assert_eq!(jid, "ewa@hejka.test");
    assert_eq!(c.name.as_deref(), Some("X Y"));

    // Wiadomość ze znakiem sterującym C1 i za długa – oczyszczona i przycięta.
    let body = format!("a\u{85}b{}", "ż".repeat(MAX_MESSAGE));
    let msg: Element = format!(
        "<message xmlns='jabber:client' from='ola@hejka.test/Dom' type='chat'><body>{body}</body></message>"
    )
    .parse()
    .unwrap();
    server.inject("jan", msg);
    let ev = wait_for(&mut rx, "Message", |e| matches!(e, Event::Message { .. })).await;
    let Event::Message {
        body,
        truncated,
        resource,
        ..
    } = ev
    else {
        unreachable!()
    };
    assert!(truncated && body.starts_with("abż") && body.len() <= MAX_MESSAGE);
    assert_eq!(resource, "Dom");

    // Wiadomość bez nadawcy – pomijana; połączenie działa dalej.
    let anon: Element = "<message xmlns='jabber:client' type='chat'><body>?</body></message>"
        .parse()
        .unwrap();
    server.inject("jan", anon);
    server.inject("jan", push("", "ula@hejka.test"));
    let ev = wait_for(&mut rx, "RosterChanged", |e| {
        matches!(e, Event::RosterChanged { .. })
    })
    .await;
    assert!(
        matches!(ev, Event::RosterChanged { ref jid, .. } if jid == "ula@hejka.test"),
        "{ev:?}"
    );
    assert_eq!(server.sessions_of("jan"), 1);
}

#[tokio::test]
async fn contacts_authorization_and_chat_states() {
    let server = server().await;
    server.add_user("ewa", "e");
    let (jan, mut jan_rx) = login(&server, "jan", "tajne").await;
    let (ewa, mut ewa_rx) = login(&server, "ewa", "e").await;
    wait_for(&mut jan_rx, "Roster", |e| matches!(e, Event::Roster(_))).await;

    // Dodanie kontaktu: zmiana listy wraca od serwera, Ewa dostaje prośbę o autoryzację.
    jan.send(Command::AddContact {
        jid: "ewa@hejka.test".into(),
        name: Some("  Ewa\u{85} ".into()),
        groups: vec!["Praca".into(), "Praca".into(), " ".into()],
    });
    let ev = wait_for(&mut jan_rx, "RosterChanged", |e| {
        matches!(e, Event::RosterChanged { .. })
    })
    .await;
    let Event::RosterChanged {
        contact: Some(c), ..
    } = ev
    else {
        panic!("{ev:?}")
    };
    assert_eq!(
        (c.name.as_deref(), c.groups.as_slice()),
        (Some("Ewa"), ["Praca".to_string()].as_slice())
    );
    let ev = wait_for(&mut ewa_rx, "AuthorizationRequest", |e| {
        matches!(e, Event::AuthorizationRequest { .. })
    })
    .await;
    assert_eq!(
        ev,
        Event::AuthorizationRequest {
            from: "jan@hejka.test".into(),
            nick: None,
        }
    );

    // Odmowa: Jan dostaje informację o cofnięciu autoryzacji.
    ewa.send(Command::Authorize {
        jid: "jan@hejka.test".into(),
        grant: false,
    });
    let ev = wait_for(&mut jan_rx, "AuthorizationRevoked", |e| {
        matches!(e, Event::AuthorizationRevoked { .. })
    })
    .await;
    assert_eq!(
        ev,
        Event::AuthorizationRevoked {
            from: "ewa@hejka.test".into()
        }
    );

    // Stan pisania i wiadomość ze stanem „aktywny”.
    jan.send(Command::SendChatState {
        to: "ewa@hejka.test".into(),
        state: ChatState::Composing,
    });
    let ev = wait_for(&mut ewa_rx, "ChatState", |e| {
        matches!(e, Event::ChatState { .. })
    })
    .await;
    assert!(
        matches!(ev, Event::ChatState { state: ChatState::Composing, ref from, .. } if from == "jan@hejka.test")
    );
    jan.send(Command::SendMessage {
        to: "ewa@hejka.test".into(),
        body: "Cześć".into(),
        id: None,
    });
    let ev = wait_for(&mut ewa_rx, "ChatState active", |e| {
        matches!(e, Event::ChatState { .. })
    })
    .await;
    assert!(matches!(
        ev,
        Event::ChatState {
            state: ChatState::Active,
            ..
        }
    ));
    let ev = wait_for(&mut ewa_rx, "Message", |e| {
        matches!(e, Event::Message { .. })
    })
    .await;
    assert!(matches!(ev, Event::Message { ref body, .. } if body == "Cześć"));

    // Usunięcie kontaktu: zmiana listy bez kontaktu.
    jan.send(Command::RemoveContact {
        jid: "ewa@hejka.test".into(),
    });
    let ev = wait_for(&mut jan_rx, "RosterChanged", |e| {
        matches!(e, Event::RosterChanged { .. })
    })
    .await;
    assert_eq!(
        ev,
        Event::RosterChanged {
            jid: "ewa@hejka.test".into(),
            contact: None
        }
    );

    // Błędne polecenie: zły adres.
    jan.send(Command::Authorize {
        jid: "zly adres".into(),
        grant: true,
    });
    assert_eq!(
        wait_for(&mut jan_rx, "Error", |e| matches!(e, Event::Error(_))).await,
        Event::Error("Nieprawidłowy identyfikator kontaktu".into())
    );
}

#[tokio::test]
async fn console_shows_stanzas_and_sends_raw() {
    let server = server().await;
    let (jan, mut jan_rx) = login(&server, "jan", "tajne").await;
    let (_ola, mut ola_rx) = login(&server, "ola", "haslo").await;
    jan.send(Command::SetConsole(true));
    jan.send(Command::SendMessage {
        to: "ola@hejka.test".into(),
        body: "przez konsolę".into(),
        id: None,
    });
    let Event::Xml { xml, .. } = wait_for(
        &mut jan_rx,
        "Xml out",
        |e| matches!(e, Event::Xml { incoming: false, xml } if xml.contains("<message")),
    )
    .await
    else {
        unreachable!()
    };
    assert!(xml.contains("przez konsolę"));

    jan.send(Command::SendRaw(
        "<message to='ola@hejka.test' type='chat'><body>surowa</body></message>".into(),
    ));
    wait_for(
        &mut ola_rx,
        "surowa",
        |e| matches!(e, Event::Message { body, .. } if body == "surowa"),
    )
    .await;
    jan.send(Command::SendRaw("<stream:features/>".into()));
    wait_for(&mut jan_rx, "błąd strofy", |e| {
        matches!(e, Event::Error(_))
    })
    .await;

    jan.send(Command::SetConsole(false));
    jan.send(Command::SendMessage {
        to: "ola@hejka.test".into(),
        body: "bez konsoli".into(),
        id: None,
    });
    wait_for(
        &mut ola_rx,
        "bez konsoli",
        |e| matches!(e, Event::Message { body, .. } if body == "bez konsoli"),
    )
    .await;
    while let Ok(ev) = jan_rx.try_recv() {
        if let Event::Xml { xml, .. } = ev {
            assert!(
                !xml.contains("bez konsoli"),
                "konsola zamknięta, a strofa przyszła"
            );
        }
    }
}

#[tokio::test]
async fn vcards_are_fetched_and_published() {
    use hejka_core::vcard::VCard;
    let server = server().await;
    let (jan, mut jan_rx) = login(&server, "jan", "tajne").await;
    let (ola, mut ola_rx) = login(&server, "ola", "haslo").await;

    // Brak wizytówki – pusta, bez błędu.
    jan.send(Command::RequestVCard { jid: None });
    let Event::VCard { jid, card } =
        wait_for(&mut jan_rx, "pusta", |e| matches!(e, Event::VCard { .. })).await
    else {
        unreachable!()
    };
    assert_eq!(jid, None);
    assert!(card.is_empty());

    let mut mine = VCard {
        nickname: "Ola".into(),
        full_name: "Aleksandra Nowak".into(),
        emails: vec!["ola@x.pl".into()],
        ..Default::default()
    };
    mine.home.locality = "Kraków".into();
    ola.send(Command::PublishVCard(Box::new(mine.clone())));
    wait_for(&mut ola_rx, "zapisana", |e| matches!(e, Event::VCardSaved)).await;

    jan.send(Command::RequestVCard {
        jid: Some("ola@hejka.test".into()),
    });
    let Event::VCard { jid, card } = wait_for(&mut jan_rx, "Oli", |e| {
        matches!(e, Event::VCard { jid: Some(_), .. })
    })
    .await
    else {
        unreachable!()
    };
    assert_eq!(jid.as_deref(), Some("ola@hejka.test"));
    assert_eq!(*card, mine);
}

#[tokio::test]
async fn blocklist_blocks_and_pushes_changes() {
    let server = server().await;
    let (jan, mut jan_rx) = login(&server, "jan", "tajne").await;
    let (ola, mut ola_rx) = login(&server, "ola", "haslo").await;
    jan.send(Command::RequestBlocklist);
    wait_for(
        &mut jan_rx,
        "pusta lista",
        |e| matches!(e, Event::Blocklist(l) if l.is_empty()),
    )
    .await;
    jan.send(Command::SetBlocked {
        jids: vec!["ola@hejka.test".into()],
        block: true,
    });
    wait_for(
        &mut jan_rx,
        "zmiana",
        |e| matches!(e, Event::BlocklistChanged { blocked, .. } if blocked == &["ola@hejka.test"]),
    )
    .await;
    ola.send(Command::SendMessage {
        to: "jan@hejka.test".into(),
        body: "zablokowana".into(),
        id: None,
    });
    jan.send(Command::SetBlocked {
        jids: vec!["ola@hejka.test".into()],
        block: false,
    });
    wait_for(
        &mut jan_rx,
        "odblokowanie",
        |e| matches!(e, Event::BlocklistChanged { unblocked, .. } if !unblocked.is_empty()),
    )
    .await;
    ola.send(Command::SendMessage {
        to: "jan@hejka.test".into(),
        body: "po odblokowaniu".into(),
        id: None,
    });
    let Event::Message { body, .. } = wait_for(&mut jan_rx, "wiadomość", |e| {
        matches!(e, Event::Message { .. })
    })
    .await
    else {
        unreachable!()
    };
    assert_eq!(body, "po odblokowaniu");
    // Błędny adres i puste odblokowanie (= wszyscy) nie są wysyłane.
    jan.send(Command::SetBlocked {
        jids: vec!["@@".into()],
        block: true,
    });
    wait_for(&mut jan_rx, "błąd", |e| matches!(e, Event::Error(_))).await;
    jan.send(Command::SetBlocked {
        jids: vec![],
        block: false,
    });
    jan.send(Command::RequestBlocklist);
    wait_for(&mut jan_rx, "lista", |e| matches!(e, Event::Blocklist(_))).await;
    drop(ola_rx.try_recv());
}

#[tokio::test]
async fn own_resources_see_each_other_and_talk() {
    let server = server().await;
    let (_jan, mut jan_rx) = login(&server, "jan", "tajne").await;
    let mut cfg = config(&server, "jan", "tajne");
    cfg.resource = "Telefon".into();
    let (phone, mut phone_rx) = spawn(cfg).unwrap();
    wait_for(&mut phone_rx, "Online", |e| {
        matches!(e, Event::Online { .. })
    })
    .await;

    // Własny JID na liście kontaktów: obecność każdego połączenia konta, także bieżącego.
    let own_presence = |r: &'static str| move |e: &Event| matches!(e, Event::Presence { jid, resource, .. } if jid == "jan@hejka.test" && resource == r);
    wait_for(&mut jan_rx, "Presence jan/Telefon", own_presence("Telefon")).await;
    wait_for(
        &mut phone_rx,
        "Presence jan/Telefon (bieżące)",
        own_presence("Telefon"),
    )
    .await;

    // Każde połączenie widzi drugie, ale nie samo siebie.
    let ev = wait_for(
        &mut jan_rx,
        "OwnResource Telefon",
        |e| matches!(e, Event::OwnResource { resource, .. } if resource == "Telefon"),
    )
    .await;
    assert!(
        matches!(ev, Event::OwnResource { availability, .. } if availability != Availability::Unavailable)
    );
    wait_for(
        &mut phone_rx,
        "OwnResource Test",
        |e| matches!(e, Event::OwnResource { resource, .. } if resource == "Test"),
    )
    .await;

    // Wiadomość między połączeniami – rozmowa z adresem „konto/zasób”.
    phone.send(Command::SendMessage {
        to: "jan@hejka.test/Test".into(),
        body: "z telefonu".into(),
        id: None,
    });
    let ev = wait_for(&mut jan_rx, "Message", |e| {
        matches!(e, Event::Message { .. })
    })
    .await;
    assert!(
        matches!(&ev, Event::Message { from, body, .. } if from == "jan@hejka.test/Telefon" && body == "z telefonu"),
        "{ev:?}"
    );

    // Rozłączenie drugiego połączenia – zasób niedostępny.
    phone.send(Command::Disconnect);
    wait_for(&mut jan_rx, "OwnResource Telefon niedostępny", |e| {
        matches!(e, Event::OwnResource { resource, availability: Availability::Unavailable, .. } if resource == "Telefon")
    })
    .await;
}

/// Zdarzenia do pierwszego spełniającego warunek; wszystkie po drodze – do sprawdzenia.
async fn collect_until(
    rx: &mut UnboundedReceiver<Event>,
    what: &str,
    f: impl Fn(&Event) -> bool,
) -> Vec<Event> {
    let fut = async {
        let mut seen = Vec::new();
        while let Some(ev) = rx.recv().await {
            let done = f(&ev);
            seen.push(ev);
            if done {
                return seen;
            }
        }
        panic!("kanał zamknięty, brak: {what}");
    };
    tokio::time::timeout(WAIT, fut)
        .await
        .unwrap_or_else(|_| panic!("brak zdarzenia: {what}"))
}

#[tokio::test]
async fn own_jid_on_roster_gets_authorized() {
    let server = server().await;
    let (jan, mut jan_rx) = login(&server, "jan", "tajne").await;
    wait_for(&mut jan_rx, "Roster", |e| matches!(e, Event::Roster(_))).await;
    let mut cfg = config(&server, "jan", "tajne");
    cfg.resource = "Telefon".into();
    let (_phone, mut phone_rx) = spawn(cfg).unwrap();
    wait_for(&mut phone_rx, "Online", |e| {
        matches!(e, Event::Online { .. })
    })
    .await;

    // Dodanie własnego JID: prośba wraca do wszystkich połączeń konta i jest przyjmowana bez
    // pytania – na liście obu połączeń subskrypcja obustronna, bez czekającej prośby.
    jan.send(Command::AddContact {
        jid: "jan@hejka.test".into(),
        name: Some("Ja".into()),
        groups: vec![],
    });
    let authorized = |e: &Event| {
        matches!(e, Event::RosterChanged { jid, contact: Some(c) }
            if jid == "jan@hejka.test" && c.subscription == Subscription::Both && !c.pending_out)
    };
    let not_asked = |seen: &[Event]| {
        assert!(
            !seen
                .iter()
                .any(|e| matches!(e, Event::AuthorizationRequest { .. } | Event::Error(_))),
            "{seen:?}"
        );
    };
    not_asked(&collect_until(&mut jan_rx, "własny JID autoryzowany", authorized).await);
    not_asked(
        &collect_until(
            &mut phone_rx,
            "własny JID autoryzowany (telefon)",
            authorized,
        )
        .await,
    );

    // Ponowna prośba: serwer odpowiada sam (zgoda już jest), bez błędu i bez pytania.
    jan.send(Command::RequestAuthorization {
        jid: "jan@hejka.test".into(),
    });
    jan.send(Command::SetPresence {
        availability: Availability::Away,
        status: "zaraz wracam".into(),
    });

    // Obecność własnych połączeń dalej działa: bieżące tylko jako kontakt, drugie także jako
    // „inne połączenie”.
    let seen = collect_until(
        &mut jan_rx,
        "Presence jan/Test",
        |e| matches!(e, Event::Presence { jid, resource, availability: Availability::Away, .. } if jid == "jan@hejka.test" && resource == "Test"),
    )
    .await;
    not_asked(&seen);
    assert!(
        !seen
            .iter()
            .any(|e| matches!(e, Event::OwnResource { resource, .. } if resource == "Test")),
        "{seen:?}"
    );
    wait_for(
        &mut phone_rx,
        "OwnResource Test zaraz wracam",
        |e| matches!(e, Event::OwnResource { resource, availability: Availability::Away, .. } if resource == "Test"),
    )
    .await;
}

#[tokio::test]
async fn carbons_copy_messages_between_own_connections() {
    let server = server().await;
    let (_jan, mut jan_rx) = login(&server, "jan", "tajne").await;
    wait_for(&mut jan_rx, "Roster", |e| matches!(e, Event::Roster(_))).await;
    let mut cfg = config(&server, "jan", "tajne");
    cfg.resource = "Telefon".into();
    let (phone, mut phone_rx) = spawn(cfg).unwrap();
    wait_for(&mut phone_rx, "Roster", |e| matches!(e, Event::Roster(_))).await;
    let (ola, mut ola_rx) = login(&server, "ola", "haslo").await;
    wait_for(&mut ola_rx, "Roster", |e| matches!(e, Event::Roster(_))).await;
    // Włączenie kopii idzie zaraz po prośbie o listę – dajmy serwerowi chwilę.
    tokio::time::sleep(Duration::from_millis(300)).await;

    // Wysłana z telefonu – kopia na komputerze jako wysłana.
    phone.send(Command::SendMessage {
        to: "ola@hejka.test".into(),
        body: "z telefonu".into(),
        id: None,
    });
    let ev = wait_for(&mut jan_rx, "MessageSent", |e| {
        matches!(e, Event::MessageSent { .. })
    })
    .await;
    let Event::MessageSent { to, body, .. } = ev else {
        unreachable!()
    };
    assert_eq!(
        (to.as_str(), body.as_str()),
        ("ola@hejka.test", "z telefonu")
    );
    wait_for(
        &mut ola_rx,
        "Message",
        |e| matches!(e, Event::Message { body, .. } if body == "z telefonu"),
    )
    .await;

    // Odebrana przez telefon – kopia na komputerze jako przychodząca od Oli.
    ola.send(Command::SendMessage {
        to: "jan@hejka.test/Telefon".into(),
        body: "do telefonu".into(),
        id: None,
    });
    let ev = wait_for(&mut jan_rx, "Message (kopia)", |e| {
        matches!(e, Event::Message { .. })
    })
    .await;
    assert!(
        matches!(&ev, Event::Message { from, body, .. }
            if from == "ola@hejka.test" && body == "do telefonu"),
        "{ev:?}"
    );

    // Podszyta kopia (od kontaktu, nie od własnego konta) – pomijana w całości.
    let spoof: Element = "<message xmlns='jabber:client' from='ola@hejka.test/Dom' type='chat'>\
         <sent xmlns='urn:xmpp:carbons:2'><forwarded xmlns='urn:xmpp:forward:0'>\
         <message xmlns='jabber:client' from='jan@hejka.test/Inny' to='ewa@hejka.test' type='chat'>\
         <body>podróbka</body></message></forwarded></sent></message>"
        .parse()
        .unwrap();
    server.inject("jan", spoof);
    let check: Element = "<message xmlns='jabber:client' from='ola@hejka.test/Dom' type='chat'>\
         <body>kontrola</body></message>"
        .parse()
        .unwrap();
    server.inject("jan", check);
    let ev = wait_for(&mut jan_rx, "kontrola", |e| {
        matches!(e, Event::MessageSent { .. })
            || matches!(e, Event::Message { body, .. } if body == "podróbka" || body == "kontrola")
    })
    .await;
    assert!(
        matches!(&ev, Event::Message { body, .. } if body == "kontrola"),
        "{ev:?}"
    );
}

#[tokio::test]
async fn directed_presence_reaches_one_contact() {
    let server = server().await;
    let (_jan, mut jan_rx) = login(&server, "jan", "tajne").await;
    let (ola, _ola_rx) = login(&server, "ola", "haslo").await;
    ola.send(Command::DirectedPresence {
        to: "jan@hejka.test".into(),
        availability: Availability::Busy,
        status: "Tylko dla Jana\u{7}".into(),
    });
    let ev = wait_for(&mut jan_rx, "stan kierowany", |e| {
        matches!(
            e,
            Event::Presence {
                availability: Availability::Busy,
                ..
            }
        )
    })
    .await;
    assert_eq!(
        ev,
        Event::Presence {
            jid: "ola@hejka.test".into(),
            resource: "Test".into(),
            availability: Availability::Busy,
            status: "Tylko dla Jana".into(),
            priority: 0,
        }
    );
    ola.send(Command::DirectedPresence {
        to: "jan@hejka.test".into(),
        availability: Availability::Unavailable,
        status: String::new(),
    });
    wait_for(&mut jan_rx, "rozłączony dla Jana", |e| {
        matches!(
            e,
            Event::Presence {
                availability: Availability::Unavailable,
                ..
            }
        )
    })
    .await;
}

#[tokio::test]
async fn attention_is_sent_and_received() {
    let server = server().await;
    let (_jan, mut jan_rx) = login(&server, "jan", "tajne").await;
    let (ola, _ola_rx) = login(&server, "ola", "haslo").await;
    ola.send(Command::SendAttention {
        to: "jan@hejka.test".into(),
    });
    let ev = wait_for(&mut jan_rx, "Attention", |e| {
        matches!(e, Event::Attention { .. })
    })
    .await;
    assert_eq!(
        ev,
        Event::Attention {
            from: "ola@hejka.test".into()
        }
    );
    // Prośba w nagłówku (`headline`, jak w XEP-0224) – sama prośba, treść nagłówka nie jest wiadomością.
    let msg: Element = "<message xmlns='jabber:client' from='ola@hejka.test/Dom' type='headline'>\
         <attention xmlns='urn:xmpp:attention:0'/><body>hej</body></message>"
        .parse()
        .unwrap();
    server.inject("jan", msg);
    wait_for(&mut jan_rx, "Attention (headline)", |e| {
        matches!(e, Event::Attention { .. })
    })
    .await;
    let check: Element = "<message xmlns='jabber:client' from='ola@hejka.test/Dom' type='chat'>\
         <body>kontrola</body></message>"
        .parse()
        .unwrap();
    server.inject("jan", check);
    let ev = wait_for(&mut jan_rx, "Message", |e| {
        matches!(e, Event::Message { .. })
    })
    .await;
    assert!(
        matches!(&ev, Event::Message { body, .. } if body == "kontrola"),
        "{ev:?}"
    );
}

#[tokio::test]
async fn delayed_messages_keep_sent_time_and_entity_time_is_answered() {
    let server = server().await;
    let (jan, mut jan_rx) = login(&server, "jan", "tajne").await;
    let (_ola, mut ola_rx) = login(&server, "ola", "haslo").await;
    wait_for(&mut ola_rx, "Roster", |e| matches!(e, Event::Roster(_))).await;

    // Wiadomość z opóźnieniem (XEP-0203): czas wysłania z `delay`.
    let delayed = |stamp: &str, body: &str| -> Element {
        format!(
            "<message xmlns='jabber:client' from='ola@hejka.test/Dom' type='chat'><body>{body}</body>\
             <delay xmlns='urn:xmpp:delay' from='hejka.test' stamp='{stamp}'/></message>"
        )
        .parse()
        .unwrap()
    };
    let stamp = chrono::Utc::now() - chrono::Duration::hours(3);
    server.inject(
        "jan",
        delayed(&stamp.format("%Y-%m-%dT%H:%M:%SZ").to_string(), "stara"),
    );
    let ev = wait_for(&mut jan_rx, "stara", |e| matches!(e, Event::Message { .. })).await;
    assert!(
        matches!(ev, Event::Message { sent: Some(t), ref body, .. } if t == stamp.timestamp() && body == "stara"),
        "{ev:?}"
    );
    // Znacznik z przyszłości – pomijany (czas odbioru).
    server.inject("jan", delayed("2999-01-01T00:00:00Z", "z przyszłości"));
    let ev = wait_for(&mut jan_rx, "z przyszłości", |e| {
        matches!(e, Event::Message { .. })
    })
    .await;
    assert!(matches!(ev, Event::Message { sent: None, .. }), "{ev:?}");

    // Czas u kontaktu (XEP-0202): odpowiada połączony klient.
    jan.send(Command::Query {
        query: hejka_xmpp::Query::Time,
        jid: "ola@hejka.test/Test".into(),
        node: None,
    });
    let ev = wait_for(&mut jan_rx, "EntityTime", |e| {
        matches!(e, Event::EntityTime { .. } | Event::QueryFailed { .. })
    })
    .await;
    let Event::EntityTime { jid, utc, offset } = ev else {
        panic!("{ev:?}")
    };
    assert_eq!(jid, "ola@hejka.test/Test");
    assert!((utc - chrono::Utc::now().timestamp()).abs() < 60);
    assert!(offset.abs() <= 14 * 3600);
}

#[tokio::test]
async fn delivery_receipts_only_for_contacts() {
    let server = server().await;
    let (jan, mut jan_rx) = login(&server, "jan", "tajne").await;
    wait_for(&mut jan_rx, "Roster", |e| matches!(e, Event::Roster(_))).await;
    let (_ola, mut ola_rx) = login(&server, "ola", "haslo").await;
    wait_for(&mut ola_rx, "Roster", |e| matches!(e, Event::Roster(_))).await;

    // Wiadomość z prośbą o potwierdzenie – Ola (kontakt) potwierdza.
    jan.send(Command::SendMessage {
        to: "ola@hejka.test".into(),
        body: "potwierdź".into(),
        id: Some("m-1".into()),
    });
    let ev = wait_for(&mut jan_rx, "Delivered", |e| {
        matches!(e, Event::Delivered { .. })
    })
    .await;
    assert_eq!(
        ev,
        Event::Delivered {
            from: "ola@hejka.test".into(),
            id: "m-1".into()
        }
    );

    // Obcy prosi o potwierdzenie – bez odpowiedzi (potwierdzenie zdradza obecność).
    jan.send(Command::SetConsole(true));
    let ask = |from: &str, id: &str| -> Element {
        format!(
            "<message xmlns='jabber:client' from='{from}' id='{id}' type='chat'><body>?</body>\
             <request xmlns='urn:xmpp:receipts'/></message>"
        )
        .parse()
        .unwrap()
    };
    server.inject("jan", ask("obcy@obcy.test/X", "r-obcy"));
    server.inject("jan", ask("ola@hejka.test/Dom", "r-ola"));
    let ev = wait_for(
        &mut jan_rx,
        "potwierdzenie wysłane",
        |e| matches!(e, Event::Xml { incoming: false, xml } if xml.contains("urn:xmpp:receipts")),
    )
    .await;
    let Event::Xml { xml, .. } = ev else {
        unreachable!()
    };
    assert!(xml.contains("r-ola") && !xml.contains("r-obcy"), "{xml}");

    // Nieprawidłowy identyfikator od aplikacji – wiadomość idzie bez prośby.
    jan.send(Command::SendMessage {
        to: "ola@hejka.test".into(),
        body: "bez".into(),
        id: Some("zły id!".into()),
    });
    let ev = wait_for(
        &mut jan_rx,
        "wysłana bez prośby",
        |e| matches!(e, Event::Xml { incoming: false, xml } if xml.contains("bez")),
    )
    .await;
    assert!(matches!(ev, Event::Xml { ref xml, .. } if !xml.contains("urn:xmpp:receipts")));
}

/// Czeka, aż warunek na serwerze testowym będzie spełniony.
async fn until(what: &str, f: impl Fn() -> bool) {
    let fut = async {
        while !f() {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    };
    tokio::time::timeout(WAIT, fut)
        .await
        .unwrap_or_else(|_| panic!("brak: {what}"));
}

fn message(to: &str, body: &str, id: &str) -> Command {
    Command::SendMessage {
        to: to.into(),
        body: body.into(),
        id: Some(id.into()),
    }
}

#[tokio::test]
async fn stream_management_resumes_session_with_queued_messages() {
    let server = server().await;
    let (jan, mut jan_rx) = login(&server, "jan", "tajne").await;
    let (ola, mut ola_rx) = login(&server, "ola", "haslo").await;
    wait_for(
        &mut jan_rx,
        "stan Oli",
        |e| matches!(e, Event::Presence { jid, .. } if jid == "ola@hejka.test"),
    )
    .await;

    // Sieć Jana znika – sesja czeka na wznowienie; okno nie traci listy.
    assert_eq!(server.cut("jan", true), 1);
    wait_for(&mut jan_rx, "Suspended", |e| *e == Event::Suspended).await;
    // W tym czasie Ola pisze, a Jan wysyła z kolejki.
    ola.send(message("jan@hejka.test", "Jesteś?", "o1"));
    jan.send(message("ola@hejka.test", "Wracam", "j1"));
    let Event::Resumed { jid } = wait_for(&mut jan_rx, "Resumed", |e| {
        matches!(
            e,
            Event::Resumed { .. } | Event::Online { .. } | Event::Roster(_)
        )
    })
    .await
    else {
        panic!("sesja nie została wznowiona");
    };
    assert_eq!(jid, "jan@hejka.test/Test");
    wait_for(
        &mut jan_rx,
        "wiadomość z kolejki serwera",
        |e| matches!(e, Event::Message { body, .. } if body == "Jesteś?"),
    )
    .await;
    wait_for(
        &mut ola_rx,
        "wiadomość z kolejki klienta",
        |e| matches!(e, Event::Message { body, .. } if body == "Wracam"),
    )
    .await;
    // Wznowiona sesja to ta sama sesja na serwerze.
    assert_eq!(server.sessions_of("jan"), 1);
}

#[tokio::test]
async fn silent_link_is_detected_and_unacked_messages_are_resent() {
    let server = server().await;
    let mut cfg = config(&server, "jan", "tajne");
    cfg.network.keepalive = Some(Duration::from_secs(1));
    let (jan, mut jan_rx) = spawn(cfg).unwrap();
    wait_for(&mut jan_rx, "Online", |e| matches!(e, Event::Online { .. })).await;
    wait_for(&mut jan_rx, "Roster", |e| matches!(e, Event::Roster(_))).await;
    let (_ola, mut ola_rx) = login(&server, "ola", "haslo").await;

    // Łącze milknie (np. telefon zmienił sieć): wiadomość nie dochodzi, ping zostaje bez odpowiedzi.
    assert_eq!(server.freeze("jan"), 1);
    jan.send(message("ola@hejka.test", "Nie zginę", "j7"));
    wait_for(&mut jan_rx, "zerwanie wykryte", |e| *e == Event::Suspended).await;
    // Serwer zakończył milczącą sesję – wznowienie się nie udaje, nowa sesja wysyła wiadomość
    // jeszcze raz.
    wait_for(&mut jan_rx, "nowa sesja", |e| {
        matches!(e, Event::Online { .. })
    })
    .await;
    wait_for(
        &mut ola_rx,
        "wiadomość wysłana ponownie",
        |e| matches!(e, Event::Message { body, .. } if body == "Nie zginę"),
    )
    .await;
}

#[tokio::test]
async fn client_state_indication_follows_background() {
    let server = server().await;
    let (jan, mut jan_rx) = login(&server, "jan", "tajne").await;
    wait_for(&mut jan_rx, "Roster", |e| matches!(e, Event::Roster(_))).await;
    assert_eq!(server.inactive("jan"), [false]);
    jan.send(Command::SetInactive(true));
    until("CSI w tle", || server.inactive("jan") == [true]).await;
    jan.send(Command::SetInactive(false));
    until("CSI na wierzchu", || server.inactive("jan") == [false]).await;
    // Stan „w tle” przetrwa nowe połączenie (serwer go nie pamięta).
    jan.send(Command::SetInactive(true));
    until("CSI w tle", || server.inactive("jan") == [true]).await;
    server.cut("jan", false);
    wait_for(&mut jan_rx, "nowa sesja", |e| {
        matches!(e, Event::Online { .. })
    })
    .await;
    until("CSI po ponownym połączeniu", || {
        server.inactive("jan") == [true]
    })
    .await;
}

#[tokio::test]
async fn resource_conflict_stops_reconnecting() {
    let server = server().await;
    server.set_replace_resource(true);
    let (_first, mut first_rx) = login(&server, "jan", "tajne").await;
    // Drugi program z tym samym zasobem wyrzuca pierwszy; pierwszy nie łączy się od nowa.
    let (_second, mut second_rx) = login(&server, "jan", "tajne").await;
    let Event::ResourceConflict { reason } = wait_for(&mut first_rx, "konflikt", |e| {
        matches!(e, Event::ResourceConflict { .. })
    })
    .await
    else {
        unreachable!()
    };
    assert_eq!(reason, "Replaced by new connection");
    wait_for(&mut first_rx, "Closed", |e| *e == Event::Closed).await;
    // Drugi zostaje w sieci.
    tokio::time::sleep(Duration::from_millis(1500)).await;
    while let Ok(ev) = second_rx.try_recv() {
        assert!(
            !matches!(ev, Event::Connecting | Event::Suspended | Event::Closed),
            "{ev:?}"
        );
    }
    assert_eq!(server.sessions_of("jan"), 1);
}

#[tokio::test]
async fn server_archive_fills_gaps_by_stable_ids() {
    let server = server().await;
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64;
    // Z innego urządzenia, gdy program był wyłączony – i stara wiadomość spoza 14 dni.
    server.archive(
        "jan",
        "jan@hejka.test/Telefon",
        "ola@hejka.test",
        "z telefonu",
        now - 60,
    );
    server.archive(
        "jan",
        "ola@hejka.test/Dom",
        "jan@hejka.test",
        "stara",
        now - 30 * 86_400,
    );
    let (jan, mut jan_rx) = login(&server, "jan", "tajne").await;
    let (ola, _ola_rx) = login(&server, "ola", "haslo").await;
    ola.send(message("jan@hejka.test", "na żywo", "o1"));
    let Event::Message { ids: live, .. } = wait_for(
        &mut jan_rx,
        "na żywo",
        |e| matches!(e, Event::Message { body, .. } if body == "na żywo"),
    )
    .await
    else {
        unreachable!()
    };
    assert_eq!(live.mid, "o1");

    jan.send(Command::SyncArchive { after: None });
    let mut got = Vec::new();
    let last = loop {
        match wait_for(&mut jan_rx, "archiwum", |e| {
            matches!(
                e,
                Event::ArchivedMessage { .. } | Event::ArchiveSynced { .. }
            )
        })
        .await
        {
            Event::ArchivedMessage {
                peer,
                incoming,
                body,
                ids,
                ..
            } => got.push((peer, incoming, body, ids)),
            Event::ArchiveSynced { last, ok } => {
                assert!(ok);
                break last;
            }
            _ => unreachable!(),
        }
    };
    assert_eq!(got.len(), 2, "{got:?}");
    assert_eq!(
        (got[0].0.as_str(), got[0].1, got[0].2.as_str()),
        ("ola@hejka.test", false, "z telefonu")
    );
    // Ta sama wiadomość co na żywo – ten sam identyfikator serwera i nadawcy.
    assert_eq!((got[1].1, &got[1].3), (true, &live));
    assert_eq!(last.as_deref(), Some(live.sid.as_str()));

    // Od zapamiętanego punktu – nic nowego; nieznany punkt – od daty.
    jan.send(Command::SyncArchive {
        after: last.clone(),
    });
    let ev = wait_for(&mut jan_rx, "koniec", |e| {
        matches!(
            e,
            Event::ArchivedMessage { .. } | Event::ArchiveSynced { .. }
        )
    })
    .await;
    assert_eq!(ev, Event::ArchiveSynced { last, ok: true });
    jan.send(Command::SyncArchive {
        after: Some("nieznany".into()),
    });
    wait_for(
        &mut jan_rx,
        "od daty",
        |e| matches!(e, Event::ArchivedMessage { body, .. } if body == "z telefonu"),
    )
    .await;
}

#[tokio::test]
async fn server_archive_is_paged_and_foreign_results_are_ignored() {
    let server = server().await;
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64;
    for i in 0..150 {
        server.archive(
            "jan",
            "ola@hejka.test/Dom",
            "jan@hejka.test",
            &format!("w{i}"),
            now - 3600 + i,
        );
    }
    let (jan, mut jan_rx) = login(&server, "jan", "tajne").await;
    // Podszyty „wynik archiwum” od obcego – pomijany.
    let fake: Element = "<message xmlns='jabber:client' from='ola@hejka.test/Dom'>\
        <result xmlns='urn:xmpp:mam:2' queryid='hk1' id='x'><forwarded xmlns='urn:xmpp:forward:0'>\
        <message xmlns='jabber:client' type='chat' from='ola@hejka.test' to='jan@hejka.test'>\
        <body>podróbka</body></message></forwarded></result></message>"
        .parse()
        .unwrap();
    jan.send(Command::SyncArchive { after: None });
    server.inject("jan", fake);
    let mut n = 0;
    loop {
        match wait_for(&mut jan_rx, "archiwum", |e| {
            matches!(
                e,
                Event::ArchivedMessage { .. } | Event::ArchiveSynced { .. }
            )
        })
        .await
        {
            Event::ArchivedMessage { body, .. } => {
                assert_ne!(body, "podróbka");
                n += 1;
            }
            Event::ArchiveSynced { .. } => break,
            _ => unreachable!(),
        }
    }
    assert_eq!(n, 150);
}

fn bookmark(room: &str, name: &str, nick: &str, autojoin: bool) -> Bookmark {
    Bookmark {
        room: room.into(),
        name: name.into(),
        nick: nick.into(),
        autojoin,
    }
}

async fn bookmarks(rx: &mut UnboundedReceiver<Event>, what: &str) -> Vec<Bookmark> {
    match wait_for(rx, what, |e| matches!(e, Event::Bookmarks { .. })).await {
        Event::Bookmarks { rooms } => rooms,
        _ => unreachable!(),
    }
}

#[tokio::test]
async fn room_bookmarks_sync_between_devices() {
    let server = server().await;
    // Zapisana wcześniej na telefonie – przychodzi po zalogowaniu.
    server.add_bookmark("jan", "kawa@muc.hejka.test", "Kawa", true);
    let (jan, mut rx) = login(&server, "jan", "tajne").await;
    let got = bookmarks(&mut rx, "zakładki po zalogowaniu").await;
    assert_eq!(got, [bookmark("kawa@muc.hejka.test", "Kawa", "", true)]);

    // Zapis z programu: serwer potwierdza powiadomieniem z pełną listą.
    jan.send(Command::SetBookmark(bookmark(
        "Herbata@MUC.hejka.test",
        " Herbata ",
        "Janek",
        false,
    )));
    let got = bookmarks(&mut rx, "po zapisie").await;
    assert_eq!(got.len(), 2);
    assert!(got.contains(&bookmark(
        "herbata@muc.hejka.test",
        "Herbata",
        "Janek",
        false
    )));
    // Błędne wpisy nie trafiają na serwer.
    jan.send(Command::SetBookmark(bookmark("bez-malpy", "", "", true)));
    jan.send(Command::SetBookmark(bookmark(
        "x@muc.hejka.test",
        "",
        "\u{0}\u{1}",
        true,
    )));

    // Zmiana z innego urządzenia.
    server.add_bookmark("jan", "sok@muc.hejka.test", "Sok", false);
    let got = bookmarks(&mut rx, "z innego urządzenia").await;
    assert_eq!(got.len(), 3);

    jan.send(Command::RemoveBookmark {
        room: "kawa@muc.hejka.test".into(),
    });
    let got = bookmarks(&mut rx, "po usunięciu").await;
    assert_eq!(got.len(), 2);
    assert!(!got.iter().any(|b| b.room == "kawa@muc.hejka.test"));
    let mut rooms = server.bookmarks("jan");
    rooms.sort();
    assert_eq!(rooms, ["herbata@muc.hejka.test", "sok@muc.hejka.test"]);
}

#[tokio::test]
async fn room_bookmarks_fall_back_to_private_storage() {
    let server = server().await;
    server.disable_bookmarks2();
    let (jan, mut rx) = login(&server, "jan", "tajne").await;
    assert!(bookmarks(&mut rx, "pusta lista").await.is_empty());
    jan.send(Command::SetBookmark(bookmark(
        "kawa@muc.hejka.test",
        "Kawa",
        "",
        true,
    )));
    let got = bookmarks(&mut rx, "po zapisie").await;
    assert_eq!(got, [bookmark("kawa@muc.hejka.test", "Kawa", "", true)]);
    until("zapis w schowku", || {
        server.bookmarks("jan") == ["kawa@muc.hejka.test"]
    })
    .await;
    // Następne połączenie czyta zakładki ze schowku.
    jan.send(Command::Disconnect);
    wait_for(&mut rx, "rozłączenie", |e| *e == Event::Closed).await;
    let (_jan, mut rx) = login(&server, "jan", "tajne").await;
    let got = bookmarks(&mut rx, "po ponownym zalogowaniu").await;
    assert_eq!(got, [bookmark("kawa@muc.hejka.test", "Kawa", "", true)]);
}

fn send_extra(to: &str, id: Option<&str>, kind: Outgoing) -> Command {
    Command::SendExtra {
        to: to.into(),
        id: id.map(Into::into),
        kind,
    }
}

#[tokio::test]
async fn modern_message_extensions_when_enabled() {
    let server = server().await;
    let all = Extras {
        markers: true,
        corrections: true,
        replies: true,
        reactions: true,
        retraction: true,
    };
    let (jan, mut jan_rx) = login(&server, "jan", "tajne").await;
    let (ola, mut ola_rx) = login(&server, "ola", "haslo").await;
    jan.send(Command::SetExtras(all));
    ola.send(Command::SetExtras(all));
    ola.send(message("jan@hejka.test", "pierwsza", "m1"));
    let Event::Message { extra, .. } = wait_for(
        &mut jan_rx,
        "pierwsza",
        |e| matches!(e, Event::Message { body, .. } if body == "pierwsza"),
    )
    .await
    else {
        unreachable!()
    };
    assert!(
        extra.markable,
        "z włączonymi znacznikami wiadomość prosi o „przeczytane”"
    );

    jan.send(extra_cmd_displayed());
    let ev = wait_for(&mut ola_rx, "przeczytane", |e| {
        matches!(e, Event::Displayed { .. })
    })
    .await;
    assert_eq!(
        ev,
        Event::Displayed {
            from: "jan@hejka.test".into(),
            id: "m1".into()
        }
    );

    ola.send(send_extra(
        "jan@hejka.test",
        Some("m2"),
        Outgoing::Correction {
            body: "pierwsza!".into(),
            replaces: "m1".into(),
        },
    ));
    let ev = wait_for(&mut jan_rx, "poprawka", |e| {
        matches!(e, Event::Corrected { .. })
    })
    .await;
    assert_eq!(
        ev,
        Event::Corrected {
            peer: "ola@hejka.test".into(),
            incoming: true,
            replaces: "m1".into(),
            body: "pierwsza!".into()
        }
    );

    jan.send(send_extra(
        "ola@hejka.test",
        Some("j1"),
        Outgoing::Reply {
            body: "też tak myślę".into(),
            reply_to: "m1".into(),
            quote: "pierwsza!".into(),
        },
    ));
    let Event::Message { body, extra, .. } = wait_for(&mut ola_rx, "odpowiedź", |e| {
        matches!(e, Event::Message { .. })
    })
    .await
    else {
        unreachable!()
    };
    assert_eq!(
        (body.as_str(), extra.reply_to.as_str()),
        ("też tak myślę", "m1")
    );

    jan.send(send_extra(
        "ola@hejka.test",
        None,
        Outgoing::Reactions {
            target: "m1".into(),
            reactions: vec!["👍".into(), "👍".into()],
        },
    ));
    let ev = wait_for(&mut ola_rx, "reakcja", |e| {
        matches!(e, Event::Reacted { .. })
    })
    .await;
    assert_eq!(
        ev,
        Event::Reacted {
            peer: "jan@hejka.test".into(),
            incoming: true,
            id: "m1".into(),
            reactions: vec!["👍".into()]
        }
    );

    ola.send(send_extra(
        "jan@hejka.test",
        Some("m3"),
        Outgoing::Retraction {
            target: "m1".into(),
        },
    ));
    let ev = wait_for(&mut jan_rx, "wycofanie", |e| {
        matches!(e, Event::Retracted { .. })
    })
    .await;
    assert_eq!(
        ev,
        Event::Retracted {
            peer: "ola@hejka.test".into(),
            incoming: true,
            id: "m1".into()
        }
    );
}

fn extra_cmd_displayed() -> Command {
    send_extra(
        "ola@hejka.test",
        None,
        Outgoing::Displayed {
            target: "m1".into(),
        },
    )
}

#[tokio::test]
async fn modern_messages_fall_back_to_plain_text_when_disabled() {
    let server = server().await;
    let (_jan, mut jan_rx) = login(&server, "jan", "tajne").await;
    let (ola, _ola_rx) = login(&server, "ola", "haslo").await;
    // Nadawca ma włączone, odbiorca – nie (domyślnie, jak we wzorze).
    ola.send(Command::SetExtras(Extras {
        corrections: true,
        retraction: true,
        ..Default::default()
    }));
    ola.send(send_extra(
        "jan@hejka.test",
        Some("m2"),
        Outgoing::Correction {
            body: "poprawione".into(),
            replaces: "m1".into(),
        },
    ));
    wait_for(
        &mut jan_rx,
        "poprawka jako wiadomość",
        |e| matches!(e, Event::Message { body, .. } if body == "poprawione"),
    )
    .await;
    ola.send(send_extra(
        "jan@hejka.test",
        Some("m3"),
        Outgoing::Retraction {
            target: "m1".into(),
        },
    ));
    wait_for(
        &mut jan_rx,
        "treść zastępcza wycofania",
        |e| matches!(e, Event::Message { body, .. } if body.starts_with("Nadawca wycofał")),
    )
    .await;
    // Wysyłka wyłączonego rozszerzenia nic nie robi.
    ola.send(send_extra(
        "jan@hejka.test",
        None,
        Outgoing::Reactions {
            target: "m1".into(),
            reactions: vec!["👍".into()],
        },
    ));
    ola.send(message("jan@hejka.test", "koniec", "m4"));
    let ev = wait_for(&mut jan_rx, "koniec", |e| {
        matches!(e, Event::Message { .. } | Event::Reacted { .. })
    })
    .await;
    assert!(matches!(ev, Event::Message { body, .. } if body == "koniec"));
}

#[tokio::test]
async fn roster_versioning_sends_only_changes() {
    let server = server().await;
    let (jan, mut rx) = login(&server, "jan", "tajne").await;
    let Event::RosterCache(cache) = wait_for(&mut rx, "wersja listy", |e| {
        matches!(e, Event::RosterCache(_))
    })
    .await
    else {
        unreachable!()
    };
    assert_eq!(
        (cache.account.as_str(), cache.contacts.len()),
        ("jan@hejka.test", 1)
    );
    assert_eq!(server.roster_full_sends(), 1);
    jan.send(Command::Disconnect);
    wait_for(&mut rx, "rozłączenie", |e| *e == Event::Closed).await;

    // Ponowne połączenie z zapamiętaną listą: serwer odpowiada „bez zmian”, lista – z pamięci.
    let mut cfg = config(&server, "jan", "tajne");
    cfg.roster = Some(cache.clone());
    let (jan, mut rx) = spawn(cfg).unwrap();
    let Event::Roster(list) = wait_for(&mut rx, "lista", |e| matches!(e, Event::Roster(_))).await
    else {
        unreachable!()
    };
    assert_eq!(list, cache.contacts);
    assert_eq!(
        server.roster_full_sends(),
        1,
        "bez zmian – bez pełnej listy"
    );

    // Zmiana na serwerze przychodzi jako różnica z nową wersją.
    jan.send(Command::AddContact {
        jid: "ewa@hejka.test".into(),
        name: Some("Ewa".into()),
        groups: vec![],
    });
    let Event::RosterCache(next) = wait_for(&mut rx, "nowa wersja", |e| {
        matches!(e, Event::RosterCache(_))
    })
    .await
    else {
        unreachable!()
    };
    assert_ne!(next.ver, cache.ver);
    assert_eq!(next.contacts.len(), 2);

    // Lista innego konta nie jest używana – serwer przysyła całą.
    let mut cfg = config(&server, "ola", "haslo");
    cfg.roster = Some(next);
    let (_ola, mut rx) = spawn(cfg).unwrap();
    wait_for(&mut rx, "lista Oli", |e| matches!(e, Event::Roster(_))).await;
    assert_eq!(server.roster_full_sends(), 2);
}

#[tokio::test]
async fn nick_and_tune_from_presence_and_pep() {
    let server = server().await;
    let (_jan, mut rx) = login(&server, "jan", "tajne").await;
    wait_for(&mut rx, "Roster", |e| matches!(e, Event::Roster(_))).await;
    let inject = |xml: String| {
        server.inject("jan", xml.parse::<Element>().unwrap());
    };

    // Prośba o autoryzację z pseudonimem (XEP-0172 §4.2) – oczyszczonym.
    inject(
        "<presence xmlns='jabber:client' from='ola@hejka.test' type='subscribe'>\
         <nick xmlns='http://jabber.org/protocol/nick'>Ola\u{85}K</nick></presence>"
            .into(),
    );
    let ev = wait_for(&mut rx, "AuthorizationRequest", |e| {
        matches!(e, Event::AuthorizationRequest { .. })
    })
    .await;
    assert_eq!(
        ev,
        Event::AuthorizationRequest {
            from: "ola@hejka.test".into(),
            nick: Some("Ola K".into()),
        }
    );

    let pep = |from: &str, node: &str, item: &str| {
        format!(
            "<message xmlns='jabber:client' from='{from}'>\
             <event xmlns='http://jabber.org/protocol/pubsub#event'>\
             <items node='http://jabber.org/protocol/{node}'>{item}</items></event></message>"
        )
    };
    // Powiadomienie z pełnego adresu (nie PEP) – pominięte; kolejne przechodzi.
    inject(pep(
        "ewa@hejka.test/Dom",
        "nick",
        "<item><nick xmlns='http://jabber.org/protocol/nick'>Podróbka</nick></item>",
    ));
    inject(pep(
        "ewa@hejka.test",
        "nick",
        "<item><nick xmlns='http://jabber.org/protocol/nick'>Ewunia</nick></item>",
    ));
    let ev = wait_for(&mut rx, "Nick", |e| matches!(e, Event::Nick { .. })).await;
    assert_eq!(
        ev,
        Event::Nick {
            jid: "ewa@hejka.test".into(),
            nick: Some("Ewunia".into()),
        }
    );

    inject(pep(
        "ewa@hejka.test",
        "tune",
        "<item><tune xmlns='http://jabber.org/protocol/tune'>\
         <artist>Yes</artist><title>Roundabout</title><length>510</length></tune></item>",
    ));
    let ev = wait_for(&mut rx, "Tune", |e| matches!(e, Event::Tune { .. })).await;
    let Event::Tune { jid, tune: Some(t) } = ev else {
        panic!("{ev:?}")
    };
    assert_eq!(jid, "ewa@hejka.test");
    assert_eq!(
        (t.artist.as_str(), t.title.as_str(), t.length),
        ("Yes", "Roundabout", Some(510))
    );
    // Pusty utwór – koniec słuchania.
    inject(pep(
        "ewa@hejka.test",
        "tune",
        "<item><tune xmlns='http://jabber.org/protocol/tune'/></item>",
    ));
    let ev = wait_for(&mut rx, "Tune", |e| matches!(e, Event::Tune { .. })).await;
    assert_eq!(
        ev,
        Event::Tune {
            jid: "ewa@hejka.test".into(),
            tune: None,
        }
    );
}

#[tokio::test]
async fn own_tune_published_to_contacts() {
    let server = server().await;
    let (jan, mut jan_rx) = login(&server, "jan", "tajne").await;
    wait_for(&mut jan_rx, "Roster", |e| matches!(e, Event::Roster(_))).await;
    let (_ola, mut ola_rx) = login(&server, "ola", "haslo").await;
    wait_for(&mut ola_rx, "Roster", |e| matches!(e, Event::Roster(_))).await;
    jan.send(Command::PublishTune(Some(hejka_xmpp::Tune {
        artist: "Yes".into(),
        title: "Roundabout".into(),
        source: String::new(),
        length: Some(510),
        uri: "https://utwory.example/roundabout".into(),
    })));
    let ev = wait_for(&mut ola_rx, "Tune", |e| matches!(e, Event::Tune { .. })).await;
    let Event::Tune { jid, tune: Some(t) } = ev else {
        panic!("{ev:?}")
    };
    assert_eq!(jid, "jan@hejka.test");
    assert_eq!(
        (t.title.as_str(), t.length, t.uri.as_str()),
        ("Roundabout", Some(510), "https://utwory.example/roundabout")
    );
    // Koniec słuchania – pusty utwór.
    jan.send(Command::PublishTune(None));
    let ev = wait_for(&mut ola_rx, "Tune", |e| matches!(e, Event::Tune { .. })).await;
    assert_eq!(
        ev,
        Event::Tune {
            jid: "jan@hejka.test".into(),
            tune: None
        }
    );
}

#[tokio::test]
async fn plugin_extensions_iq_and_message_elements() {
    use hejka_xmpp::{XmlElement, XmlNode};
    const NS: &str = "urn:example:gra:1";
    let server = server().await;
    let (jan, mut jan_rx) = login(&server, "jan", "tajne").await;
    wait_for(&mut jan_rx, "Roster", |e| matches!(e, Event::Roster(_))).await;
    let (ola, mut ola_rx) = login(&server, "ola", "haslo").await;
    wait_for(&mut ola_rx, "Roster", |e| matches!(e, Event::Roster(_))).await;
    // Przestrzeń rdzenia sesja odrzuca nawet od aplikacji.
    for s in [&jan, &ola] {
        s.send(Command::SetPluginNamespaces(vec![
            NS.into(),
            "jabber:iq:roster".into(),
        ]));
    }
    let ruch = |pole: &str| XmlElement {
        name: "ruch".into(),
        ns: Some(NS.into()),
        attrs: [("pole".to_owned(), pole.to_owned())].into(),
        children: vec![XmlNode::Text("szach".into())],
    };

    // Zapytanie IQ wtyczki: do ola trafia jako Event::PluginIq, jej wtyczka odpowiada.
    jan.send(Command::PluginIq {
        request: 7,
        to: "ola@hejka.test/Test".into(),
        set: true,
        payload: ruch("e4"),
    });
    let ev = wait_for(&mut ola_rx, "PluginIq", |e| {
        matches!(e, Event::PluginIq { .. })
    })
    .await;
    let Event::PluginIq {
        key,
        from,
        set,
        payload,
    } = ev
    else {
        panic!("{ev:?}")
    };
    assert_eq!((from.as_str(), set), ("jan@hejka.test/Test", true));
    assert_eq!(payload, ruch("e4"));
    ola.send(Command::PluginIqReply {
        key,
        reply: Some(Some(ruch("e5"))),
    });
    let ev = wait_for(&mut jan_rx, "PluginIqResult", |e| {
        matches!(e, Event::PluginIqResult { .. })
    })
    .await;
    assert_eq!(
        ev,
        Event::PluginIqResult {
            request: 7,
            result: Ok(Some(ruch("e5")))
        }
    );

    // Bez odpowiedzi wtyczki (aplikacja odpowiada None) – błąd „service-unavailable”.
    jan.send(Command::PluginIq {
        request: 8,
        to: "ola@hejka.test/Test".into(),
        set: false,
        payload: ruch("a1"),
    });
    let Event::PluginIq { key, .. } = wait_for(&mut ola_rx, "PluginIq", |e| {
        matches!(e, Event::PluginIq { .. })
    })
    .await
    else {
        unreachable!()
    };
    ola.send(Command::PluginIqReply { key, reply: None });
    let ev = wait_for(&mut jan_rx, "PluginIqResult", |e| {
        matches!(e, Event::PluginIqResult { .. })
    })
    .await;
    assert_eq!(
        ev,
        Event::PluginIqResult {
            request: 8,
            result: Err("service-unavailable".into())
        }
    );

    // Element spoza przestrzeni wtyczki – odrzucony przed wysłaniem.
    let mut obcy = ruch("a2");
    obcy.ns = Some("urn:example:inna".into());
    jan.send(Command::PluginIq {
        request: 9,
        to: "ola@hejka.test/Test".into(),
        set: false,
        payload: obcy,
    });
    let ev = wait_for(&mut jan_rx, "PluginIqResult", |e| {
        matches!(e, Event::PluginIqResult { .. })
    })
    .await;
    assert_eq!(
        ev,
        Event::PluginIqResult {
            request: 9,
            result: Err("bad-request".into())
        }
    );

    // Element wtyczki w wiadomości.
    jan.send(Command::PluginMessage {
        to: "ola@hejka.test".into(),
        chat: true,
        body: String::new(),
        payload: ruch("d4"),
    });
    let ev = wait_for(&mut ola_rx, "PluginExtension", |e| {
        matches!(e, Event::PluginExtension { .. })
    })
    .await;
    assert_eq!(
        ev,
        Event::PluginExtension {
            from: "jan@hejka.test/Test".into(),
            presence: false,
            payload: ruch("d4")
        }
    );

    // Przestrzeń wtyczki w możliwościach klienta (disco#info).
    jan.send(Command::Query {
        query: hejka_xmpp::Query::DiscoInfo,
        jid: "ola@hejka.test/Test".into(),
        node: None,
    });
    let ev = wait_for(&mut jan_rx, "DiscoInfo", |e| {
        matches!(e, Event::DiscoInfo { .. } | Event::QueryFailed { .. })
    })
    .await;
    let Event::DiscoInfo { features, .. } = ev else {
        panic!("{ev:?}")
    };
    assert!(features.iter().any(|f| f == NS), "{features:?}");
    assert!(!features.iter().any(|f| f == "jabber:iq:roster"));
}

/// Kontakt z dwoma zasobami: priorytety obecności, rozmowa z jednym zasobem (pełny adres
/// w obie strony) i powrót do adresu bez zasobu po zamknięciu takiej rozmowy.
#[tokio::test]
async fn contact_resources_priority_and_resource_chat() {
    let server = server().await;
    let (jan, mut jan_rx) = login(&server, "jan", "tajne").await;
    let mut dom_cfg = config(&server, "ola", "haslo");
    dom_cfg.resource = "Dom".into();
    dom_cfg.priority = 5;
    let (dom, mut dom_rx) = spawn(dom_cfg).unwrap();
    let mut praca_cfg = config(&server, "ola", "haslo");
    praca_cfg.resource = "Praca".into();
    praca_cfg.priority = -1;
    let (praca, mut praca_rx) = spawn(praca_cfg).unwrap();
    for (res, prio) in [("Dom", 5), ("Praca", -1)] {
        let ev = wait_for(
            &mut jan_rx,
            res,
            |e| matches!(e, Event::Presence { resource, .. } if resource == res),
        )
        .await;
        assert!(
            matches!(ev, Event::Presence { priority, availability: Availability::Available, .. } if priority == prio),
            "{ev:?}"
        );
    }
    for rx in [&mut dom_rx, &mut praca_rx] {
        wait_for(
            rx,
            "obecność Jana",
            |e| matches!(e, Event::Presence { jid, .. } if jid == "jan@hejka.test"),
        )
        .await;
    }

    // Rozmowa z zasobem „Praca”: wysyłka na pełny adres dociera tylko do niego.
    jan.send(Command::ResourceChats(vec![
        "ola@hejka.test/Praca".into(),
        "bez-zasobu@hejka.test".into(),
        "zly adres/@".into(),
    ]));
    jan.send(Command::SendMessage {
        to: "ola@hejka.test/Praca".into(),
        body: "Do pracy".into(),
        id: None,
    });
    let ev = wait_for(&mut praca_rx, "wiadomość w Pracy", |e| {
        matches!(e, Event::Message { .. })
    })
    .await;
    assert!(matches!(ev, Event::Message { ref body, .. } if body == "Do pracy"));

    // Odpowiedź z „Praca” – pełny adres; z „Dom” (bez otwartej rozmowy) – adres bez zasobu.
    praca.send(Command::SendMessage {
        to: "jan@hejka.test".into(),
        body: "Z pracy".into(),
        id: None,
    });
    let ev = wait_for(
        &mut jan_rx,
        "Z pracy",
        |e| matches!(e, Event::Message { body, .. } if body == "Z pracy"),
    )
    .await;
    assert!(
        matches!(ev, Event::Message { ref from, ref resource, .. } if from == "ola@hejka.test/Praca" && resource == "Praca"),
        "{ev:?}"
    );
    dom.send(Command::SendMessage {
        to: "jan@hejka.test".into(),
        body: "Z domu".into(),
        id: None,
    });
    let ev = wait_for(
        &mut jan_rx,
        "Z domu",
        |e| matches!(e, Event::Message { body, .. } if body == "Z domu"),
    )
    .await;
    assert!(matches!(ev, Event::Message { ref from, .. } if from == "ola@hejka.test"));

    // Rozmowa zamknięta – wiadomości z „Praca” wracają do adresu bez zasobu.
    jan.send(Command::ResourceChats(Vec::new()));
    praca.send(Command::SendMessage {
        to: "jan@hejka.test".into(),
        body: "Znowu".into(),
        id: None,
    });
    let ev = wait_for(
        &mut jan_rx,
        "Znowu",
        |e| matches!(e, Event::Message { body, .. } if body == "Znowu"),
    )
    .await;
    assert!(matches!(ev, Event::Message { ref from, .. } if from == "ola@hejka.test"));
}

#[tokio::test]
async fn push_enable_notify_and_disable() {
    let server = server().await;
    let (jan, mut jan_rx) = login(&server, "jan", "tajne").await;
    let endpoint = format!("{}/up/jan-telefon", server.http_base());
    let target = hejka_xmpp::PushTarget {
        service: "push.hejka.test".into(),
        node: "wezel-1".into(),
        endpoint: endpoint.clone(),
    };
    // Zły adres z zewnątrz – odrzucony przed wysłaniem.
    jan.send(Command::SetPush(Some(hejka_xmpp::PushTarget {
        service: "push.hejka.test/zasob".into(),
        ..target.clone()
    })));
    wait_for(&mut jan_rx, "odrzucona bramka", |e| {
        matches!(e, Event::Push(hejka_xmpp::PushState::Unsupported(_)))
    })
    .await;
    jan.send(Command::SetPush(Some(target.clone())));
    wait_for(&mut jan_rx, "push włączony", |e| {
        *e == Event::Push(hejka_xmpp::PushState::Enabled)
    })
    .await;

    // Połączony Jan – bez powiadomień.
    let (ola, mut ola_rx) = login(&server, "ola", "haslo").await;
    ola.send(message("jan@hejka.test", "Jesteś?", "o1"));
    wait_for(&mut jan_rx, "wiadomość", |e| {
        matches!(e, Event::Message { .. })
    })
    .await;
    assert!(server.pushes("jan").is_empty());

    // Jan rozłączony – serwer budzi go przez bramkę i adres UnifiedPush.
    jan.send(Command::Disconnect);
    wait_for(&mut jan_rx, "Closed", |e| *e == Event::Closed).await;
    ola.send(message("jan@hejka.test", "Obudź się", "o2"));
    let woke = async {
        loop {
            if server
                .uploaded()
                .iter()
                .any(|(k, _)| k == "POST /up/jan-telefon")
            {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    };
    tokio::time::timeout(WAIT, woke)
        .await
        .expect("bramka nie wywołała adresu UnifiedPush");
    assert_eq!(server.pushes("jan"), vec!["wezel-1".to_owned()]);

    // Po ponownym połączeniu program włącza push sam; wyłączenie – koniec powiadomień.
    let (jan, mut jan_rx) = login(&server, "jan", "tajne").await;
    jan.send(Command::SetPush(Some(target)));
    wait_for(&mut jan_rx, "push włączony", |e| {
        *e == Event::Push(hejka_xmpp::PushState::Enabled)
    })
    .await;
    jan.send(Command::SetPush(None));
    wait_for(&mut jan_rx, "push wyłączony", |e| {
        *e == Event::Push(hejka_xmpp::PushState::Disabled)
    })
    .await;
    jan.send(Command::Disconnect);
    wait_for(&mut jan_rx, "Closed", |e| *e == Event::Closed).await;
    ola.send(message("jan@hejka.test", "Cisza", "o3"));
    wait_for(&mut ola_rx, "echo", |_| true).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(server.pushes("jan").len(), 1);
}

#[tokio::test]
async fn login_prefers_scram_and_falls_back_to_plain() {
    let server = server().await;
    let (jan, mut jan_rx) = login(&server, "jan", "tajne").await;
    assert_eq!(server.login_mechanisms("jan"), ["SCRAM-SHA-256"]);
    jan.send(Command::Disconnect);
    wait_for(&mut jan_rx, "Closed", |e| *e == Event::Closed).await;
    // Złe hasło przy SCRAM – odmowa, bez ponawiania.
    let (_h, mut rx) = spawn(config(&server, "jan", "zle")).unwrap();
    wait_for(&mut rx, "AuthFailed", |e| {
        matches!(e, Event::AuthFailed { .. })
    })
    .await;
    // Serwer z samym PLAIN – droga zapasowa.
    server.set_plain_only(true);
    let (_jan, _rx) = login(&server, "jan", "tajne").await;
    assert_eq!(server.login_mechanisms("jan"), ["SCRAM-SHA-256", "PLAIN"]);
}
