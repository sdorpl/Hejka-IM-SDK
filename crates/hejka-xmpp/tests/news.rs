//! Źródła powiadomień (etap 10): sprawdzenie skrzynki IMAP na udawanym serwerze (na tym
//! komputerze, bez szyfrowania – tylko tak wolno w testach).

use hejka_core::account::Secret;
use hejka_xmpp::news::{Mailbox, check_mail};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

/// Serwer IMAP z gotowymi odpowiedziami; zwraca polecenia, które dostał (bez hasła w treści).
async fn fake_imap(listener: tokio::net::TcpListener, password_ok: bool) -> Vec<String> {
    let (s, _) = listener.accept().await.unwrap();
    let (r, mut w) = s.into_split();
    let mut r = BufReader::new(r);
    w.write_all(b"* OK IMAP4rev1 gotowy\r\n").await.unwrap();
    let mut seen = Vec::new();
    let mut line = String::new();
    loop {
        line.clear();
        if r.read_line(&mut line).await.unwrap() == 0 {
            break;
        }
        let (tag, cmd) = line
            .trim_end()
            .split_once(' ')
            .unwrap_or((line.trim_end(), ""));
        let verb = cmd
            .split(' ')
            .next()
            .unwrap_or_default()
            .to_ascii_uppercase();
        seen.push(if verb == "LOGIN" {
            "LOGIN".into()
        } else {
            cmd.to_owned()
        });
        let reply = match verb.as_str() {
            "STARTTLS" => format!("{tag} BAD STARTTLS niedostępne\r\n"),
            "LOGIN" if !password_ok => format!("{tag} NO [AUTHENTICATIONFAILED] złe hasło\r\n"),
            "LOGIN" => format!("{tag} OK zalogowano\r\n"),
            "EXAMINE" => format!(
                "* FLAGS (\\Seen)\r\n* 3 EXISTS\r\n* 0 RECENT\r\n* OK [UIDVALIDITY 7] ok\r\n{tag} OK [READ-ONLY] gotowe\r\n"
            ),
            "UID" if cmd.to_ascii_uppercase().starts_with("UID SEARCH") => {
                format!("* SEARCH 4 5 6\r\n{tag} OK szukanie\r\n")
            }
            "UID" => format!(
                "* 2 FETCH (UID 5 INTERNALDATE \"13-Dec-2026 10:00:00 +0000\" ENVELOPE (\"Sun, 13 Dec 2026 10:00:00 +0000\" \"=?UTF-8?B?WmHFvMOzxYLEhw==?=\" ((\"Ola\" NIL \"ola\" \"example.org\")) NIL NIL NIL NIL NIL NIL \"<a@x>\"))\r\n\
                 * 3 FETCH (UID 6 INTERNALDATE \"13-Dec-2026 11:00:00 +0000\" ENVELOPE (NIL NIL ((NIL NIL \"jan\" \"example.org\")) NIL NIL NIL NIL NIL NIL NIL))\r\n\
                 {tag} OK pobrano\r\n"
            ),
            "LOGOUT" => format!("* BYE do widzenia\r\n{tag} OK\r\n"),
            _ => format!("{tag} BAD nieznane\r\n"),
        };
        w.write_all(reply.as_bytes()).await.unwrap();
        if verb == "LOGOUT" || (verb == "LOGIN" && !password_ok) {
            break;
        }
    }
    seen
}

fn mailbox(port: u16) -> Mailbox {
    Mailbox {
        host: "127.0.0.1".into(),
        port,
        tls: false,
        user: "jan".into(),
        password: Secret::new("tajne-haslo".into()).unwrap(),
        allow_plain_local: true,
    }
}

#[tokio::test]
async fn new_unseen_mail_after_last_uid() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let server = tokio::spawn(fake_imap(listener, true));
    let r = check_mail(&mailbox(port), Some((7, 4))).await.unwrap();
    let cmds = server.await.unwrap();
    assert_eq!(r.validity, 7);
    assert_eq!(r.unseen, 3);
    assert_eq!(r.new.len(), 2);
    assert_eq!(r.new[0].uid, 5);
    assert_eq!(r.new[0].subject, "Zażółć");
    assert_eq!(r.new[0].from, "Ola");
    assert_eq!(r.new[1].subject, "(bez tematu)");
    assert_eq!(r.new[1].from, "jan@example.org");
    // Tylko odczyt i tylko nowsze niż ostatni znany UID; hasło nie wraca w poleceniach.
    assert!(cmds.iter().any(|c| c.starts_with("EXAMINE")));
    assert!(cmds.iter().any(|c| c.contains("FETCH 5,6")), "{cmds:?}");
    assert!(!cmds.iter().any(|c| c.contains("tajne-haslo")));
}

#[tokio::test]
async fn bad_password_is_reported_without_it() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let server = tokio::spawn(fake_imap(listener, false));
    let e = check_mail(&mailbox(port), None).await.unwrap_err();
    server.await.unwrap();
    assert_eq!(e, "Serwer pocztowy odrzucił twój login lub hasło.");
}

#[tokio::test]
async fn plain_connection_needs_local_test_permission() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let _server = tokio::spawn(fake_imap(listener, true));
    let mut m = mailbox(port);
    m.allow_plain_local = false;
    let e = check_mail(&m, None).await.unwrap_err();
    assert!(e.contains("STARTTLS"), "{e}");
}
