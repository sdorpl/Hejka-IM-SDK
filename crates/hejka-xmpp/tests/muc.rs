//! Pokoje rozmów z serwerem testowym: tworzenie i konfiguracja, wejście, wiadomości, temat,
//! historia, wiadomości prywatne, zaproszenia, przynależności, zakaz, zniszczenie, odmowy.

use std::time::Duration;

use hejka_core::account::Secret;
use hejka_core::room::{Affiliation, FieldKind, Role};
use hejka_xmpp::testserver::TestServer;
use hejka_xmpp::{Command, Config, Event, Handle, Security, Server, spawn};
use tokio::sync::mpsc::UnboundedReceiver;
use tokio_xmpp::minidom::Element;

const WAIT: Duration = Duration::from_secs(10);
const ROOM: &str = "kawiarnia@muc.hejka.test";

async fn server() -> TestServer {
    let s = TestServer::start("hejka.test").await.unwrap();
    s.add_user("jan", "tajne");
    s.add_user("ola", "haslo");
    s.add_room("ogolny", "Ogólny");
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

async fn login(server: &TestServer, local: &str, pw: &str) -> (Handle, UnboundedReceiver<Event>) {
    let (h, mut rx) = spawn(config(server, local, pw)).unwrap();
    wait_for(&mut rx, "Online", |e| matches!(e, Event::Online { .. })).await;
    wait_for(&mut rx, "Roster", |e| matches!(e, Event::Roster(_))).await;
    (h, rx)
}

fn join(h: &Handle, room: &str, nick: &str, password: Option<&str>) {
    h.send(Command::JoinRoom {
        room: room.into(),
        nick: nick.into(),
        password: password.map(|p| Secret::new(p.into()).unwrap()),
        history: true,
    });
}

#[tokio::test]
async fn create_configure_talk_and_destroy() {
    let server = server().await;
    let (jan, mut jan_rx) = login(&server, "jan", "tajne").await;
    let (ola, mut ola_rx) = login(&server, "ola", "haslo").await;

    // Nowy pokój: Jan jest właścicielem, pokój czeka na konfigurację.
    join(&jan, ROOM, "Jan", None);
    let ev = wait_for(&mut jan_rx, "RoomJoined", |e| {
        matches!(e, Event::RoomJoined { .. })
    })
    .await;
    assert_eq!(
        ev,
        Event::RoomJoined {
            room: ROOM.into(),
            nick: "Jan".into(),
            created: true
        }
    );
    let Event::Occupant { occupant, .. } = wait_for(&mut jan_rx, "Occupant", |e| {
        matches!(e, Event::Occupant { .. })
    })
    .await
    else {
        unreachable!()
    };
    assert_eq!(occupant.affiliation, Affiliation::Owner);
    assert_eq!(occupant.role, Role::Moderator);

    // Zablokowany pokój nie wpuszcza innych.
    join(&ola, ROOM, "Ola", None);
    wait_for(&mut ola_rx, "RoomError", |e| {
        matches!(e, Event::RoomError { .. })
    })
    .await;

    jan.send(Command::RequestRoomConfig { room: ROOM.into() });
    let Event::RoomConfig { form, .. } = wait_for(&mut jan_rx, "RoomConfig", |e| {
        matches!(e, Event::RoomConfig { .. })
    })
    .await
    else {
        unreachable!()
    };
    assert_eq!(form.title, "Konfiguracja pokoju");
    let secret = form
        .fields
        .iter()
        .find(|f| f.var == "muc#roomconfig_roomsecret")
        .unwrap();
    assert_eq!(secret.kind, FieldKind::TextPrivate);
    jan.send(Command::SubmitRoomConfig {
        room: ROOM.into(),
        answer: vec![
            ("muc#roomconfig_roomname".into(), vec!["Kawiarnia".into()]),
            ("muc#roomconfig_roomsecret".into(), vec!["kawa".into()]),
            ("nieznane".into(), vec!["x".into()]),
        ],
    });
    wait_for(&mut jan_rx, "RoomConfigSaved", |e| {
        matches!(e, Event::RoomConfigSaved { .. })
    })
    .await;

    // Hasło: bez – odmowa, z hasłem – wejście; Jan widzi Olę.
    join(&ola, ROOM, "Ola", None);
    let Event::RoomPasswordRequired { room, nick, text } =
        wait_for(&mut ola_rx, "RoomPasswordRequired", |e| {
            matches!(e, Event::RoomPasswordRequired { .. })
        })
        .await
    else {
        unreachable!()
    };
    assert_eq!((room.as_str(), nick.as_str()), (ROOM, "Ola"));
    assert!(text.contains("hasła"), "{text}");
    join(&ola, ROOM, "Jan", Some("kawa"));
    let Event::RoomError { text, .. } = wait_for(&mut ola_rx, "RoomError", |e| {
        matches!(e, Event::RoomError { .. })
    })
    .await
    else {
        unreachable!()
    };
    assert!(text.contains("zajęty"), "{text}");
    join(&ola, ROOM, "Ola", Some("kawa"));
    wait_for(&mut ola_rx, "RoomJoined", |e| {
        matches!(e, Event::RoomJoined { created: false, .. })
    })
    .await;
    // Uczestnicy obecni przed nami przychodzą po `RoomJoined` (serwer wysyła ich przed kodem
    // 110, okno poznaje pokój dopiero z `RoomJoined`).
    wait_for(
        &mut ola_rx,
        "Occupant Jan po wejściu",
        |e| matches!(e, Event::Occupant { occupant, removed: false, .. } if occupant.nick == "Jan"),
    )
    .await;
    wait_for(
        &mut jan_rx,
        "Occupant Ola",
        |e| matches!(e, Event::Occupant { occupant, removed: false, .. } if occupant.nick == "Ola"),
    )
    .await;

    // Wiadomość do pokoju trafia do wszystkich (także do nadawcy), temat też.
    jan.send(Command::SendRoomMessage {
        room: ROOM.into(),
        body: "Cześć wszystkim".into(),
    });
    let ev = wait_for(&mut ola_rx, "RoomMessage", |e| {
        matches!(e, Event::RoomMessage { .. })
    })
    .await;
    assert_eq!(
        ev,
        Event::RoomMessage {
            room: ROOM.into(),
            nick: "Jan".into(),
            body: "Cześć wszystkim".into(),
            time: None,
            truncated: false,
            ids: Default::default()
        }
    );
    wait_for(
        &mut jan_rx,
        "własna RoomMessage",
        |e| matches!(e, Event::RoomMessage { nick, .. } if nick == "Jan"),
    )
    .await;
    jan.send(Command::SetRoomSubject {
        room: ROOM.into(),
        subject: "Kawa o 10".into(),
    });
    wait_for(&mut ola_rx, "RoomSubject", |e| {
        matches!(e, Event::RoomSubject { subject, nick, .. } if subject == "Kawa o 10" && nick == "Jan")
    })
    .await;

    // Wiadomość prywatna: rozmowa z adresem „pokój/pseudonim”.
    ola.send(Command::SendMessage {
        to: format!("{ROOM}/Jan"),
        body: "psst".into(),
        id: None,
    });
    wait_for(&mut jan_rx, "prywatna", |e| {
        matches!(e, Event::Message { from, body, .. } if *from == format!("{ROOM}/Ola") && body == "psst")
    })
    .await;

    // Przynależności: Ola członkiem, potem lista.
    jan.send(Command::SetAffiliation {
        room: ROOM.into(),
        jid: "ola@hejka.test".into(),
        affiliation: Affiliation::Member,
    });
    jan.send(Command::RequestAffiliations { room: ROOM.into() });
    wait_for(&mut jan_rx, "RoomAffiliations member", |e| {
        matches!(e, Event::RoomAffiliations { affiliation: Affiliation::Member, jids, .. }
            if jids == &["ola@hejka.test".to_string()])
    })
    .await;
    // Ola (bez uprawnień) nie zmieni konfiguracji.
    ola.send(Command::RequestRoomConfig { room: ROOM.into() });
    wait_for(&mut ola_rx, "RoomError config", |e| {
        matches!(e, Event::RoomError { .. })
    })
    .await;

    // Zniszczenie: obie strony wychodzą z powodem.
    jan.send(Command::DestroyRoom {
        room: ROOM.into(),
        reason: "koniec".into(),
    });
    let Event::RoomLeft { reason, .. } = wait_for(&mut ola_rx, "RoomLeft", |e| {
        matches!(e, Event::RoomLeft { .. })
    })
    .await
    else {
        unreachable!()
    };
    assert_eq!(reason, "Pokój został zniszczony: koniec");
    wait_for(&mut jan_rx, "RoomLeft Jan", |e| {
        matches!(e, Event::RoomLeft { .. })
    })
    .await;
    // Po wyjściu wiadomość do pokoju – komunikat, nie wysyłka.
    jan.send(Command::SendRoomMessage {
        room: ROOM.into(),
        body: "halo".into(),
    });
    wait_for(&mut jan_rx, "Error", |e| matches!(e, Event::Error(_))).await;
}

#[tokio::test]
async fn history_invitation_nick_change_and_leave() {
    let server = server().await;
    let room = "ogolny@muc.hejka.test";
    let (jan, mut jan_rx) = login(&server, "jan", "tajne").await;
    join(&jan, room, "Jan", None);
    wait_for(&mut jan_rx, "RoomJoined", |e| {
        matches!(e, Event::RoomJoined { .. })
    })
    .await;
    jan.send(Command::SendRoomMessage {
        room: room.into(),
        body: "pierwsza".into(),
    });
    wait_for(&mut jan_rx, "RoomMessage", |e| {
        matches!(e, Event::RoomMessage { .. })
    })
    .await;

    // Ola wchodzi i dostaje historię z czasem z serwera.
    let (ola, mut ola_rx) = login(&server, "ola", "haslo").await;
    join(&ola, room, "Ola", None);
    let Event::RoomMessage { time, body, .. } = wait_for(&mut ola_rx, "historia", |e| {
        matches!(e, Event::RoomMessage { .. })
    })
    .await
    else {
        unreachable!()
    };
    assert_eq!(body, "pierwsza");
    assert!(time.is_some());

    // Zaproszenie przez pokój.
    ola.send(Command::InviteToRoom {
        room: room.into(),
        jid: "jan@hejka.test".into(),
        reason: "wpadnij".into(),
    });
    let ev = wait_for(&mut jan_rx, "RoomInvitation", |e| {
        matches!(e, Event::RoomInvitation { .. })
    })
    .await;
    assert_eq!(
        ev,
        Event::RoomInvitation {
            room: room.into(),
            from: "ola@hejka.test".into(),
            reason: "wpadnij".into(),
            password: None
        }
    );

    // Zmiana pseudonimu: ponowne wejście z innym.
    join(&ola, room, "Oleńka", None);
    wait_for(&mut jan_rx, "zmiana pseudonimu", |e| {
        matches!(e, Event::Occupant { occupant, new_nick: Some(n), .. } if occupant.nick == "Ola" && n == "Oleńka")
    })
    .await;
    wait_for(
        &mut ola_rx,
        "własna zmiana",
        |e| matches!(e, Event::Occupant { new_nick: Some(n), .. } if n == "Oleńka"),
    )
    .await;

    // Wyjście – pokój znika z sesji, uczestnicy widzą odejście.
    ola.send(Command::LeaveRoom { room: room.into() });
    wait_for(&mut ola_rx, "RoomLeft", |e| {
        matches!(e, Event::RoomLeft { .. })
    })
    .await;
    wait_for(&mut jan_rx, "Ola wyszła", |e| {
        matches!(e, Event::Occupant { occupant, removed: true, .. } if occupant.nick == "Oleńka")
    })
    .await;

    // Obca strofa: pokój, do którego nie wchodziliśmy – wiadomość grupowa pominięta.
    let el: Element =
        "<message xmlns='jabber:client' from='obcy@muc.hejka.test/x' type='groupchat'>\
        <body>spam</body></message>"
            .parse()
            .unwrap();
    server.inject("ola", el);
    ola.send(Command::JoinRoom {
        room: "zly".into(),
        nick: "Ola".into(),
        password: None,
        history: false,
    });
    let ev = wait_for(&mut ola_rx, "Error", |e| {
        matches!(e, Event::Error(_) | Event::RoomMessage { .. })
    })
    .await;
    assert!(matches!(ev, Event::Error(_)), "{ev:?}");
}

#[tokio::test]
async fn forgotten_occupant_rejoins_after_self_ping() {
    let server = server().await;
    let mut cfg = config(&server, "jan", "tajne");
    // Krótka cisza na łączu – sprawdzenie obecności w pokoju po 5 s ciszy w pokoju.
    cfg.network.keepalive = Some(Duration::from_secs(1));
    let (jan, mut jan_rx) = spawn(cfg).unwrap();
    wait_for(&mut jan_rx, "Roster", |e| matches!(e, Event::Roster(_))).await;
    join(&jan, "ogolny@muc.hejka.test", "Jan", None);
    wait_for(&mut jan_rx, "wejście", |e| {
        matches!(e, Event::RoomJoined { .. })
    })
    .await;
    assert_eq!(server.occupants("ogolny"), 1);

    // Usługa pokojów zapomina Jana bez słowa – ping do własnego adresu to wykrywa.
    assert_eq!(server.forget_occupants("ogolny", "jan"), 1);
    let ev = tokio::time::timeout(Duration::from_secs(15), async {
        loop {
            match jan_rx.recv().await {
                Some(ev @ Event::RoomJoined { .. }) => return ev,
                Some(_) => {}
                None => panic!("kanał zamknięty"),
            }
        }
    })
    .await
    .expect("brak ponownego wejścia do pokoju");
    assert!(matches!(ev, Event::RoomJoined { nick, .. } if nick == "Jan"));
    assert_eq!(server.occupants("ogolny"), 1);
}
