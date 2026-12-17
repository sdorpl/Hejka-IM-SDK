//! Rejestracja nowego konta przed zalogowaniem (XEP-0077) z obrazkiem do przepisania (XEP-0158).

use std::time::Duration;

use hejka_core::account::Secret;
use hejka_xmpp::testserver::{CAPTCHA_ANSWER, TestServer};
use hejka_xmpp::{Config, Event, Registration, Security, Server, spawn};

const WAIT: Duration = Duration::from_secs(10);

fn host(server: &TestServer) -> Server {
    Server::Host {
        host: "127.0.0.1".into(),
        port: server.addr().port(),
    }
}

async fn open(server: &TestServer) -> (Registration, hejka_xmpp::RegistrationForm) {
    Registration::open(
        "hejka.test",
        host(server),
        Security::PlainLocal,
        Default::default(),
    )
    .await
    .unwrap()
}

fn answer(user: &str, password: &str, ocr: Option<&str>) -> Vec<(String, Vec<String>)> {
    let mut a = vec![
        ("username".to_owned(), vec![user.to_owned()]),
        ("password".to_owned(), vec![password.to_owned()]),
    ];
    if let Some(o) = ocr {
        a.push(("challenge".into(), vec!["c1".into()]));
        a.push(("ocr".into(), vec![o.into()]));
    }
    a
}

#[tokio::test]
async fn new_account_then_login() {
    let server = TestServer::start("hejka.test").await.unwrap();
    server.add_user("jan", "tajne");
    let (mut reg, form) = open(&server).await;
    assert!(!form.captcha && !form.legacy);
    assert_eq!(reg.domain(), "hejka.test");

    // Zajęta nazwa i za słabe hasło – komunikaty jak we wzorze.
    let e = reg
        .submit(answer("jan", "dlugiehaslo", None))
        .await
        .unwrap_err();
    assert!(e.reason.starts_with("Wybierz inny login"), "{}", e.reason);
    let e = reg.submit(answer("ewa", "abc", None)).await.unwrap_err();
    assert!(
        e.reason.starts_with("Wprowadzone hasło jest zbyt słabe."),
        "{}",
        e.reason
    );
    // Pola spoza formularza są pomijane; bez hasła – odmowa bez pytania serwera.
    let e = reg.submit(answer("ewa", "", None)).await.unwrap_err();
    assert_eq!(e.reason, "Wprowadź hasło.");

    let ok = reg
        .submit(answer("Ewa", "dlugiehaslo", None))
        .await
        .unwrap();
    assert_eq!(ok.jid, "Ewa@hejka.test");
    assert!(server.has_user("ewa"));

    // Nowe konto loguje się.
    let (_h, mut rx) = spawn(Config {
        jid: "ewa@hejka.test".into(),
        password: Secret::new("dlugiehaslo".into()).unwrap(),
        resource: "Test".into(),
        priority: 0,
        server: host(&server),
        security: Security::PlainLocal,
        network: Default::default(),
        roster: None,
    })
    .unwrap();
    let online = async {
        while let Some(ev) = rx.recv().await {
            if matches!(ev, Event::Online { .. }) {
                return;
            }
        }
    };
    tokio::time::timeout(WAIT, online).await.expect("Online");
}

#[tokio::test]
async fn captcha_must_be_retyped() {
    let server = TestServer::start("hejka.test").await.unwrap();
    server.require_captcha(true);
    let (mut reg, form) = open(&server).await;
    assert!(form.captcha);
    let ocr = form.form.fields.iter().find(|f| f.var == "ocr").unwrap();
    assert!(ocr.media.is_some());

    let e = reg
        .submit(answer("ola", "dlugiehaslo", Some("zle")))
        .await
        .unwrap_err();
    assert!(e.reason.contains("CAPTCHA"), "{}", e.reason);
    // Po błędzie – nowy formularz z obrazkiem.
    assert!(e.form.is_some_and(|f| f.captcha));
    assert!(!server.has_user("ola"));

    reg.submit(answer("ola", "dlugiehaslo", Some(CAPTCHA_ANSWER)))
        .await
        .unwrap();
    assert!(server.has_user("ola"));
}

#[tokio::test]
async fn unreachable_server_and_bad_domain() {
    let e = Registration::open(
        "zly serwer",
        Server::Auto,
        Security::StartTls,
        Default::default(),
    )
    .await
    .unwrap_err();
    assert!(e.contains("serwera"), "{e}");
    // Port, na którym nikt nie słucha.
    let free = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = free.local_addr().unwrap().port();
    drop(free);
    let e = Registration::open(
        "hejka.test",
        Server::Host {
            host: "127.0.0.1".into(),
            port,
        },
        Security::PlainLocal,
        Default::default(),
    )
    .await
    .unwrap_err();
    assert!(e.starts_with("Nie udało się połączyć"), "{e}");
}
