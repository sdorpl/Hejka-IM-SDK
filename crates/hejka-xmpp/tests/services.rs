//! Usługi z serwerem testowym: wersja i aktywność innego klienta, przeglądarka usług,
//! wyszukiwanie, rejestracja w transporcie, zmiana hasła, komendy Ad-Hoc i odmowy.

use std::time::Duration;

use hejka_core::account::Secret;
use hejka_xmpp::testserver::TestServer;
use hejka_xmpp::{
    AdHocAction, AdHocStatus, Command, Config, Event, Handle, Query, Security, Server, spawn,
};
use tokio::sync::mpsc::UnboundedReceiver;

const WAIT: Duration = Duration::from_secs(10);

async fn server() -> TestServer {
    let s = TestServer::start("hejka.test").await.unwrap();
    s.add_user("jan", "tajne");
    s.add_user("ola", "haslo");
    s.add_user("olek", "x");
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

fn query(h: &Handle, query: Query, jid: &str) {
    h.send(Command::Query {
        query,
        jid: jid.into(),
        node: None,
    });
}

#[tokio::test]
async fn version_activity_and_capabilities_of_another_client() {
    let server = server().await;
    let (jan, mut rx) = login(&server, "jan", "tajne").await;
    let (_ola, _ola_rx) = login(&server, "ola", "haslo").await;

    query(&jan, Query::Version, "ola@hejka.test/Test");
    let ev = wait_for(&mut rx, "wersja", |e| {
        matches!(e, Event::SoftwareVersion { .. })
    })
    .await;
    let Event::SoftwareVersion {
        jid, name, version, ..
    } = ev
    else {
        unreachable!()
    };
    assert_eq!(jid, "ola@hejka.test/Test");
    assert_eq!(name, "Hejka IM");
    assert_eq!(version, env!("CARGO_PKG_VERSION"));

    query(&jan, Query::LastActivity, "ola@hejka.test/Test");
    let ev = wait_for(&mut rx, "aktywność", |e| {
        matches!(e, Event::LastActivity { .. })
    })
    .await;
    assert!(matches!(
        ev,
        Event::LastActivity {
            seconds: Some(0),
            ..
        }
    ));

    query(&jan, Query::DiscoInfo, "ola@hejka.test/Test");
    let ev = wait_for(&mut rx, "możliwości", |e| {
        matches!(e, Event::DiscoInfo { .. })
    })
    .await;
    let Event::DiscoInfo {
        identities,
        features,
        ..
    } = ev
    else {
        unreachable!()
    };
    assert_eq!(identities[0].category, "client");
    assert!(features.iter().any(|f| f == "jabber:iq:version"));

    // Adres bez zasobu – odpowiada serwer (niepołączony: godzina w serwerze testowym).
    query(&jan, Query::LastActivity, "olek@hejka.test");
    let ev = wait_for(&mut rx, "aktywność konta", |e| {
        matches!(e, Event::LastActivity { .. })
    })
    .await;
    assert!(matches!(
        ev,
        Event::LastActivity {
            seconds: Some(3600),
            ..
        }
    ));

    // Klient niepołączony – błąd przekazany jako nieudane zapytanie.
    query(&jan, Query::Version, "ola@hejka.test/Inny");
    let ev = wait_for(&mut rx, "błąd", |e| {
        matches!(e, Event::QueryFailed { .. })
    })
    .await;
    assert!(matches!(
        ev,
        Event::QueryFailed {
            query: Query::Version,
            ..
        }
    ));
}

#[tokio::test]
async fn service_discovery_and_server_version() {
    let server = server().await;
    let (jan, mut rx) = login(&server, "jan", "tajne").await;
    query(&jan, Query::DiscoItems, "hejka.test");
    let ev = wait_for(&mut rx, "pozycje", |e| {
        matches!(e, Event::DiscoItems { .. })
    })
    .await;
    let Event::DiscoItems { jid, items, .. } = ev else {
        unreachable!()
    };
    assert_eq!(jid, "hejka.test");
    let jids: Vec<&str> = items.iter().map(|i| i.jid.as_str()).collect();
    assert_eq!(
        jids,
        [
            "muc.hejka.test",
            "search.hejka.test",
            "gg.hejka.test",
            "upload.hejka.test"
        ]
    );

    query(&jan, Query::DiscoInfo, "gg.hejka.test");
    let ev = wait_for(&mut rx, "informacje", |e| {
        matches!(e, Event::DiscoInfo { .. })
    })
    .await;
    let Event::DiscoInfo { identities, .. } = ev else {
        unreachable!()
    };
    assert_eq!(identities[0].category, "gateway");

    query(&jan, Query::Version, "hejka.test");
    let ev = wait_for(&mut rx, "wersja", |e| {
        matches!(e, Event::SoftwareVersion { .. })
    })
    .await;
    assert!(matches!(ev, Event::SoftwareVersion { ref name, .. } if name == "hejka-testserver"));
}

#[tokio::test]
async fn search_directory() {
    let server = server().await;
    let (jan, mut rx) = login(&server, "jan", "tajne").await;
    query(&jan, Query::Search, "search.hejka.test");
    let ev = wait_for(&mut rx, "formularz", |e| {
        matches!(e, Event::SearchForm { .. })
    })
    .await;
    let Event::SearchForm { form, legacy, .. } = ev else {
        unreachable!()
    };
    assert!(legacy);
    assert_eq!(form.fields[0].var, "nick");

    jan.send(Command::Submit {
        query: Query::Search,
        jid: "search.hejka.test".into(),
        answer: vec![("nick".into(), vec!["ol".into()])],
        legacy: true,
    });
    let ev = wait_for(&mut rx, "wyniki", |e| {
        matches!(e, Event::SearchResults { .. })
    })
    .await;
    let Event::SearchResults { results, .. } = ev else {
        unreachable!()
    };
    assert_eq!(results.columns[0].0, "jid");
    let jids: Vec<&str> = results.rows.iter().map(|r| r[0].as_str()).collect();
    assert_eq!(jids, ["ola@hejka.test", "olek@hejka.test"]);
}

async fn form(
    h: &Handle,
    rx: &mut UnboundedReceiver<Event>,
) -> (Box<hejka_core::room::Form>, bool, bool) {
    query(h, Query::Register, "gg.hejka.test");
    match wait_for(rx, "formularz", |e| {
        matches!(e, Event::RegistrationForm { .. })
    })
    .await
    {
        Event::RegistrationForm {
            form,
            registered,
            legacy,
            ..
        } => (form, registered, legacy),
        _ => unreachable!(),
    }
}

#[tokio::test]
async fn transport_registration() {
    let server = server().await;
    let (jan, mut rx) = login(&server, "jan", "tajne").await;
    let (f, registered, legacy) = form(&jan, &mut rx).await;
    assert!(!registered && !legacy);
    assert_eq!(f.fields.len(), 2, "bez FORM_TYPE");

    // Pusty numer – odmowa.
    jan.send(Command::Submit {
        query: Query::Register,
        jid: "gg.hejka.test".into(),
        answer: vec![("username".into(), vec![String::new()])],
        legacy: false,
    });
    wait_for(&mut rx, "odmowa", |e| {
        matches!(
            e,
            Event::QueryFailed {
                query: Query::Register,
                ..
            }
        )
    })
    .await;

    jan.send(Command::Submit {
        query: Query::Register,
        jid: "gg.hejka.test".into(),
        answer: vec![
            ("username".into(), vec!["12345".into()]),
            ("password".into(), vec!["gg".into()]),
        ],
        legacy: false,
    });
    wait_for(&mut rx, "zarejestrowano", |e| {
        matches!(e, Event::Registered { .. })
    })
    .await;
    let (_, registered, _) = form(&jan, &mut rx).await;
    assert!(registered);

    query(&jan, Query::Unregister, "gg.hejka.test");
    wait_for(&mut rx, "wyrejestrowano", |e| {
        matches!(e, Event::Unregistered { .. })
    })
    .await;
    let (_, registered, _) = form(&jan, &mut rx).await;
    assert!(!registered);
}

#[tokio::test]
async fn transport_registration_with_captcha() {
    let server = server().await;
    server.require_captcha(true);
    let (jan, mut rx) = login(&server, "jan", "tajne").await;
    let (f, _, legacy) = form(&jan, &mut rx).await;
    assert!(!legacy);
    // FORM_TYPE poza polami; wyzwanie ukryte, obrazek przy polu „ocr”.
    let vars: Vec<&str> = f.fields.iter().map(|x| x.var.as_str()).collect();
    assert_eq!(vars, ["challenge", "username", "password", "ocr"]);
    let ocr = f.fields.iter().find(|x| x.var == "ocr").unwrap();
    assert_eq!(
        ocr.media.as_ref().map(|m| m.mime.as_str()),
        Some("image/png")
    );

    let submit = |ocr: &str| Command::Submit {
        query: Query::Register,
        jid: "gg.hejka.test".into(),
        answer: vec![
            ("challenge".into(), vec!["c1".into()]),
            ("username".into(), vec!["12345".into()]),
            ("password".into(), vec!["gg".into()]),
            ("ocr".into(), vec![ocr.into()]),
        ],
        legacy: false,
    };
    // Źle przepisany obrazek – komunikat jak we wzorze.
    jan.send(submit("zle"));
    let ev = wait_for(&mut rx, "odmowa", |e| {
        matches!(e, Event::QueryFailed { .. })
    })
    .await;
    let Event::QueryFailed { reason, .. } = ev else {
        unreachable!()
    };
    assert!(reason.contains("CAPTCHA"), "{reason}");
    // Odesłany typ formularza (urn:xmpp:captcha) i dobra odpowiedź – rejestracja.
    jan.send(submit(hejka_xmpp::testserver::CAPTCHA_ANSWER));
    wait_for(&mut rx, "zarejestrowano", |e| {
        matches!(e, Event::Registered { .. })
    })
    .await;
}

#[tokio::test]
async fn change_password() {
    let server = server().await;
    let (jan, mut rx) = login(&server, "jan", "tajne").await;
    jan.send(Command::ChangePassword {
        password: Secret::new("nowe".into()).unwrap(),
    });
    wait_for(&mut rx, "zmiana", |e| matches!(e, Event::PasswordChanged)).await;
    // Stare hasło już nie działa, nowe – tak.
    let (_h, mut old) = spawn(config(&server, "jan", "tajne")).unwrap();
    wait_for(&mut old, "odmowa", |e| {
        matches!(e, Event::AuthFailed { .. })
    })
    .await;
    login(&server, "jan", "nowe").await;
}

#[tokio::test]
async fn account_removed_from_server() {
    let server = server().await;
    let (jan, mut rx) = login(&server, "jan", "tajne").await;
    query(&jan, Query::Unregister, "hejka.test");
    wait_for(
        &mut rx,
        "usunięto",
        |e| matches!(e, Event::Unregistered { service } if service == "hejka.test"),
    )
    .await;
    // Konta już nie ma – logowanie się nie udaje.
    let (_h, mut again) = spawn(config(&server, "jan", "tajne")).unwrap();
    wait_for(&mut again, "odmowa", |e| {
        matches!(e, Event::AuthFailed { .. })
    })
    .await;
}

#[tokio::test]
async fn bad_address_is_reported() {
    let server = server().await;
    let (jan, mut rx) = login(&server, "jan", "tajne").await;
    query(&jan, Query::DiscoInfo, "zły adres@");
    wait_for(&mut rx, "błąd", |e| matches!(e, Event::Error(_))).await;
    query(&jan, Query::DiscoItems, "nieznana.usluga");
    wait_for(&mut rx, "niepowodzenie", |e| {
        matches!(e, Event::QueryFailed { .. })
    })
    .await;
}

#[tokio::test]
async fn room_service_lists_rooms_with_room_info() {
    let server = server().await;
    server.add_room("ogolny", "Ogólny");
    let (jan, mut rx) = login(&server, "jan", "tajne").await;

    query(&jan, Query::DiscoInfo, "muc.hejka.test");
    let ev = wait_for(
        &mut rx,
        "usługa pokoi",
        |e| matches!(e, Event::DiscoInfo { jid, .. } if jid == "muc.hejka.test"),
    )
    .await;
    let Event::DiscoInfo {
        identities,
        features,
        ..
    } = ev
    else {
        unreachable!()
    };
    assert_eq!(identities[0].category, "conference");
    assert!(
        features
            .iter()
            .any(|f| f == "http://jabber.org/protocol/muc")
    );

    query(&jan, Query::DiscoItems, "muc.hejka.test");
    let ev = wait_for(&mut rx, "pokoje", |e| matches!(e, Event::DiscoItems { .. })).await;
    let Event::DiscoItems { items, .. } = ev else {
        unreachable!()
    };
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].jid, "ogolny@muc.hejka.test");
    assert_eq!(items[0].name, "Ogólny");

    query(&jan, Query::DiscoInfo, "ogolny@muc.hejka.test");
    let ev = wait_for(
        &mut rx,
        "dane pokoju",
        |e| matches!(e, Event::DiscoInfo { jid, .. } if jid == "ogolny@muc.hejka.test"),
    )
    .await;
    let Event::DiscoInfo {
        features, extended, ..
    } = ev
    else {
        unreachable!()
    };
    assert!(features.iter().any(|f| f == "muc_persistent"));
    assert!(features.iter().any(|f| f == "muc_unsecured"));
    assert!(extended.contains(&("muc#roominfo_occupants".into(), "0".into())));
}

#[tokio::test]
async fn adhoc_command_lists_executes_and_completes() {
    let server = server().await;
    let (jan, mut rx) = login(&server, "jan", "tajne").await;
    jan.send(Command::Query {
        query: Query::DiscoItems,
        jid: "hejka.test".into(),
        node: Some("http://jabber.org/protocol/commands".into()),
    });
    let ev = wait_for(&mut rx, "lista komend", |e| {
        matches!(e, Event::DiscoItems { .. })
    })
    .await;
    let Event::DiscoItems { items, .. } = ev else {
        unreachable!()
    };
    assert_eq!(items[0].node.as_deref(), Some("motd"));

    let run = |session: Option<String>, action, answer| Command::AdHoc {
        jid: "hejka.test".into(),
        node: "motd".into(),
        session,
        action,
        answer,
    };
    jan.send(run(None, AdHocAction::Execute, None));
    let ev = wait_for(&mut rx, "formularz", |e| matches!(e, Event::AdHoc { .. })).await;
    let Event::AdHoc {
        session,
        status,
        default,
        form,
        ..
    } = ev
    else {
        unreachable!()
    };
    assert_eq!(status, AdHocStatus::Executing);
    assert_eq!(default, Some(AdHocAction::Complete));
    assert_eq!(form.unwrap().fields[0].var, "motd");

    jan.send(run(
        session.clone(),
        AdHocAction::Complete,
        Some(vec![("motd".into(), vec!["Witajcie".into()])]),
    ));
    let ev = wait_for(&mut rx, "wynik", |e| matches!(e, Event::AdHoc { .. })).await;
    let Event::AdHoc { status, notes, .. } = ev else {
        unreachable!()
    };
    assert_eq!(status, AdHocStatus::Completed);
    assert_eq!(notes[0].text, "Zapisano wiadomość dnia.");

    // Nieznana komenda – błąd z adresem i węzłem.
    jan.send(Command::AdHoc {
        jid: "hejka.test".into(),
        node: "brak".into(),
        session: None,
        action: AdHocAction::Execute,
        answer: None,
    });
    let ev = wait_for(&mut rx, "błąd", |e| {
        matches!(e, Event::AdHocFailed { .. })
    })
    .await;
    assert!(matches!(ev, Event::AdHocFailed { ref node, .. } if node == "brak"));
    // Nieprawidłowy węzeł nie wychodzi na sieć.
    jan.send(Command::AdHoc {
        jid: "hejka.test".into(),
        node: " ".into(),
        session: None,
        action: AdHocAction::Execute,
        answer: None,
    });
    let ev = wait_for(&mut rx, "odmowa", |e| matches!(e, Event::Error(_))).await;
    assert_eq!(ev, Event::Error("Nieprawidłowa komenda".into()));
}
