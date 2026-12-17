//! Serwer XMPP do testów i pokazów (bez TLS, tylko 127.0.0.1).
//!
//! Użycie: hejka-xmpp-testserver [--port N] [--domain D] [--user nazwa:hasło]... [--contact nazwa:jid[:Grupa]]... [--captcha]
//!        [--room nazwa:Tytuł]... [--roster N]
//! Bez `--user`: konta `jan`/`jan` i `ola`/`ola` (domena `hejka.test`), wzajemnie na listach.
//! Bez `--room`: stały pokój `ogolny@muc.<domena>` („Ogólny”).
//! `--roster N` (test wydajności, do 20 000): pierwsze konto dostaje N dodatkowych kontaktów
//! `kontakt00001@<domena>` w 20 grupach; polecenia ze standardowego wejścia, jedno w wierszu:
//! `online N` – N pierwszych kontaktów dostępnych naraz, `burst N` – N obecności ze zmienionym stanem
//! i opisem, `offline N` – N niedostępnych. Każde polecenie wypisuje czas wysłania (ms od 1970).
//! Zawsze (także bez `--roster`): `cut nazwa` – zerwanie połączeń konta z sesją czekającą na
//! wznowienie (XEP-0198; jak telefon uśpiony bez sieci), `pushes nazwa` – wysłane powiadomienia push
//! (XEP-0357; bramka `push.<domena>` wywołuje adres UnifiedPush z `enable`).

use std::io::BufRead;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use hejka_xmpp::testserver::TestServer;
use tokio_xmpp::jid::Jid;
use tokio_xmpp::minidom::Element;
use tokio_xmpp::parsers::presence::{Presence, Show, Type as PresenceType};

/// Najwięcej kontaktów z `--roster` (test wydajności).
const ROSTER_MAX: usize = 20_000;

#[tokio::main]
async fn main() {
    if let Err(e) = run().await {
        eprintln!("hejka-xmpp-testserver: {e}");
        std::process::exit(1);
    }
}

async fn run() -> Result<(), String> {
    let mut port: u16 = 15222;
    let mut domain = "hejka.test".to_owned();
    let mut users: Vec<(String, String)> = Vec::new();
    let mut contacts: Vec<(String, String, Option<String>)> = Vec::new();
    let mut rooms: Vec<(String, String)> = Vec::new();
    let mut captcha = false;
    let mut roster = 0usize;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        let mut value = || args.next().ok_or(format!("brak wartości dla {arg}"));
        match arg.as_str() {
            // Rejestracja konta i w bramce GG z obrazkiem do przepisania (odpowiedź „hejka”).
            "--captcha" => captcha = true,
            "--port" => port = value()?.parse().map_err(|_| "zły port".to_owned())?,
            "--domain" => domain = value()?,
            "--user" => {
                let v = value()?;
                let (u, p) = v.split_once(':').ok_or("--user nazwa:hasło")?;
                users.push((u.to_owned(), p.to_owned()));
            }
            "--contact" => {
                let v = value()?;
                let mut it = v.splitn(3, ':');
                let (Some(u), Some(j)) = (it.next(), it.next()) else {
                    return Err("--contact nazwa:jid[:Grupa]".into());
                };
                contacts.push((u.to_owned(), j.to_owned(), it.next().map(str::to_owned)));
            }
            "--room" => {
                let v = value()?;
                let (n, t) = v.split_once(':').ok_or("--room nazwa:Tytuł")?;
                rooms.push((n.to_owned(), t.to_owned()));
            }
            "--roster" => {
                roster = value()?
                    .parse()
                    .map_err(|_| "zła liczba kontaktów".to_owned())?;
                if roster > ROSTER_MAX {
                    return Err(format!("--roster: najwyżej {ROSTER_MAX}"));
                }
            }
            _ => return Err(format!("nieznana opcja {arg}")),
        }
    }
    if users.is_empty() {
        users = vec![("jan".into(), "jan".into()), ("ola".into(), "ola".into())];
        contacts = vec![
            (
                "jan".into(),
                format!("ola@{domain}"),
                Some("Znajomi".into()),
            ),
            (
                "ola".into(),
                format!("jan@{domain}"),
                Some("Znajomi".into()),
            ),
        ];
    }
    if rooms.is_empty() {
        rooms.push(("ogolny".into(), "Ogólny".into()));
    }
    let server = TestServer::start_on(SocketAddr::from(([127, 0, 0, 1], port)), &domain)
        .await
        .map_err(|e| e.to_string())?;
    for (u, p) in &users {
        server.add_user(u, p);
    }
    for (u, j, g) in &contacts {
        let groups: Vec<&str> = g.iter().map(String::as_str).collect();
        server.add_contact(u, j, None, &groups);
    }
    for (n, t) in &rooms {
        server.add_room(n, t);
    }
    server.require_captcha(captcha);
    let owner = users.first().map(|(u, _)| u.clone()).unwrap_or_default();
    for i in 1..=roster {
        let jid = format!("{}@{domain}", perf_local(i));
        let name = format!("Kontakt {i}");
        server.add_contact(
            &owner,
            &jid,
            Some(&name),
            &[&format!("Grupa {}", i % 20 + 1)],
        );
    }
    println!("Serwer testowy XMPP: {} (domena {domain})", server.addr());
    let server = Arc::new(server);
    {
        let (server, domain) = (Arc::clone(&server), domain.clone());
        std::thread::spawn(move || perf_commands(&server, &owner, &domain, roster));
    }
    tokio::signal::ctrl_c().await.map_err(|e| e.to_string())?;
    Ok(())
}

fn perf_local(i: usize) -> String {
    format!("kontakt{i:05}")
}

/// Polecenia testu wydajności ze standardowego wejścia (zob. opis programu).
fn perf_commands(server: &TestServer, owner: &str, domain: &str, roster: usize) {
    let mut round = 0usize;
    for line in std::io::stdin().lock().lines() {
        let Ok(line) = line else { break };
        let mut it = line.split_whitespace();
        match (it.next(), it.next()) {
            (Some("cut"), Some(name)) => {
                println!("cut {name}: {}", server.cut(name, true));
                continue;
            }
            (Some("pushes"), Some(name)) => {
                println!("pushes {name}: {:?}", server.pushes(name));
                continue;
            }
            _ => {}
        }
        let mut it = line.split_whitespace();
        let (Some(cmd), Some(n)) = (it.next(), it.next().and_then(|n| n.parse::<usize>().ok()))
        else {
            continue;
        };
        round += 1;
        let n = n.min(roster);
        let ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis())
            .unwrap_or(0);
        let mut sent = 0;
        for i in 1..=n {
            let Ok(from) = format!("{}@{domain}/perf", perf_local(i)).parse::<Jid>() else {
                continue;
            };
            let mut p = Presence::new(PresenceType::None).with_from(from);
            match cmd {
                "online" => p.set_status(String::new(), format!("Opis kontaktu {i}")),
                "burst" => {
                    p.show = Some(
                        [Show::Away, Show::Xa, Show::Dnd, Show::Chat][(i + round) % 4].clone(),
                    );
                    p.set_status(String::new(), format!("Zmiana {round} kontaktu {i}"));
                }
                "offline" => p.type_ = PresenceType::Unavailable,
                _ => break,
            }
            if server.inject(owner, Element::from(p)) > 0 {
                sent += 1;
            }
        }
        println!("perf {cmd} {n}: wysłano {sent} o {ms}");
    }
}
