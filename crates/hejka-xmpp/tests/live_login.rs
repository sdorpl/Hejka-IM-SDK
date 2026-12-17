//! Logowanie na prawdziwy serwer – tylko na żądanie (`--ignored`), dane z otoczenia:
//! `HEJKA_LIVE_JID`, `HEJKA_LIVE_PASSWORD` (hasło nie trafia do repozytorium ani do logów).
//! Sprawdza samo logowanie (TLS, SASL, związanie zasobu „Test”) i rozłącza się.

use std::time::Duration;

use hejka_core::account::Secret;
use hejka_xmpp::{Command, Config, Event, Security, Server, spawn};

#[tokio::test]
#[ignore = "prawdziwy serwer – tylko ręcznie"]
async fn live_login() {
    let (Ok(jid), Ok(password)) = (
        std::env::var("HEJKA_LIVE_JID"),
        std::env::var("HEJKA_LIVE_PASSWORD"),
    ) else {
        return;
    };
    let cfg = Config {
        jid: jid.clone(),
        password: Secret::new(password).unwrap(),
        resource: "Test".into(),
        priority: -1,
        server: Server::Auto,
        security: Security::StartTls,
        network: Default::default(),
        roster: None,
    };
    let (h, mut rx) = spawn(cfg).unwrap();
    let online = tokio::time::timeout(Duration::from_secs(40), async {
        while let Some(ev) = rx.recv().await {
            match ev {
                Event::Online { jid } => return Ok(jid),
                Event::AuthFailed { reason } | Event::Retrying { reason, .. } => {
                    return Err(reason);
                }
                _ => {}
            }
        }
        Err("kanał zamknięty".to_owned())
    })
    .await
    .expect("brak odpowiedzi serwera");
    h.send(Command::Disconnect);
    let bound = online.unwrap_or_else(|e| panic!("{jid}: {e}"));
    println!("zalogowano: {bound}");
}
