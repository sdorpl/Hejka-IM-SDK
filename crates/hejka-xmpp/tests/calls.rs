//! Rozmowy głosowe i wideo (etap 10): dzwonienie XEP-0353 i sygnalizacja Jingle RTP między
//! dwoma klientami na serwerze testowym (media robi WebRTC w oknie – tu tylko opisy SDP).

use std::time::Duration;

use hejka_core::account::Secret;
use hejka_core::contact::Availability;
use hejka_xmpp::testserver::TestServer;
use hejka_xmpp::{Command, Config, Event, Handle, Security, Server, spawn};
use tokio::sync::mpsc::UnboundedReceiver;

const WAIT: Duration = Duration::from_secs(10);
const CALL: u32 = 0x8000_0007;

const OFFER: &str = "v=0\r\no=- 1 2 IN IP4 127.0.0.1\r\ns=-\r\nt=0 0\r\na=group:BUNDLE 0\r\n\
m=audio 9 UDP/TLS/RTP/SAVPF 111\r\nc=IN IP4 0.0.0.0\r\na=ice-ufrag:abcd\r\na=ice-pwd:0123456789abcdefghijkl\r\n\
a=fingerprint:sha-256 AA:BB:CC\r\na=setup:actpass\r\na=mid:0\r\na=sendrecv\r\na=rtcp-mux\r\n\
a=rtpmap:111 opus/48000/2\r\na=fmtp:111 minptime=10;useinbandfec=1\r\n";

const ANSWER: &str = "v=0\r\no=- 3 2 IN IP4 127.0.0.1\r\ns=-\r\nt=0 0\r\na=group:BUNDLE 0\r\n\
m=audio 9 UDP/TLS/RTP/SAVPF 111\r\nc=IN IP4 0.0.0.0\r\na=ice-ufrag:wxyz\r\na=ice-pwd:zyxwvutsrqponmlkjihgfe\r\n\
a=fingerprint:sha-256 DD:EE:FF\r\na=setup:active\r\na=mid:0\r\na=sendrecv\r\na=rtcp-mux\r\n\
a=rtpmap:111 opus/48000/2\r\n";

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

async fn ring(jan: &Handle, ola_rx: &mut UnboundedReceiver<Event>, video: bool) -> u32 {
    jan.send(Command::CallStart {
        call: CALL,
        to: "ola@hejka.test".into(),
        video,
    });
    let Event::CallIncoming {
        call,
        from,
        video: v,
    } = wait_for(ola_rx, "dzwoni", |e| {
        matches!(e, Event::CallIncoming { .. })
    })
    .await
    else {
        unreachable!()
    };
    assert_eq!(from, "jan@hejka.test");
    assert_eq!(v, video);
    call
}

#[tokio::test]
async fn call_is_set_up_and_hung_up() {
    let server = server().await;
    let (ola, mut ola_rx) = online(&server, "ola", "haslo").await;
    let (jan, mut jan_rx) = online(&server, "jan", "tajne").await;
    let incoming = ring(&jan, &mut ola_rx, true).await;

    // Serwery STUN/TURN – serwer testowy ich nie ma: pusta lista, nie błąd.
    ola.send(Command::CallServers { call: incoming });
    let Event::CallServers { servers, .. } = wait_for(&mut ola_rx, "serwery", |e| {
        matches!(e, Event::CallServers { .. })
    })
    .await
    else {
        unreachable!()
    };
    assert!(servers.is_empty());

    ola.send(Command::CallAccept { call: incoming });
    wait_for(&mut jan_rx, "odebrano", |e| {
        matches!(e, Event::CallProceed { call: CALL })
    })
    .await;

    jan.send(Command::CallSdp {
        call: CALL,
        sdp: OFFER.into(),
    });
    let Event::CallRemoteSdp { sdp, offer, .. } = wait_for(&mut ola_rx, "oferta", |e| {
        matches!(e, Event::CallRemoteSdp { .. })
    })
    .await
    else {
        unreachable!()
    };
    assert!(offer);
    for want in [
        "a=rtpmap:111 opus/48000/2",
        "a=ice-ufrag:abcd",
        "a=fingerprint:sha-256 AA:BB:CC",
        "a=group:BUNDLE 0",
        "a=fmtp:111 minptime=10;useinbandfec=1",
    ] {
        assert!(sdp.contains(want), "brak {want} w ofercie:\n{sdp}");
    }

    ola.send(Command::CallSdp {
        call: incoming,
        sdp: ANSWER.into(),
    });
    let Event::CallRemoteSdp { sdp, offer, .. } = wait_for(&mut jan_rx, "odpowiedź", |e| {
        matches!(e, Event::CallRemoteSdp { .. })
    })
    .await
    else {
        unreachable!()
    };
    assert!(!offer);
    assert!(sdp.contains("a=setup:active") && sdp.contains("a=ice-ufrag:wxyz"));

    jan.send(Command::CallCandidate {
        call: CALL,
        mid: "0".into(),
        candidate: "candidate:1 1 udp 2122260223 192.0.2.7 40000 typ host generation 0".into(),
    });
    let Event::CallCandidate { mid, candidate, .. } = wait_for(&mut ola_rx, "kandydat", |e| {
        matches!(e, Event::CallCandidate { .. })
    })
    .await
    else {
        unreachable!()
    };
    assert_eq!(mid, "0");
    assert_eq!(
        candidate,
        "candidate:1 1 udp 2122260223 192.0.2.7 40000 typ host generation 0"
    );

    jan.send(Command::CallHangup {
        call: CALL,
        reject: false,
    });
    let Event::CallEnded { reason, .. } = wait_for(&mut ola_rx, "koniec", |e| {
        matches!(e, Event::CallEnded { .. })
    })
    .await
    else {
        unreachable!()
    };
    assert_eq!(reason, "Rozmowa głosowa została zakończona.");
}

#[tokio::test]
async fn rejected_and_retracted_calls_end() {
    let server = server().await;
    let (ola, mut ola_rx) = online(&server, "ola", "haslo").await;
    let (jan, mut jan_rx) = online(&server, "jan", "tajne").await;

    let incoming = ring(&jan, &mut ola_rx, false).await;
    ola.send(Command::CallHangup {
        call: incoming,
        reject: true,
    });
    let Event::CallEnded { reason, .. } = wait_for(&mut jan_rx, "odrzucona", |e| {
        matches!(e, Event::CallEnded { .. })
    })
    .await
    else {
        unreachable!()
    };
    assert_eq!(reason, "Rozmowa głosowa została odrzucona.");

    // Jan dzwoni jeszcze raz i się rozmyśla przed odebraniem.
    ring(&jan, &mut ola_rx, false).await;
    jan.send(Command::CallHangup {
        call: CALL,
        reject: false,
    });
    let Event::CallEnded { reason, .. } = wait_for(&mut ola_rx, "wycofana", |e| {
        matches!(e, Event::CallEnded { .. })
    })
    .await
    else {
        unreachable!()
    };
    assert!(reason.contains("wycofał"), "{reason}");
}

#[tokio::test]
async fn propose_from_stranger_without_media_is_ignored() {
    let server = server().await;
    let (_ola, mut ola_rx) = online(&server, "ola", "haslo").await;
    let bad: tokio_xmpp::minidom::Element =
        "<message xmlns='jabber:client' type='chat' from='x@hejka.test/a' to='ola@hejka.test'>\
        <propose xmlns='urn:xmpp:jingle-message:0' id='p1'/></message>"
            .parse()
            .unwrap();
    server.inject("ola", bad);
    let good: tokio_xmpp::minidom::Element = "<message xmlns='jabber:client' type='chat' from='x@hejka.test/a' to='ola@hejka.test'>\
        <propose xmlns='urn:xmpp:jingle-message:0' id='p2'><description xmlns='urn:xmpp:jingle:apps:rtp:1' media='audio'/></propose></message>"
        .parse()
        .unwrap();
    server.inject("ola", good);
    let Event::CallIncoming { video, from, .. } = wait_for(&mut ola_rx, "dzwoni", |e| {
        matches!(e, Event::CallIncoming { .. })
    })
    .await
    else {
        unreachable!()
    };
    assert_eq!(from, "x@hejka.test");
    assert!(!video);
}
