//! Bezpośrednie przesyłanie plików (etap 6): Jingle przez IBB między dwoma klientami na serwerze
//! testowym, odrzucenie, odbiór przez SOCKS5 od udawanego nadawcy i granice danych.

use std::time::Duration;

use hejka_core::account::Secret;
use hejka_core::contact::Availability;
use hejka_xmpp::testserver::TestServer;
use hejka_xmpp::{Command, Config, Event, Handle, Security, Server, spawn};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::sync::mpsc::UnboundedReceiver;
use tokio_xmpp::minidom::Element;

const WAIT: Duration = Duration::from_secs(15);
const OUT: u32 = 0x8000_0001;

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

fn payload(n: usize) -> Vec<u8> {
    (0..n).map(|i| (i * 7 % 251) as u8).collect()
}

/// Nadawca podaje porcje na prośbę, odbiorca zbiera dane – aż oba dostaną koniec transferu.
async fn run_transfer(
    jan: &Handle,
    jan_rx: &mut UnboundedReceiver<Event>,
    ola: &Handle,
    ola_rx: &mut UnboundedReceiver<Event>,
    data: &[u8],
    accept: bool,
) -> (Result<(), String>, Result<(), String>, Vec<u8>) {
    let offer = wait_for(ola_rx, "oferta", |e| matches!(e, Event::FileOffer { .. })).await;
    let Event::FileOffer {
        transfer,
        from,
        name,
        size,
    } = offer
    else {
        unreachable!()
    };
    assert_eq!(from, "jan@hejka.test");
    assert_eq!(name, "dane.bin");
    assert_eq!(size, data.len() as u64);
    ola.send(Command::FileAnswer { transfer, accept });
    let mut got = Vec::new();
    let (mut sent, mut recv) = (None, None);
    let fut = async {
        while sent.is_none() || recv.is_none() {
            tokio::select! {
                Some(ev) = jan_rx.recv() => match ev {
                    Event::FileNext { transfer: OUT, offset, max } => {
                        let start = offset as usize;
                        let end = (start + max).min(data.len());
                        jan.send(Command::FileChunk { transfer: OUT, data: data[start..end].to_vec() });
                    }
                    Event::FileEnd { transfer: OUT, result } => sent = Some(result),
                    _ => {}
                },
                Some(ev) = ola_rx.recv() => match ev {
                    Event::FileData { transfer: t, data } if t == transfer => got.extend(data),
                    Event::FileEnd { transfer: t, result } if t == transfer => recv = Some(result),
                    _ => {}
                },
            }
        }
    };
    tokio::time::timeout(WAIT, fut)
        .await
        .expect("transfer trwa za długo");
    (sent.unwrap(), recv.unwrap(), got)
}

#[tokio::test]
async fn file_goes_over_ibb_between_clients() {
    let server = server().await;
    let (ola, mut ola_rx) = online(&server, "ola", "haslo").await;
    let (jan, mut jan_rx) = online(&server, "jan", "tajne").await;
    wait_for(&mut jan_rx, "obecność Oli", |e| {
        matches!(e, Event::Presence { jid, availability: Availability::Available, .. } if jid == "ola@hejka.test")
    })
    .await;
    // Kilka porcji i niepełna ostatnia.
    let data = payload(4096 * 20 + 123);
    jan.send(Command::FileSend {
        transfer: OUT,
        to: "ola@hejka.test".into(),
        name: "dane.bin".into(),
        size: data.len() as u64,
        media_type: Some("application/octet-stream".into()),
    });
    let (sent, recv, got) = run_transfer(&jan, &mut jan_rx, &ola, &mut ola_rx, &data, true).await;
    assert_eq!(sent, Ok(()));
    assert_eq!(recv, Ok(()));
    assert!(got == data, "odebrane dane różne od wysłanych");
}

#[tokio::test]
async fn declined_offer_ends_both_sides() {
    let server = server().await;
    let (ola, mut ola_rx) = online(&server, "ola", "haslo").await;
    let (jan, mut jan_rx) = online(&server, "jan", "tajne").await;
    wait_for(&mut jan_rx, "obecność Oli", |e| {
        matches!(e, Event::Presence { jid, availability: Availability::Available, .. } if jid == "ola@hejka.test")
    })
    .await;
    let data = payload(10);
    jan.send(Command::FileSend {
        transfer: OUT,
        to: "ola@hejka.test".into(),
        name: "dane.bin".into(),
        size: 10,
        media_type: None,
    });
    let (sent, recv, got) = run_transfer(&jan, &mut jan_rx, &ola, &mut ola_rx, &data, false).await;
    assert_eq!(sent, Err("Rozmówca odrzucił plik".into()));
    assert_eq!(recv, Err("odrzucony".into()));
    assert!(got.is_empty());
}

#[tokio::test]
async fn offline_peer_cannot_get_a_file() {
    let server = server().await;
    let (jan, mut jan_rx) = online(&server, "jan", "tajne").await;
    jan.send(Command::FileSend {
        transfer: OUT,
        to: "ola@hejka.test".into(),
        name: "x".into(),
        size: 1,
        media_type: None,
    });
    let ev = wait_for(&mut jan_rx, "koniec", |e| {
        matches!(e, Event::FileEnd { .. })
    })
    .await;
    let Event::FileEnd { result, .. } = ev else {
        unreachable!()
    };
    assert!(result.unwrap_err().contains("niedostępny"));
}

/// Udawany nadawca: oferta z kandydatem SOCKS5 wskazującym serwer w teście, który po
/// sprawdzeniu adresu celu wysyła plik.
#[tokio::test]
async fn file_is_received_over_socks5() {
    let server = server().await;
    let (ola, mut ola_rx) = online(&server, "ola", "haslo").await;
    let data = payload(50_000);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let initiator = "eve@hejka.test/nadajnik";
    let responder = "ola@hejka.test/Test";
    let want_dst = hejka_test_dst("s5sid", initiator, responder);
    let sent = data.clone();
    let socks = tokio::spawn(async move {
        let (mut s, _) = listener.accept().await.unwrap();
        let mut hello = [0u8; 3];
        s.read_exact(&mut hello).await.unwrap();
        assert_eq!(hello, [5, 1, 0]);
        s.write_all(&[5, 0]).await.unwrap();
        let mut head = [0u8; 5];
        s.read_exact(&mut head).await.unwrap();
        assert_eq!(&head[..4], &[5, 1, 0, 3]);
        let mut dst = vec![0u8; head[4] as usize + 2];
        s.read_exact(&mut dst).await.unwrap();
        let dst = String::from_utf8(dst[..dst.len() - 2].to_vec()).unwrap();
        assert_eq!(dst, want_dst, "zły adres celu SOCKS5");
        let mut reply = vec![5, 0, 0, 3, dst.len() as u8];
        reply.extend_from_slice(dst.as_bytes());
        reply.extend_from_slice(&[0, 0]);
        s.write_all(&reply).await.unwrap();
        s.write_all(&sent).await.unwrap();
    });
    let offer: Element = format!(
        "<iq xmlns='jabber:client' type='set' id='off1' from='{initiator}' to='{responder}'>
          <jingle xmlns='urn:xmpp:jingle:1' action='session-initiate' sid='s5sid' initiator='{initiator}'>
          <content creator='initiator' name='plik' senders='initiator'>
            <description xmlns='urn:xmpp:jingle:apps:file-transfer:5'>
              <file><name>../../etc/obraz.png</name><size>{}</size></file>
            </description>
            <transport xmlns='urn:xmpp:jingle:transports:s5b:1' sid='s5sid' mode='tcp'>
              <candidate cid='c1' host='127.0.0.1' jid='{initiator}' port='{port}' priority='100' type='direct'/>
            </transport>
          </content></jingle></iq>",
        data.len()
    )
    .parse()
    .unwrap();
    assert_eq!(server.inject("ola", offer), 1);
    let ev = wait_for(&mut ola_rx, "oferta", |e| {
        matches!(e, Event::FileOffer { .. })
    })
    .await;
    let Event::FileOffer { transfer, from, .. } = ev else {
        unreachable!()
    };
    assert_eq!(from, "eve@hejka.test");
    ola.send(Command::FileAnswer {
        transfer,
        accept: true,
    });
    let mut got = Vec::new();
    let result = loop {
        match wait_for(&mut ola_rx, "dane", |e| {
            matches!(e, Event::FileData { .. } | Event::FileEnd { .. })
        })
        .await
        {
            Event::FileData { data, .. } => got.extend(data),
            Event::FileEnd { result, .. } => break result,
            _ => unreachable!(),
        }
    };
    socks.await.unwrap();
    assert_eq!(result, Ok(()));
    assert!(got == data);
}

/// Porcja spoza kolejności i dane od obcego – odrzucone, transfer kończy się błędem.
#[tokio::test]
async fn ibb_out_of_order_data_fails_the_transfer() {
    let server = server().await;
    let (ola, mut ola_rx) = online(&server, "ola", "haslo").await;
    let from = "eve@hejka.test/nadajnik";
    let iq = |id: &str, body: String| -> Element {
        format!("<iq xmlns='jabber:client' type='set' id='{id}' from='{from}' to='ola@hejka.test/Test'>{body}</iq>")
            .parse()
            .unwrap()
    };
    server.inject(
        "ola",
        iq(
            "o1",
            "<jingle xmlns='urn:xmpp:jingle:1' action='session-initiate' sid='ib'>
              <content creator='initiator' name='plik'>
              <description xmlns='urn:xmpp:jingle:apps:file-transfer:5'><file><name>a.txt</name><size>8</size></file></description>
              <transport xmlns='urn:xmpp:jingle:transports:ibb:1' sid='strm' block-size='4096'/>
              </content></jingle>".into(),
        ),
    );
    let Event::FileOffer { transfer, .. } = wait_for(&mut ola_rx, "oferta", |e| {
        matches!(e, Event::FileOffer { .. })
    })
    .await
    else {
        unreachable!()
    };
    ola.send(Command::FileAnswer {
        transfer,
        accept: true,
    });
    tokio::time::sleep(Duration::from_millis(200)).await;
    server.inject(
        "ola",
        iq("o2", "<open xmlns='http://jabber.org/protocol/ibb' sid='strm' block-size='4096' stanza='iq'/>".into()),
    );
    // Obcy z tym samym strumieniem – pomijany (nie jego transfer).
    server.inject(
        "ola",
        "<iq xmlns='jabber:client' type='set' id='x1' from='mallory@hejka.test/a' to='ola@hejka.test/Test'><data xmlns='http://jabber.org/protocol/ibb' sid='strm' seq='0'>QUFBQQ==</data></iq>"
            .parse::<Element>()
            .unwrap(),
    );
    server.inject(
        "ola",
        iq(
            "o3",
            "<data xmlns='http://jabber.org/protocol/ibb' sid='strm' seq='0'>QUFBQQ==</data>"
                .into(),
        ),
    );
    server.inject(
        "ola",
        iq(
            "o4",
            "<data xmlns='http://jabber.org/protocol/ibb' sid='strm' seq='5'>QUFBQQ==</data>"
                .into(),
        ),
    );
    let mut got = 0;
    let result = loop {
        match wait_for(&mut ola_rx, "koniec", |e| {
            matches!(e, Event::FileData { .. } | Event::FileEnd { .. })
        })
        .await
        {
            Event::FileData { data, .. } => got += data.len(),
            Event::FileEnd { result, .. } => break result,
            _ => unreachable!(),
        }
    };
    assert_eq!(got, 4, "tylko porcja z dobrą kolejnością");
    assert_eq!(result, Err("Rozmówca wysłał uszkodzone dane".into()));
}

fn hejka_test_dst(sid: &str, i: &str, r: &str) -> String {
    ring::digest::digest(
        &ring::digest::SHA1_FOR_LEGACY_USE_ONLY,
        format!("{sid}{i}{r}").as_bytes(),
    )
    .as_ref()
    .iter()
    .map(|b| format!("{b:02x}"))
    .collect()
}

/// Starszy Stream Initiation (XEP-0096): oferta z IBB, zgoda, dane, zamknięcie.
#[tokio::test]
async fn si_offer_is_received_over_ibb() {
    let server = server().await;
    let (ola, mut ola_rx) = online(&server, "ola", "haslo").await;
    let iq = |id: &str, body: &str| -> Element {
        format!("<iq xmlns='jabber:client' type='set' id='{id}' from='psi@hejka.test/Psi' to='ola@hejka.test/Test'>{body}</iq>")
            .parse()
            .unwrap()
    };
    server.inject(
        "ola",
        iq(
            "s1",
            "<si xmlns='http://jabber.org/protocol/si' id='si1' profile='http://jabber.org/protocol/si/profile/file-transfer'>
              <file xmlns='http://jabber.org/protocol/si/profile/file-transfer' name='stary.txt' size='6'/>
              <feature xmlns='http://jabber.org/protocol/feature-neg'><x xmlns='jabber:x:data' type='form'>
              <field var='stream-method' type='list-single'>
                <option><value>http://jabber.org/protocol/bytestreams</value></option>
                <option><value>http://jabber.org/protocol/ibb</value></option>
              </field></x></feature></si>",
        ),
    );
    let Event::FileOffer {
        transfer,
        name,
        size,
        ..
    } = wait_for(&mut ola_rx, "oferta", |e| {
        matches!(e, Event::FileOffer { .. })
    })
    .await
    else {
        unreachable!()
    };
    assert_eq!((name.as_str(), size), ("stary.txt", 6));
    ola.send(Command::FileAnswer {
        transfer,
        accept: true,
    });
    tokio::time::sleep(Duration::from_millis(200)).await;
    server.inject(
        "ola",
        iq(
            "s2",
            "<open xmlns='http://jabber.org/protocol/ibb' sid='si1' block-size='4096'/>",
        ),
    );
    server.inject(
        "ola",
        iq(
            "s3",
            "<data xmlns='http://jabber.org/protocol/ibb' sid='si1' seq='0'>SGVq</data>",
        ),
    );
    server.inject(
        "ola",
        iq(
            "s4",
            "<data xmlns='http://jabber.org/protocol/ibb' sid='si1' seq='1'>a2Eh</data>",
        ),
    );
    server.inject(
        "ola",
        iq(
            "s5",
            "<close xmlns='http://jabber.org/protocol/ibb' sid='si1'/>",
        ),
    );
    let mut got = Vec::new();
    let result = loop {
        match wait_for(&mut ola_rx, "koniec", |e| {
            matches!(e, Event::FileData { .. } | Event::FileEnd { .. })
        })
        .await
        {
            Event::FileData { data, .. } => got.extend(data),
            Event::FileEnd { result, .. } => break result,
            _ => unreachable!(),
        }
    };
    assert_eq!(result, Ok(()));
    assert_eq!(got, b"Hejka!");
}
