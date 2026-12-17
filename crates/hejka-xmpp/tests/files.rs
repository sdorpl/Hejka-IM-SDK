//! Awatary (XEP-0153, XEP-0084) i wysyłanie plików (XEP-0363) z serwerem testowym.

use std::time::Duration;

use hejka_core::account::Secret;
use hejka_core::contact::Availability;
use hejka_xmpp::http::{self, Cancel, Options};
use hejka_xmpp::testserver::{TestServer, UPLOAD_MAX};
use hejka_xmpp::{AvatarImage, Command, Config, Event, Handle, Security, Server, spawn};
use tokio::sync::mpsc::UnboundedReceiver;
use tokio_xmpp::minidom::Element;

const WAIT: Duration = Duration::from_secs(10);
const PNG: &[u8] = b"\x89PNG\r\n\x1a\n-awatar-testowy-";

async fn server() -> TestServer {
    let s = TestServer::start("hejka.test").await.unwrap();
    s.add_user("jan", "tajne");
    s.add_user("ola", "haslo");
    s.add_contact("jan", "ola@hejka.test", Some("Ola"), &[]);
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

/// Logowanie i obecność „dostępny” (serwer rozsyła obecności dopiero wtedy).
async fn online(
    server: &TestServer,
    local: &str,
    password: &str,
) -> (Handle, UnboundedReceiver<Event>) {
    let (h, mut rx) = spawn(config(server, local, password)).unwrap();
    wait_for(&mut rx, "Online", |e| matches!(e, Event::Online { .. })).await;
    h.send(Command::SetPresence {
        availability: Availability::Available,
        status: String::new(),
    });
    (h, rx)
}

fn sha1(data: &[u8]) -> String {
    ring::digest::digest(&ring::digest::SHA1_FOR_LEGACY_USE_ONLY, data)
        .as_ref()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

#[tokio::test]
async fn avatar_is_published_announced_and_fetched() {
    let server = server().await;
    let (ola, mut ola_rx) = online(&server, "ola", "haslo").await;
    let (jan, mut jan_rx) = online(&server, "jan", "tajne").await;
    // Własna wizytówka bez zdjęcia – „brak awatara”.
    wait_for(
        &mut jan_rx,
        "własny brak awatara",
        |e| matches!(e, Event::AvatarHint { jid, hash: None, .. } if jid == "jan@hejka.test"),
    )
    .await;

    jan.send(Command::PublishAvatar(Some(AvatarImage {
        data: PNG.to_vec(),
        width: 96,
        height: 96,
    })));
    let hash = sha1(PNG);
    wait_for(&mut jan_rx, "zapis", |e| {
        matches!(e, Event::AvatarPublished)
    })
    .await;

    // Ola dostaje skrót z PEP i z obecności (XEP-0153) – w dowolnej kolejności.
    let (mut from_pep, mut from_presence) = (false, false);
    while !(from_pep && from_presence) {
        let ev = wait_for(&mut ola_rx, "skrót", |e| {
            // Wcześniejsza obecność Jana (jeszcze bez awatara) – pomijana.
            matches!(e, Event::AvatarHint { jid, hash: Some(_), .. } if jid == "jan@hejka.test")
        })
        .await;
        let Event::AvatarHint { hash: h, pep, .. } = ev else {
            unreachable!()
        };
        assert_eq!(h.as_deref(), Some(hash.as_str()));
        if pep {
            from_pep = true;
        } else {
            from_presence = true;
        }
    }

    // Pobranie z PEP i z wizytówki – ten sam obrazek, skrót policzony z bajtów.
    for pep in [true, false] {
        ola.send(Command::FetchAvatar {
            jid: "jan@hejka.test".into(),
            hash: hash.clone(),
            pep,
        });
        let ev = wait_for(&mut ola_rx, "awatar", |e| matches!(e, Event::Avatar { .. })).await;
        assert_eq!(
            ev,
            Event::Avatar {
                jid: "jan@hejka.test".into(),
                hash: hash.clone(),
                data: PNG.to_vec()
            }
        );
    }

    // Usunięcie: pusta lista metadanych PEP – „brak awatara”.
    jan.send(Command::PublishAvatar(None));
    wait_for(&mut ola_rx, "usunięcie", |e| {
        matches!(e, Event::AvatarHint { jid, hash: None, pep: true } if jid == "jan@hejka.test")
    })
    .await;

    // Nie obrazek – odmowa bez wysyłania.
    jan.send(Command::PublishAvatar(Some(AvatarImage {
        data: b"<svg/>".to_vec(),
        width: 1,
        height: 1,
    })));
    wait_for(&mut jan_rx, "odmowa", |e| matches!(e, Event::Error(_))).await;
}

#[tokio::test]
async fn foreign_avatar_data_is_checked() {
    let server = server().await;
    let (_ola, mut ola_rx) = online(&server, "ola", "haslo").await;
    wait_for(&mut ola_rx, "własny awatar", |e| {
        matches!(e, Event::AvatarHint { .. })
    })
    .await;
    // Zły skrót w obecności – bez zdarzenia; potem poprawny – zdarzenie (kolejność dowodzi pominięcia).
    let presence = |photo: &str| -> Element {
        format!(
            "<presence xmlns='jabber:client' from='jan@hejka.test/X' to='ola@hejka.test/Test'>\
             <x xmlns='vcard-temp:x:update'><photo>{photo}</photo></x></presence>"
        )
        .parse()
        .unwrap()
    };
    server.inject("ola", presence("../../etc/passwd"));
    server.inject("ola", presence(&"a".repeat(40)));
    let ev = wait_for(&mut ola_rx, "skrót", |e| {
        matches!(e, Event::AvatarHint { .. })
    })
    .await;
    assert!(matches!(ev, Event::AvatarHint { hash: Some(h), .. } if h == "a".repeat(40)));
    // PEP od pełnego adresu (nie z PEP) – pominięte.
    let pep = |from: &str| -> Element {
        format!(
            "<message xmlns='jabber:client' from='{from}' to='ola@hejka.test/Test' type='headline'>\
             <event xmlns='http://jabber.org/protocol/pubsub#event'><items node='urn:xmpp:avatar:metadata'>\
             <item id='x'><metadata xmlns='urn:xmpp:avatar:metadata'><info bytes='1' type='image/png' id='{}'/>\
             </metadata></item></items></event></message>",
            "b".repeat(40)
        )
        .parse()
        .unwrap()
    };
    server.inject("ola", pep("jan@hejka.test/Zasob"));
    server.inject("ola", pep("jan@hejka.test"));
    let ev = wait_for(&mut ola_rx, "PEP", |e| {
        matches!(e, Event::AvatarHint { .. })
    })
    .await;
    assert!(
        matches!(ev, Event::AvatarHint { jid, hash: Some(h), pep: true } if jid == "jan@hejka.test" && h == "b".repeat(40))
    );
}

#[tokio::test]
async fn file_upload_slot_put_and_link() {
    let server = server().await;
    let (_jan, mut jan_rx) = online(&server, "jan", "tajne").await;
    let (ola, mut ola_rx) = online(&server, "ola", "haslo").await;
    let svc = wait_for(&mut ola_rx, "usługa", |e| {
        matches!(e, Event::UploadService { .. })
    })
    .await;
    assert_eq!(
        svc,
        Event::UploadService {
            jid: "upload.hejka.test".into(),
            max_size: Some(UPLOAD_MAX)
        }
    );

    ola.send(Command::RequestUploadSlot {
        id: "t1".into(),
        name: "../zdjęcie wakacje.png".into(),
        size: PNG.len() as u64,
        content_type: "image/png".into(),
    });
    let Event::UploadSlot {
        id,
        put,
        get,
        headers,
    } = wait_for(&mut ola_rx, "szczelina", |e| {
        matches!(e, Event::UploadSlot { .. })
    })
    .await
    else {
        unreachable!()
    };
    assert_eq!(id, "t1");
    assert!(put.ends_with("/zdj_cie_wakacje.png"), "{put}");
    let dir = std::env::temp_dir().join(format!("hejka-upload-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("a.png");
    std::fs::write(&path, PNG).unwrap();
    let opts = Options {
        proxy: None,
        allow_local: true,
        no_redirects: false,
        connect_to: None,
    };
    http::put_file(
        &put,
        &headers,
        &path,
        PNG.len() as u64,
        "image/png",
        &opts,
        &Cancel::default(),
        &|_| {},
    )
    .await
    .unwrap();
    assert!(server.uploaded().iter().any(|(_, body)| body == PNG));
    // Bez nagłówka ze szczeliny serwer odmawia – nagłówki naprawdę idą.
    assert!(
        http::put_file(
            &put,
            &[],
            &path,
            PNG.len() as u64,
            "",
            &opts,
            &Cancel::default(),
            &|_| {}
        )
        .await
        .unwrap_err()
        .contains("403")
    );
    let (data, _) = http::fetch(&get, 1024, &opts).await.unwrap();
    assert_eq!(data, PNG);

    ola.send(Command::SendAttachment {
        to: "jan@hejka.test".into(),
        url: get.clone(),
        room: false,
    });
    let msg = wait_for(&mut jan_rx, "odnośnik", |e| {
        matches!(e, Event::Message { .. })
    })
    .await;
    assert!(matches!(msg, Event::Message { body, .. } if body == get));

    // Za duży plik – odmowa przed zapytaniem serwera.
    ola.send(Command::RequestUploadSlot {
        id: "t2".into(),
        name: "duzy.bin".into(),
        size: UPLOAD_MAX + 1,
        content_type: String::new(),
    });
    let ev = wait_for(&mut ola_rx, "odmowa", |e| {
        matches!(e, Event::UploadFailed { .. })
    })
    .await;
    assert!(matches!(ev, Event::UploadFailed { id, .. } if id == "t2"));
    // Zły adres w poleceniu – błąd, nie wiadomość.
    ola.send(Command::SendAttachment {
        to: "jan@hejka.test".into(),
        url: "javascript:alert(1)".into(),
        room: false,
    });
    wait_for(&mut ola_rx, "zły adres", |e| matches!(e, Event::Error(_))).await;
}
