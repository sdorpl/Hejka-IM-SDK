//! Sesja z prawdziwym modułem WASM – przykładową wtyczką „Przekaźnik” (`crates/hejka-net-demo`,
//! budowana do WASM na potrzeby testu) – i serwerem testowym w tym pliku: serwer wysyła
//! wtyczce akcje wierszami JSON i widzi każde zdarzenie programu, więc testy sprawdzają
//! całe API 1 i 2 po stronie hosta bez kodu żadnej prawdziwej sieci.

use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::net::TcpListener;
use tokio::sync::mpsc::UnboundedReceiver;

use super::*;

/// Moduł `hejka_net_demo.wasm` – budowany raz, w osobnym katalogu (bez blokady głównego `target`).
fn demo_module() -> Arc<Vec<u8>> {
    static MODULE: OnceLock<Arc<Vec<u8>>> = OnceLock::new();
    MODULE
        .get_or_init(|| {
            let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
            let target = root.join("target/wasm-test");
            let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".into());
            let status = std::process::Command::new(cargo)
                .current_dir(&root)
                .args(["build", "-q", "-p", "hejka-net-demo", "--release"])
                .args(["--target", "wasm32-unknown-unknown", "--target-dir"])
                .arg(&target)
                .status()
                .expect("cargo");
            assert!(
                status.success(),
                "budowa hejka-net-demo do WASM (potrzebny cel: rustup target add wasm32-unknown-unknown)"
            );
            let path = target.join("wasm32-unknown-unknown/release/hejka_net_demo.wasm");
            Arc::new(std::fs::read(path).expect("hejka_net_demo.wasm"))
        })
        .clone()
}

/// Usługi programu w teście: zapisane powiadomienia i dane wtyczki w pamięci.
#[derive(Default)]
struct TestHost {
    notes: Mutex<Vec<(String, String)>>,
    data: Mutex<HashMap<String, String>>,
    /// Okna wtyczki (`None` – zamknięcie).
    dialogs: Mutex<Vec<Option<Value>>>,
    /// Zaczepy: zgłoszone nazwy i wysłane wiadomości.
    hooks: Mutex<Vec<String>>,
    hook_sent: Mutex<Vec<(String, Value)>>,
    /// Hasła zapisane akcją `account-password`.
    passwords: Mutex<Vec<String>>,
    /// Obrazki z wiadomości: nazwa nadana przez rdzeń i rozmiar.
    images: Mutex<Vec<(String, usize)>>,
    /// Pliki: zgłoszone (numer, od kogo, nazwa, rozmiar), odebrane bajty, końce transferów.
    offers: Mutex<Vec<(u32, String, String, u64)>>,
    received: Mutex<HashMap<u32, Vec<u8>>>,
    ends: Mutex<Vec<(u32, Result<(), String>)>>,
    /// Pliki użytkownika: zapisy (prośba, nazwa, tekst) i okna wyboru (prośba, tytuł).
    saves: Mutex<Vec<(u32, String, String)>>,
    opens: Mutex<Vec<(u32, String)>>,
    /// Strony i okna programu otwarte przez wtyczkę.
    shown: Mutex<Vec<Open>>,
    /// Pliki z odnośników `media`: od kogo, nazwa, treść.
    media: Mutex<Vec<(String, String, Vec<u8>)>>,
}

/// Treść wysyłanego pliku w teście (`file_read`).
const OUTGOING: &[u8] = b"zawartosc wysylanego pliku";

impl PluginHost for TestHost {
    fn news(&self, name: &str, args: &Value) -> Result<(), String> {
        self.notes
            .lock()
            .unwrap()
            .push((name.to_owned(), args.to_string()));
        Ok(())
    }

    fn notify(&self, title: &str, text: &str) -> Result<(), String> {
        self.notes
            .lock()
            .unwrap()
            .push((title.to_owned(), text.to_owned()));
        Ok(())
    }
    fn storage_get(&self, key: &str) -> Result<Option<String>, String> {
        Ok(self.data.lock().unwrap().get(key).cloned())
    }
    fn storage_set(&self, key: &str, value: Option<String>) -> Result<(), String> {
        let mut d = self.data.lock().unwrap();
        match value {
            Some(v) => d.insert(key.to_owned(), v),
            None => d.remove(key),
        };
        Ok(())
    }
    fn account_password(&self, password: Secret) -> Result<(), String> {
        self.passwords
            .lock()
            .unwrap()
            .push(password.expose().to_owned());
        Ok(())
    }
    fn save_image(&self, name: &str, data: &[u8]) -> Result<(), String> {
        assert!(hejka_core::media::is_chat_image_name(name), "{name}");
        self.images
            .lock()
            .unwrap()
            .push((name.to_owned(), data.len()));
        Ok(())
    }
    fn chat_media(&self, from: &str, name: &str, data: &[u8]) -> Result<(), String> {
        self.media
            .lock()
            .unwrap()
            .push((from.to_owned(), name.to_owned(), data.to_vec()));
        Ok(())
    }
    fn file_offer(&self, transfer: u32, from: &str, name: &str, size: u64) -> Result<(), String> {
        self.offers
            .lock()
            .unwrap()
            .push((transfer, from.to_owned(), name.to_owned(), size));
        Ok(())
    }
    fn file_data(&self, transfer: u32, data: &[u8]) -> Result<(), String> {
        self.received
            .lock()
            .unwrap()
            .entry(transfer)
            .or_default()
            .extend_from_slice(data);
        Ok(())
    }
    fn open(&self, target: &Open) -> Result<(), String> {
        self.shown.lock().unwrap().push(target.clone());
        Ok(())
    }
    fn file_read(&self, _transfer: u32, offset: u64, max: usize) -> Result<Vec<u8>, String> {
        let start = (offset as usize).min(OUTGOING.len());
        Ok(OUTGOING[start..(start + max).min(OUTGOING.len())].to_vec())
    }
    fn file_end(&self, transfer: u32, result: Result<(), String>) {
        self.ends.lock().unwrap().push((transfer, result));
    }
    fn hook_register(&self, name: &str) -> Result<(), String> {
        self.hooks.lock().unwrap().push(name.to_owned());
        Ok(())
    }
    fn hook_send(&self, name: &str, data: Value) -> Result<usize, String> {
        self.hook_sent.lock().unwrap().push((name.to_owned(), data));
        Ok(1)
    }
    fn save_file(&self, request: u32, name: &str, text: &str) -> Result<(), String> {
        self.saves
            .lock()
            .unwrap()
            .push((request, name.into(), text.into()));
        Ok(())
    }
    fn open_file(&self, request: u32, title: &str) -> Result<(), String> {
        self.opens.lock().unwrap().push((request, title.into()));
        Ok(())
    }
    fn dialog(&self, dialog: Option<&Dialog>) -> Result<(), String> {
        self.dialogs
            .lock()
            .unwrap()
            .push(dialog.map(|d| d.view.clone()));
        Ok(())
    }
}

fn config(api: u64, server: Option<(String, u16)>) -> Config {
    Config {
        plugin: "demo".into(),
        name: "Przekaźnik".into(),
        version: "1.0".into(),
        module: demo_module(),
        domain: "demo".into(),
        login: "ja".into(),
        password: Secret::new("tajne".into()).unwrap(),
        server,
        allow: Vec::new(),
        network: Network::default(),
        settings: json!({}),
        limits: Limits::default(),
        api,
        http: Vec::new(),
        http_plain: Vec::new(),
        directory: None,
        host: None,
        description_limit: None,
        features: Vec::new(),
        lan: Vec::new(),
        conversation: Vec::new(),
        http_test: None,
        headers: Vec::new(),
        store: None,
    }
}

/// Serwer testowy: wiersze od wtyczki (zdarzenia programu) i nadajnik wierszy do wtyczki.
struct Peer {
    lines: UnboundedReceiver<Value>,
    out: mpsc::UnboundedSender<Value>,
}

impl Peer {
    async fn start() -> (u16, tokio::sync::oneshot::Receiver<Peer>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let (ready, peer) = tokio::sync::oneshot::channel();
        tokio::spawn(async move {
            let (sock, _) = listener.accept().await.unwrap();
            let (rd, mut wr) = sock.into_split();
            let (in_tx, lines) = mpsc::unbounded_channel();
            let (out, mut out_rx) = mpsc::unbounded_channel::<Value>();
            let _ = ready.send(Peer { lines, out });
            tokio::spawn(async move {
                while let Some(v) = out_rx.recv().await {
                    let mut t = v.to_string();
                    t.push('\n');
                    if wr.write_all(t.as_bytes()).await.is_err() {
                        return;
                    }
                }
            });
            let mut rd = BufReader::new(rd).lines();
            while let Ok(Some(l)) = rd.next_line().await {
                if let Ok(v) = serde_json::from_str::<Value>(&l) {
                    let _ = in_tx.send(v);
                }
            }
        });
        (port, peer)
    }

    fn act(&self, name: &str, args: Value) {
        self.out
            .send(json!({ "action": name, "args": args }))
            .unwrap();
    }

    /// Następne zdarzenie programu o tej nazwie (inne pomija).
    async fn event(&mut self, name: &str) -> Value {
        loop {
            let v = tokio::time::timeout(Duration::from_secs(10), self.lines.recv())
                .await
                .unwrap_or_else(|_| panic!("zdarzenie „{name}” w 10 s"))
                .expect("połączenie");
            if v["event"] == name {
                return v["data"].clone();
            }
        }
    }
}

async fn next(rx: &mut UnboundedReceiver<Event>) -> Event {
    tokio::time::timeout(Duration::from_secs(10), rx.recv())
        .await
        .expect("zdarzenie w 10 s")
        .expect("kanał otwarty")
}

/// Czeka na zdarzenie spełniające warunek (inne pomija).
async fn until(rx: &mut UnboundedReceiver<Event>, f: impl Fn(&Event) -> bool) -> Event {
    loop {
        let e = next(rx).await;
        if f(&e) {
            return e;
        }
    }
}

/// Sesja połączona z serwerem testowym (po `connect` i „online”).
async fn online(mut cfg: Config) -> (Handle, UnboundedReceiver<Event>, Peer) {
    let (port, peer) = Peer::start().await;
    cfg.server = Some(("127.0.0.1".into(), port));
    let (handle, mut rx) = spawn(cfg).unwrap();
    assert_eq!(next(&mut rx).await, Event::Connecting);
    let mut peer = peer.await.unwrap();
    let c = peer.event("connect").await;
    assert_eq!(
        (c["login"].as_str(), c["password"].as_str()),
        (Some("ja"), Some("tajne"))
    );
    peer.act("connection", json!({ "state": "online" }));
    assert_eq!(
        until(&mut rx, |e| matches!(e, Event::Online { .. })).await,
        Event::Online {
            jid: "ja@demo".into()
        }
    );
    (handle, rx, peer)
}

#[tokio::test(flavor = "multi_thread")]
async fn api1_session_end_to_end() {
    let (handle, mut rx, mut peer) = online(config(1, None)).await;
    peer.act(
        "roster",
        json!({ "contacts": [
            { "id": "ala", "name": "Ala <b>", "groups": ["Znajomi", "Znajomi"] },
            { "id": "zły@adres" },
            { "id": "ala", "name": "powtórka" },
        ] }),
    );
    let Event::Roster(list) = until(&mut rx, |e| matches!(e, Event::Roster(_))).await else {
        unreachable!()
    };
    assert_eq!(list.len(), 1);
    assert_eq!(list[0].jid, "ala@demo");
    assert_eq!(list[0].groups, vec!["Znajomi".to_owned()]);
    peer.act(
        "presence",
        json!({ "id": "ala", "status": "busy", "description": "na zebraniu" }),
    );
    assert!(matches!(
        until(&mut rx, |e| matches!(e, Event::Presence { .. })).await,
        Event::Presence { availability: Availability::Busy, ref status, .. } if status == "na zebraniu"
    ));
    handle.send(Command::SendMessage {
        to: "ala@demo/zasob".into(),
        body: "Hej".into(),
        id: None,
    });
    let m = peer.event("send-message").await;
    assert_eq!(
        (m["to"].as_str(), m["body"].as_str()),
        (Some("ala"), Some("Hej"))
    );
    // API 1: akcje API 2 (tu – zmiana jednego kontaktu) są pomijane, a funkcje list – komunikat.
    peer.act("roster-update", json!({ "id": "bob" }));
    peer.act(
        "message",
        json!({ "from": "ala", "body": "Odp", "time": 1_000_000_000 }),
    );
    let m = until(&mut rx, |e| {
        matches!(e, Event::Message { .. } | Event::RosterChanged { .. })
    })
    .await;
    assert!(
        matches!(m, Event::Message { ref body, sent: None, .. } if body == "Odp"),
        "{m:?}"
    );
    handle.send(Command::AddContact {
        jid: "bob@demo".into(),
        name: None,
        groups: Vec::new(),
    });
    assert!(matches!(
        until(&mut rx, |e| matches!(e, Event::Error(_))).await,
        Event::Error(t) if t.contains("nie jest jeszcze dostępna")
    ));
    handle.send(Command::SetPresence {
        availability: Availability::Invisible,
        status: String::new(),
    });
    assert!(matches!(
        until(&mut rx, |e| matches!(e, Event::Error(_))).await,
        Event::Error(t) if t.contains("Niewidoczny")
    ));
    // Adres spoza sieci – błąd, sesja trwa.
    handle.send(Command::SendMessage {
        to: "ktos@example.org".into(),
        body: "x".into(),
        id: None,
    });
    assert!(matches!(
        until(&mut rx, |e| matches!(e, Event::Error(_))).await,
        Event::Error(t) if t.contains("example.org")
    ));
    handle.send(Command::Disconnect);
    until(&mut rx, |e| *e == Event::Closed).await;
    peer.event("disconnect").await;
}

#[tokio::test(flavor = "multi_thread")]
async fn api2_program_to_plugin() {
    let (handle, mut rx, mut peer) = online(config(2, None)).await;
    handle.send(Command::AddContact {
        jid: "bob@demo".into(),
        name: Some("Bob".into()),
        groups: vec!["Praca".into()],
    });
    let d = peer.event("contact-add").await;
    assert_eq!(
        (d["id"].as_str(), d["name"].as_str()),
        (Some("bob"), Some("Bob"))
    );
    assert_eq!(d["groups"], json!(["Praca"]));
    handle.send(Command::UpdateContact {
        jid: "bob@demo".into(),
        name: None,
        groups: Vec::new(),
    });
    assert_eq!(peer.event("contact-update").await["id"], "bob");
    handle.send(Command::SetBlocked {
        jids: vec!["bob@demo".into(), "x@example.org".into(), "eve@demo".into()],
        block: true,
    });
    assert_eq!(
        peer.event("contact-block").await,
        json!({ "id": "bob", "block": true })
    );
    assert_eq!(peer.event("contact-block").await["id"], "eve");
    handle.send(Command::RemoveContact {
        jid: "bob@demo".into(),
    });
    assert_eq!(peer.event("contact-remove").await["id"], "bob");
    handle.send(Command::Authorize {
        jid: "eve@demo".into(),
        grant: false,
    });
    assert_eq!(
        peer.event("auth-reply").await,
        json!({ "id": "eve", "grant": false })
    );
    handle.send(Command::RequestAuthorization {
        jid: "eve@demo".into(),
    });
    assert_eq!(peer.event("auth-request").await["id"], "eve");
    handle.send(Command::SetPresence {
        availability: Availability::Invisible,
        status: "cicho".into(),
    });
    assert_eq!(
        peer.event("set-status").await,
        json!({ "status": "invisible", "description": "cicho" })
    );
    handle.send(Command::FetchAvatar {
        jid: "eve@demo".into(),
        hash: "ab".repeat(20),
        pep: false,
    });
    assert_eq!(peer.event("avatar-get").await["id"], "eve");
    handle.send(Command::RequestBlocklist);
    peer.event("blocklist-get").await;
    // Polecenie i ustawienia – inne nazwy zdarzeń z programu nie przechodzą.
    handle.send(Command::Plugin {
        name: "socket-data".into(),
        data: json!({}),
    });
    handle.send(Command::Plugin {
        name: "command".into(),
        data: json!({ "command": "katalog" }),
    });
    assert_eq!(peer.event("command").await["command"], "katalog");
    // Zła nazwa nie dotarła przed poleceniem.
    assert!(peer.lines.try_recv().is_err());
    handle.send(Command::Disconnect);
    until(&mut rx, |e| *e == Event::Closed).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn api2_plugin_to_program() {
    let host = Arc::new(TestHost::default());
    let mut cfg = config(2, None);
    cfg.host = Some(host.clone());
    let (handle, mut rx, mut peer) = online(cfg).await;
    peer.act(
        "roster-update",
        json!({ "id": "ala", "name": "Ala", "groups": ["Rodzina"] }),
    );
    match until(&mut rx, |e| matches!(e, Event::RosterChanged { .. })).await {
        Event::RosterChanged {
            jid,
            contact: Some(c),
        } => assert_eq!(
            (jid.as_str(), c.groups),
            ("ala@demo", vec!["Rodzina".to_owned()])
        ),
        e => panic!("{e:?}"),
    }
    peer.act("roster-remove", json!({ "id": "ala" }));
    assert_eq!(
        until(&mut rx, |e| matches!(e, Event::RosterChanged { .. })).await,
        Event::RosterChanged {
            jid: "ala@demo".into(),
            contact: None
        }
    );
    peer.act(
        "auth-request",
        json!({ "from": "eve", "nick": "  Ewa\u{0} " }),
    );
    assert_eq!(
        until(&mut rx, |e| matches!(e, Event::AuthorizationRequest { .. })).await,
        Event::AuthorizationRequest {
            from: "eve@demo".into(),
            nick: Some("Ewa".into())
        }
    );
    // Wiadomość z innego urządzenia, zaległa z czasem i z czasem spoza zakresu.
    peer.act(
        "message",
        json!({ "sent": true, "to": "eve", "body": "Z telefonu" }),
    );
    assert!(matches!(
        until(&mut rx, |e| matches!(e, Event::MessageSent { .. })).await,
        Event::MessageSent { ref to, ref body, .. } if to == "eve@demo" && body == "Z telefonu"
    ));
    peer.act(
        "message",
        json!({ "from": "eve", "body": "Zaległa", "time": 1_700_000_000 }),
    );
    assert!(matches!(
        until(&mut rx, |e| matches!(e, Event::Message { .. })).await,
        Event::Message {
            sent: Some(1_700_000_000),
            ..
        }
    ));
    peer.act(
        "message",
        json!({ "from": "eve", "body": "Z przyszłości", "time": 9_999_999_999i64 }),
    );
    assert!(matches!(
        until(&mut rx, |e| matches!(e, Event::Message { .. })).await,
        Event::Message { sent: None, .. }
    ));
    peer.act("blocklist", json!({ "ids": ["eve", "zły@x"] }));
    assert_eq!(
        until(&mut rx, |e| matches!(e, Event::Blocklist(_))).await,
        Event::Blocklist(vec!["eve@demo".into()])
    );
    // Awatar: obrazek sprawdzony, skrót liczony przez program; nie-obrazek – odrzucony.
    peer.act(
        "avatar",
        json!({ "id": "eve", "data": B64.encode("nie obrazek") }),
    );
    let png = b"\x89PNG\r\n\x1a\nreszta".to_vec();
    peer.act("avatar", json!({ "id": "eve", "data": B64.encode(&png) }));
    assert_eq!(
        until(&mut rx, |e| matches!(e, Event::Avatar { .. })).await,
        Event::Avatar {
            jid: "eve@demo".into(),
            hash: hejka_xmpp::sha1_hex(&png),
            data: png.clone()
        }
    );
    peer.act(
        "avatar-hint",
        json!({ "id": "eve", "hash": "AB".repeat(20) }),
    );
    assert!(matches!(
        until(&mut rx, |e| matches!(e, Event::AvatarHint { .. })).await,
        Event::AvatarHint { hash: Some(h), .. } if h == "ab".repeat(20)
    ));
    // Wersja awatara (sieć bez skrótów obrazków): klucz z adresu i wersji, ten sam przy
    // obrazku – program pobiera tylko po zmianie wersji. Zła wersja – odrzucona.
    peer.act("avatar-hint", json!({ "id": "eve", "version": "z ła" }));
    peer.act(
        "avatar-hint",
        json!({ "id": "eve", "version": "1700000000" }),
    );
    let key = avatar_key("eve@demo", "1700000000");
    assert_ne!(key, avatar_key("eve@demo", "1700000001"));
    assert_eq!(
        until(&mut rx, |e| matches!(e, Event::AvatarHint { .. })).await,
        Event::AvatarHint {
            jid: "eve@demo".into(),
            hash: Some(key.clone()),
            pep: false
        }
    );
    handle.send(Command::FetchAvatar {
        jid: "eve@demo".into(),
        hash: key.clone(),
        pep: false,
    });
    assert_eq!(peer.event("avatar-get").await["version"], "1700000000");
    peer.act(
        "avatar",
        json!({ "id": "eve", "data": B64.encode(&png), "version": "1700000000" }),
    );
    assert_eq!(
        until(&mut rx, |e| matches!(e, Event::Avatar { .. })).await,
        Event::Avatar {
            jid: "eve@demo".into(),
            hash: key,
            data: png.clone()
        }
    );
    // Usługi programu: powiadomienie (drugie zaraz po pierwszym – czeka na swoją kolej) i dane
    // wtyczki.
    peer.act("notify", json!({ "title": "T", "text": "Treść" }));
    peer.act("notify", json!({ "text": "Za szybko" }));
    peer.act("storage-set", json!({ "key": "wersja", "value": "7" }));
    peer.act("storage-get", json!({ "key": "wersja" }));
    assert_eq!(
        peer.event("storage").await,
        json!({ "key": "wersja", "value": "7" })
    );
    assert_eq!(
        *host.notes.lock().unwrap(),
        vec![("T".to_owned(), "Treść".to_owned())]
    );
    for _ in 0..300 {
        if host.notes.lock().unwrap().len() == 2 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(
        host.notes.lock().unwrap()[1],
        (String::new(), "Za szybko".into())
    );
    // HTTP: host spoza listy – odmowa z odpowiedzią (błąd), żeby wtyczka nie czekała bez końca.
    peer.act(
        "http-get",
        json!({ "request": 1, "url": "https://example.org/a" }),
    );
    let r = peer.event("http-response").await;
    assert_eq!((&r["request"], &r["ok"]), (&json!(1), &json!(false)));
    handle.send(Command::Disconnect);
    until(&mut rx, |e| *e == Event::Closed).await;
}

/// Katalog sieci: okno wyszukiwania widzi jedną usługę pod domeną, formularz rdzenia, wyniki
/// wtyczki; zły formularz i nieaktualna odpowiedź nie trafiają do okna jako wyniki.
/// API 3: okno wtyczki – jedno naraz, odpowiedź tylko na otwarte okno, zamknięcie z końcem sesji.
#[tokio::test(flavor = "multi_thread")]
async fn api3_dialog() {
    let host = Arc::new(TestHost::default());
    let mut cfg = config(3, None);
    cfg.host = Some(host.clone());
    let (handle, mut rx, mut peer) = online(cfg).await;
    let dialogs = |n: usize| {
        let host = host.clone();
        async move {
            for _ in 0..500 {
                if host.dialogs.lock().unwrap().len() >= n {
                    return host.dialogs.lock().unwrap().clone();
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            panic!("{n} okien wtyczki");
        }
    };
    peer.act(
        "dialog",
        json!({ "request": 1, "title": "Kod", "buttons": ["ok", "cancel"],
                "fields": [{ "name": "kod", "max": 4 }] }),
    );
    assert_eq!(dialogs(1).await[0].as_ref().unwrap()["title"], "Kod");
    // Drugie okno, gdy pierwsze otwarte – odmowa; zły przycisk w odpowiedzi – bez zdarzenia.
    peer.act("dialog", json!({ "request": 2, "title": "Inne" }));
    // Punkt synchronizacji: akcje wtyczki do tej chwili są obsłużone.
    peer.act("storage-get", json!({ "key": "x" }));
    peer.event("storage").await;
    // Odmowa nie jest cicha – użytkownik dostaje komunikat (kliknął i nic by się nie otworzyło).
    let Event::Error(e) = until(&mut rx, |e| matches!(e, Event::Error(_))).await else {
        unreachable!()
    };
    assert!(e.contains("już jest otwarte"), "{e}");
    handle.send(Command::Plugin {
        name: "dialog-reply".into(),
        data: json!({ "request": 1, "button": "yes" }),
    });
    handle.send(Command::Plugin {
        name: "dialog-reply".into(),
        data: json!({ "request": 1, "button": "ok", "values": { "kod": "123456" } }),
    });
    assert_eq!(
        peer.event("dialog-reply").await,
        json!({ "request": 1, "button": "ok", "values": { "kod": "1234" } })
    );
    assert_eq!(host.dialogs.lock().unwrap().len(), 1);
    // Okno już odpowiedziało – druga odpowiedź nie przechodzi; nowe okno – tak.
    handle.send(Command::Plugin {
        name: "dialog-reply".into(),
        data: json!({ "request": 1, "button": "ok" }),
    });
    peer.act(
        "dialog",
        json!({ "request": 2, "text": "Sesje", "table": {
        "columns": ["Adres"], "rows": [["1.2.3.4"]] } }),
    );
    assert_eq!(dialogs(2).await[1].as_ref().unwrap()["request"], 2);
    handle.send(Command::Disconnect);
    until(&mut rx, |e| *e == Event::Closed).await;
    assert_eq!(dialogs(3).await[2], None);
    // Po jedynej odpowiedzi wtyczka dostała już tylko rozłączenie.
    assert_eq!(peer.lines.recv().await.unwrap()["event"], "disconnect");
}

/// Powiadomienia wtyczki ponad jedno na sekundę czekają w kolejce, a ponad jej pojemność
/// dołączają się do ostatniego czekającego – żadne nie przepada (dawniej: odrzucane).
#[tokio::test(flavor = "multi_thread")]
async fn notify_queue_keeps_everything() {
    let host = Arc::new(TestHost::default());
    let mut cfg = config(3, None);
    cfg.host = Some(host.clone());
    let (handle, mut rx, peer) = online(cfg).await;
    let n = NOTIFY_QUEUE + 3;
    for i in 0..n {
        peer.act("notify", json!({ "title": "T", "text": format!("n{i}") }));
    }
    let want = NOTIFY_QUEUE + 1;
    for _ in 0..1500 {
        if host.notes.lock().unwrap().len() >= want {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    let notes = host.notes.lock().unwrap().clone();
    assert_eq!(notes.len(), want);
    assert_eq!(notes[0].1, "n0");
    assert_eq!(notes[NOTIFY_QUEUE - 1].1, format!("n{}", NOTIFY_QUEUE - 1));
    // Ostatnie z kolejki niesie też te, które się nie zmieściły.
    let last = &notes[NOTIFY_QUEUE].1;
    for i in NOTIFY_QUEUE..n {
        assert!(last.contains(&format!("n{i}")), "{last}");
    }
    handle.send(Command::Disconnect);
    until(&mut rx, |e| *e == Event::Closed).await;
}

/// API 3 (od 0.9.3): wpisy w widoku „Powiadomienia” idą do programu (on sprawdza argumenty
/// i uprawnienie); API 2 – nieznana akcja.
#[tokio::test(flavor = "multi_thread")]
async fn api3_news_to_program() {
    let host = Arc::new(TestHost::default());
    let mut cfg = config(3, None);
    cfg.host = Some(host.clone());
    let (handle, mut rx, peer) = online(cfg).await;
    peer.act(
        "news-source",
        json!({ "source": "wzmianki", "name": "Wzmianki" }),
    );
    peer.act(
        "news-item",
        json!({ "source": "wzmianki", "title": "#ogolny" }),
    );
    for _ in 0..500 {
        if host.notes.lock().unwrap().len() >= 2 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    let notes = host.notes.lock().unwrap().clone();
    assert_eq!(notes[0].0, "news-source");
    assert_eq!(notes[1].0, "news-item");
    assert!(notes[1].1.contains("#ogolny"));
    handle.send(Command::Disconnect);
    until(&mut rx, |e| *e == Event::Closed).await;

    let host = Arc::new(TestHost::default());
    let mut cfg = config(2, None);
    cfg.host = Some(host.clone());
    let (handle, mut rx, peer) = online(cfg).await;
    peer.act("news-item", json!({ "source": "wzmianki", "title": "x" }));
    peer.act("notify", json!({ "text": "koniec" }));
    for _ in 0..500 {
        if !host.notes.lock().unwrap().is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(host.notes.lock().unwrap()[0].1, "koniec");
    handle.send(Command::Disconnect);
    until(&mut rx, |e| *e == Event::Closed).await;
}

/// API 3 (od 0.8.4): okno zostaje otwarte po przycisku z `keep` – następne okno wtyczki
/// (np. animacja losowania) je podmienia; bez niego program zamyka okno po [`KEEP_WAIT`];
/// ✕ w czasie czekania to „cancel” dla wtyczki.
#[tokio::test(flavor = "multi_thread")]
async fn api3_dialog_keep() {
    let host = Arc::new(TestHost::default());
    let mut cfg = config(3, None);
    cfg.host = Some(host.clone());
    let (handle, mut rx, mut peer) = online(cfg).await;
    let dialogs = |n: usize| {
        let host = host.clone();
        async move {
            for _ in 0..1500 {
                if host.dialogs.lock().unwrap().len() >= n {
                    return host.dialogs.lock().unwrap().clone();
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            panic!("{n} okien wtyczki");
        }
    };
    let reply = |button: &str| Command::Plugin {
        name: "dialog-reply".into(),
        data: json!({ "request": 3, "button": button }),
    };
    peer.act(
        "dialog",
        json!({ "request": 3, "title": "Losowanie", "buttons": ["ok", "cancel"], "keep": ["ok"] }),
    );
    dialogs(1).await;
    handle.send(reply("ok"));
    assert_eq!(peer.event("dialog-reply").await["button"], "ok");
    // Okno czeka – wtyczka podaje okno z animacją (inny numer też wolno), bez zamknięcia.
    peer.act(
        "dialog",
        json!({ "request": 4, "title": "Losowanie", "busy": "draw" }),
    );
    let d = dialogs(2).await;
    assert_eq!(d[1].as_ref().unwrap()["busy"], "draw");
    // ✕ w oknie z animacją – zwykłe „cancel”.
    handle.send(Command::Plugin {
        name: "dialog-reply".into(),
        data: json!({ "request": 4, "button": "cancel" }),
    });
    assert_eq!(peer.event("dialog-reply").await["button"], "cancel");

    // Okno czekające zamknięte przez użytkownika – wtyczka dostaje „cancel” i może nie odpowiadać.
    peer.act(
        "dialog",
        json!({ "request": 3, "title": "Znowu", "buttons": ["ok", "cancel"], "keep": ["ok"] }),
    );
    dialogs(3).await;
    handle.send(reply("ok"));
    peer.event("dialog-reply").await;
    handle.send(reply("cancel"));
    assert_eq!(
        peer.event("dialog-reply").await,
        json!({ "request": 3, "button": "cancel", "values": {} })
    );
    // Druga odpowiedź na to okno już nie przechodzi.
    handle.send(reply("cancel"));

    // Wtyczka milczy po przycisku z `keep` – program zamyka okno po terminie.
    peer.act(
        "dialog",
        json!({ "request": 3, "title": "Cisza", "buttons": ["ok"], "keep": ["ok"] }),
    );
    let before = dialogs(4).await.len();
    handle.send(reply("ok"));
    peer.event("dialog-reply").await;
    let start = std::time::Instant::now();
    let d = dialogs(before + 1).await;
    assert_eq!(d[before], None);
    assert!(start.elapsed() >= KEEP_WAIT - Duration::from_millis(500));
    handle.send(Command::Disconnect);
    until(&mut rx, |e| *e == Event::Closed).await;
    // Wtyczka dostała tylko rozłączenie – bez drugiego „cancel”.
    assert_eq!(peer.lines.recv().await.unwrap()["event"], "disconnect");
}

/// API 3: nowe hasło konta – tylko wpisane przez użytkownika w polu hasła okna wtyczki.
#[tokio::test(flavor = "multi_thread")]
async fn api3_account_password() {
    let host = Arc::new(TestHost::default());
    let mut cfg = config(3, None);
    cfg.host = Some(host.clone());
    let (handle, mut rx, mut peer) = online(cfg).await;
    let sync = |peer: &Peer| peer.act("storage-get", json!({ "key": "x" }));
    // Bez okna – odmowa.
    peer.act("account-password", json!({ "password": "nowe-haslo" }));
    peer.act(
        "dialog",
        json!({ "request": 9, "title": "Zmiana hasła",
                "fields": [{ "name": "nowe", "kind": "password" }, { "name": "kod" }] }),
    );
    sync(&peer);
    peer.event("storage").await;
    handle.send(Command::Plugin {
        name: "dialog-reply".into(),
        data: json!({ "request": 9, "button": "ok", "values": { "nowe": "nowe-haslo", "kod": "ab" } }),
    });
    peer.event("dialog-reply").await;
    // Wartość pola tekstowego to nie hasło; inne hasło – odmowa; wpisane – zapisane raz.
    peer.act("account-password", json!({ "password": "ab" }));
    peer.act("account-password", json!({ "password": "inne" }));
    peer.act("account-password", json!({ "password": "nowe-haslo" }));
    peer.act("account-password", json!({ "password": "nowe-haslo" }));
    sync(&peer);
    peer.event("storage").await;
    assert_eq!(*host.passwords.lock().unwrap(), ["nowe-haslo"]);
    handle.send(Command::Disconnect);
    until(&mut rx, |e| *e == Event::Closed).await;
}

/// API 3: hasło z sieci (`source: "network"`) – tylko po potwierdzeniu w oknie wtyczki, raz,
/// bez znaków sterujących i do limitu długości.
#[tokio::test(flavor = "multi_thread")]
async fn api3_account_password_from_network() {
    let host = Arc::new(TestHost::default());
    let mut cfg = config(3, None);
    cfg.host = Some(host.clone());
    let (handle, mut rx, mut peer) = online(cfg).await;
    let sync = |peer: &Peer| peer.act("storage-get", json!({ "key": "x" }));
    // Bez okna – odmowa.
    peer.act(
        "account-password",
        json!({ "password": "tok-0", "source": "network" }),
    );
    peer.act(
        "dialog",
        json!({ "request": 4, "title": "Logowanie", "buttons": ["ok", "cancel"] }),
    );
    sync(&peer);
    peer.event("storage").await;
    // „Anuluj” nie upoważnia.
    handle.send(Command::Plugin {
        name: "dialog-reply".into(),
        data: json!({ "request": 4, "button": "cancel", "values": {} }),
    });
    peer.event("dialog-reply").await;
    peer.act(
        "account-password",
        json!({ "password": "tok-1", "source": "network" }),
    );
    peer.act(
        "dialog",
        json!({ "request": 5, "title": "Logowanie", "buttons": ["ok", "cancel"] }),
    );
    sync(&peer);
    peer.event("storage").await;
    handle.send(Command::Plugin {
        name: "dialog-reply".into(),
        data: json!({ "request": 5, "button": "ok", "values": {} }),
    });
    peer.event("dialog-reply").await;
    // Złe (sterujące, za długie) – odrzucone bez zużycia; dobre – raz.
    peer.act(
        "account-password",
        json!({ "password": "a\nb", "source": "network" }),
    );
    peer.act(
        "account-password",
        json!({ "password": "x".repeat(5000), "source": "network" }),
    );
    peer.act(
        "account-password",
        json!({ "password": "tok-2", "source": "network" }),
    );
    peer.act(
        "account-password",
        json!({ "password": "tok-3", "source": "network" }),
    );
    sync(&peer);
    peer.event("storage").await;
    assert_eq!(*host.passwords.lock().unwrap(), ["tok-2"]);
    handle.send(Command::Disconnect);
    until(&mut rx, |e| *e == Event::Closed).await;
}

/// API 3: para kluczy programu – klucz publiczny dla wtyczki, odszyfrowanie przez program,
/// limit kluczy, nieznany klucz, usunięcie.
#[tokio::test(flavor = "multi_thread")]
async fn api3_keypair() {
    use rsa::pkcs8::DecodePublicKey;
    let mut cfg = config(3, None);
    cfg.host = Some(Arc::new(TestHost::default()));
    let (handle, mut rx, mut peer) = online(cfg).await;
    let t = Instant::now();
    peer.act(
        "keypair-create",
        json!({ "request": 1, "kind": "rsa-oaep-2048" }),
    );
    let k = peer.event("keypair").await;
    eprintln!("klucz RSA-2048 programu: {:?}", t.elapsed());
    assert_eq!(k["request"], 1);
    let id = k["key"].as_u64().unwrap();
    let der = B64.decode(k["public_key"].as_str().unwrap()).unwrap();
    let public = rsa::RsaPublicKey::from_public_key_der(&der).unwrap();
    let enc = public
        .encrypt(
            &mut rand_core::OsRng,
            rsa::Oaep::new::<sha2::Sha256>(),
            b"tok.en",
        )
        .unwrap();
    peer.act(
        "keypair-decrypt",
        json!({ "request": 2, "key": id, "data": B64.encode(&enc) }),
    );
    let d = peer.event("keypair-decrypted").await;
    assert_eq!(d["request"], 2);
    assert_eq!(B64.decode(d["data"].as_str().unwrap()).unwrap(), b"tok.en");
    // Nieznany klucz i zły rodzaj – odrzucone (bez zdarzenia); po usunięciu klucza – też.
    peer.act(
        "keypair-decrypt",
        json!({ "request": 3, "key": 999, "data": B64.encode(&enc) }),
    );
    peer.act("keypair-create", json!({ "request": 4, "kind": "rsa-512" }));
    peer.act("keypair-drop", json!({ "key": id }));
    peer.act(
        "keypair-decrypt",
        json!({ "request": 5, "key": id, "data": B64.encode(&enc) }),
    );
    peer.act("storage-get", json!({ "key": "x" }));
    peer.event("storage").await;
    // Limit: 4 naraz – piąta prośba odrzucona.
    for r in 10..15 {
        peer.act(
            "keypair-create",
            json!({ "request": r, "kind": "rsa-oaep-2048" }),
        );
    }
    let mut got = Vec::new();
    for _ in 0..4 {
        got.push(peer.event("keypair").await["request"].as_u64().unwrap());
    }
    got.sort_unstable();
    assert_eq!(got, [10, 11, 12, 13]);
    handle.send(Command::Disconnect);
    until(&mut rx, |e| *e == Event::Closed).await;
}

/// API 3: opis stanu przycięty do limitu sieci.
#[tokio::test(flavor = "multi_thread")]
async fn api3_description_limit() {
    let mut cfg = config(3, None);
    cfg.description_limit = Some(5);
    let (handle, mut rx, mut peer) = online(cfg).await;
    handle.send(Command::SetPresence {
        availability: Availability::Away,
        status: "Zaraz wracam".into(),
    });
    assert_eq!(
        peer.event("set-status").await,
        json!({ "status": "away", "description": "Zaraz" })
    );
    handle.send(Command::Disconnect);
    until(&mut rx, |e| *e == Event::Closed).await;
}

/// API 3: wizytówka kontaktu i własna – pola sprawdzone i oczyszczone przez rdzeń.
#[tokio::test(flavor = "multi_thread")]
async fn api3_vcard() {
    let mut cfg = config(3, None);
    cfg.features = vec!["vcard".into()];
    let (handle, mut rx, mut peer) = online(cfg).await;
    handle.send(Command::RequestVCard {
        jid: Some("bob@demo".into()),
    });
    assert_eq!(peer.event("vcard-get").await, json!({ "id": "bob" }));
    handle.send(Command::RequestVCard { jid: None });
    assert_eq!(peer.event("vcard-get").await, json!({ "id": "ja" }));
    peer.act("vcard", json!({ "id": "bob", "card": { "html": "<b>" } }));
    peer.act(
        "vcard",
        json!({ "id": "bob", "card": { "full_name": "Bob\u{7} Nowak", "home": { "locality": "Kraków" } } }),
    );
    let Event::VCard { jid, card } = until(&mut rx, |e| matches!(e, Event::VCard { .. })).await
    else {
        unreachable!()
    };
    assert_eq!(jid.as_deref(), Some("bob@demo"));
    assert_eq!(
        (card.full_name.as_str(), card.home.locality.as_str()),
        ("Bob  Nowak", "Kraków")
    );
    peer.act("vcard", json!({ "id": "ja" }));
    assert_eq!(
        next(&mut rx).await,
        Event::VCard {
            jid: None,
            card: Box::default()
        }
    );
    handle.send(Command::Disconnect);
    until(&mut rx, |e| *e == Event::Closed).await;
}

/// API 3: identyfikator wiadomości, potwierdzenia, błąd wiadomości i prośba o uwagę.
#[tokio::test(flavor = "multi_thread")]
async fn api3_acks_and_attention() {
    let (handle, mut rx, mut peer) = online(config(3, None)).await;
    handle.send(Command::SendMessage {
        to: "bob@demo".into(),
        body: "Hej".into(),
        id: Some("m-1".into()),
    });
    assert_eq!(
        peer.event("send-message").await,
        json!({ "to": "bob", "body": "Hej", "id": "m-1" })
    );
    handle.send(Command::SendAttention {
        to: "bob@demo".into(),
    });
    assert_eq!(peer.event("attention").await, json!({ "to": "bob" }));
    // Przeczytana rozmowa (API 3); adres spoza sieci – pominięty bez zdarzenia.
    handle.send(Command::MarkRead {
        jid: "obcy@example.org".into(),
    });
    handle.send(Command::MarkRead {
        jid: "bob@demo/telefon".into(),
    });
    assert_eq!(peer.event("chat-read").await, json!({ "to": "bob" }));
    peer.act(
        "message-ack",
        json!({ "from": "bob", "id": "m 1", "state": "read" }),
    );
    peer.act(
        "message-ack",
        json!({ "from": "bob", "id": "m-1", "state": "delivered" }),
    );
    assert_eq!(
        until(&mut rx, |e| matches!(
            e,
            Event::Delivered { .. } | Event::Displayed { .. }
        ))
        .await,
        Event::Delivered {
            from: "bob@demo".into(),
            id: "m-1".into()
        }
    );
    peer.act(
        "message-ack",
        json!({ "from": "bob", "id": "m-1", "state": "read" }),
    );
    assert_eq!(
        next(&mut rx).await,
        Event::Displayed {
            from: "bob@demo".into(),
            id: "m-1".into()
        }
    );
    peer.act(
        "message-error",
        json!({ "to": "bob", "id": "m-1", "text": "brak\nkontaktu" }),
    );
    assert_eq!(
        next(&mut rx).await,
        Event::Error("Wiadomość do bob nie została wysłana: brak kontaktu".into())
    );
    peer.act("attention", json!({ "from": "bob" }));
    assert_eq!(
        next(&mut rx).await,
        Event::Attention {
            from: "bob@demo".into()
        }
    );
    // Przeczytana w innym programie: bez adresata – błąd akcji, nie zdarzenie.
    peer.act("read-elsewhere", json!({}));
    peer.act("read-elsewhere", json!({ "from": "bob" }));
    assert_eq!(
        until(&mut rx, |e| matches!(e, Event::ReadElsewhere { .. })).await,
        Event::ReadElsewhere {
            peer: "bob@demo".into()
        }
    );
    handle.send(Command::Disconnect);
    until(&mut rx, |e| *e == Event::Closed).await;
}

/// API 3: zaczepy – zgłoszenie i wysyłka przez program, wiadomość od innej wtyczki jako `hook`.
#[tokio::test(flavor = "multi_thread")]
async fn api3_hooks() {
    let host = Arc::new(TestHost::default());
    let mut cfg = config(3, None);
    cfg.host = Some(host.clone());
    let (handle, mut rx, mut peer) = online(cfg).await;
    peer.act("hook-register", json!({ "name": "gra/ruch" }));
    peer.act(
        "hook-send",
        json!({ "name": "gra/ruch", "data": { "n": 1 } }),
    );
    peer.act("hook-send", json!({ "data": 1 }));
    peer.act("storage-get", json!({ "key": "x" }));
    peer.event("storage").await;
    assert_eq!(*host.hooks.lock().unwrap(), ["gra/ruch"]);
    assert_eq!(
        *host.hook_sent.lock().unwrap(),
        [("gra/ruch".to_owned(), json!({ "n": 1 }))]
    );
    let msg = json!({ "name": "gra/ruch", "data": { "n": 2 }, "from": "inna" });
    handle.send(Command::Plugin {
        name: "hook".into(),
        data: msg.clone(),
    });
    assert_eq!(peer.event("hook").await, msg);
    handle.send(Command::Disconnect);
    until(&mut rx, |e| *e == Event::Closed).await;
}

/// API 2: bez identyfikatora wiadomości i bez prośby o uwagę.
#[tokio::test(flavor = "multi_thread")]
async fn api2_without_acks() {
    let (handle, mut rx, mut peer) = online(config(2, None)).await;
    handle.send(Command::SendAttention {
        to: "bob@demo".into(),
    });
    handle.send(Command::SendMessage {
        to: "bob@demo".into(),
        body: "Hej".into(),
        id: Some("m-1".into()),
    });
    let v = peer.lines.recv().await.unwrap();
    assert_eq!(v["event"], "send-message");
    assert_eq!(v["data"], json!({ "to": "bob", "body": "Hej" }));
    handle.send(Command::Disconnect);
    until(&mut rx, |e| *e == Event::Closed).await;
}

/// Moduł API 2 nie dostaje odpowiedzi okna (i nie może okna otworzyć).
#[tokio::test(flavor = "multi_thread")]
async fn api2_has_no_dialogs() {
    let host = Arc::new(TestHost::default());
    let mut cfg = config(2, None);
    cfg.host = Some(host.clone());
    let (handle, mut rx, mut peer) = online(cfg).await;
    peer.act("dialog", json!({ "request": 1, "title": "Kod" }));
    handle.send(Command::Plugin {
        name: "dialog-reply".into(),
        data: json!({ "request": 1, "button": "ok" }),
    });
    handle.send(Command::Plugin {
        name: "command".into(),
        data: json!({ "command": "x" }),
    });
    // Odpowiedź okna nie dotarła przed poleceniem.
    assert_eq!(peer.lines.recv().await.unwrap()["event"], "command");
    assert!(host.dialogs.lock().unwrap().is_empty());
    handle.send(Command::Disconnect);
    until(&mut rx, |e| *e == Event::Closed).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn api2_directory() {
    let mut cfg = config(2, None);
    cfg.directory = Some("Numer".into());
    let (handle, mut rx, mut peer) = online(cfg).await;
    let query = |query, jid: &str| Command::Query {
        query,
        jid: jid.into(),
        node: None,
    };
    handle.send(query(hejka_xmpp::Query::DiscoItems, "demo"));
    match until(&mut rx, |e| matches!(e, Event::DiscoItems { .. })).await {
        Event::DiscoItems { jid, items, .. } => {
            assert_eq!((jid.as_str(), items.len()), ("demo", 1));
            assert_eq!(items[0].jid, "demo");
        }
        e => panic!("{e:?}"),
    }
    handle.send(query(hejka_xmpp::Query::DiscoInfo, "demo"));
    match until(&mut rx, |e| matches!(e, Event::DiscoInfo { .. })).await {
        Event::DiscoInfo { features, .. } => assert_eq!(features, ["jabber:iq:search"]),
        e => panic!("{e:?}"),
    }
    handle.send(query(hejka_xmpp::Query::Search, "DEMO"));
    match until(&mut rx, |e| matches!(e, Event::SearchForm { .. })).await {
        Event::SearchForm { service, form, .. } => {
            assert_eq!(service, "demo");
            assert_eq!(form.fields[0].label, "Numer");
        }
        e => panic!("{e:?}"),
    }
    // Inna usługa w tej sieci – brak.
    handle.send(query(hejka_xmpp::Query::Search, "inny.example.org"));
    let submit = |answer: Vec<(&str, &str)>| Command::Submit {
        query: hejka_xmpp::Query::Search,
        jid: "demo".into(),
        answer: answer
            .into_iter()
            .map(|(k, v)| (k.to_owned(), vec![v.to_owned()]))
            .collect(),
        legacy: false,
    };
    // Bez kryteriów – komunikat i pusta tabela, wtyczka nic nie dostaje.
    handle.send(submit(vec![("active", "1")]));
    assert!(matches!(
        until(&mut rx, |e| matches!(e, Event::Error(_))).await,
        Event::Error(t) if t.contains("co najmniej")
    ));
    assert!(matches!(
        next(&mut rx).await,
        Event::SearchResults { results, .. } if results.rows.is_empty()
    ));
    handle.send(submit(vec![("city", "Wzdów"), ("gender", "female")]));
    let d = peer.event("directory-search").await;
    assert_eq!(
        (
            d["city"].as_str(),
            d["gender"].as_str(),
            d["active"].as_bool()
        ),
        (Some("Wzdów"), Some("female"), Some(false))
    );
    let req = d["request"].as_u64().unwrap();
    // Odpowiedź na inne wyszukiwanie – pominięta.
    peer.act(
        "directory-result",
        json!({ "request": req + 5, "items": [] }),
    );
    peer.act(
        "directory-result",
        json!({ "request": req, "items": [{ "id": "555", "nick": "Ala", "status": "busy" }] }),
    );
    match until(&mut rx, |e| matches!(e, Event::SearchResults { .. })).await {
        Event::SearchResults { service, results } => {
            assert_eq!(service, "demo");
            assert_eq!(results.rows.len(), 1, "{results:?}");
            assert_eq!(results.rows[0][0], "555@demo");
            assert_eq!(results.rows[0][6], "Nie przeszkadzać");
        }
        e => panic!("{e:?}"),
    }
    // Błąd katalogu – komunikat i pusta tabela.
    handle.send(submit(vec![("nick", "Ala")]));
    let req = peer.event("directory-search").await["request"].clone();
    peer.act(
        "directory-result",
        json!({ "request": req, "error": "katalog nie odpowiada" }),
    );
    assert!(matches!(
        until(&mut rx, |e| matches!(e, Event::Error(_))).await,
        Event::Error(t) if t.contains("nie odpowiada")
    ));
    assert!(matches!(
        until(&mut rx, |e| matches!(e, Event::SearchResults { .. })).await,
        Event::SearchResults { results, .. } if results.rows.is_empty()
    ));
    handle.send(Command::Disconnect);
}

#[tokio::test(flavor = "multi_thread")]
async fn sockets_outside_allow_list_are_refused() {
    // Bez serwera w koncie wtyczka łączy się z domyślnym serwerem – spoza (pustej) listy.
    let (handle, mut rx) = spawn(config(2, None)).unwrap();
    let e = until(&mut rx, |e| matches!(e, Event::Retrying { .. })).await;
    assert!(
        matches!(&e, Event::Retrying { reason, .. } if reason.contains("spoza listy")),
        "{e:?}"
    );
    handle.send(Command::Disconnect);
    until(&mut rx, |e| *e == Event::Closed).await;
}

#[test]
fn allow_list_rules() {
    let mut c = config(1, Some(("localhost".into(), 1)));
    c.allow = vec![
        Allow {
            host: "appmsg.gadu-gadu.pl".into(),
            port: 80,
            plain: true,
        },
        Allow {
            host: "*.gadu-gadu.pl".into(),
            port: 443,
            plain: false,
        },
    ];
    assert!(c.check_target("appmsg.gadu-gadu.pl", 80, false).is_ok());
    assert!(c.check_target("ggproxy-27.gadu-gadu.pl", 443, true).is_ok());
    assert!(
        c.check_target("ggproxy-27.gadu-gadu.pl", 443, false)
            .is_err()
    );
    assert!(c.check_target("gadu-gadu.pl", 443, true).is_err());
    assert!(c.check_target("evilgadu-gadu.pl", 443, true).is_err());
    assert!(
        c.check_target("x.gadu-gadu.pl.evil.com", 443, true)
            .is_err()
    );
    assert!(
        c.check_target("ggproxy-27.gadu-gadu.pl", 8080, true)
            .is_err()
    );
    // Serwer z konta: lokalny bez TLS; zdalny tylko z TLS.
    assert!(c.check_target("localhost", 1, false).is_ok());
    c.server = Some(("gg.example.org".into(), 8074));
    assert!(c.check_target("gg.example.org", 8074, false).is_err());
    assert!(c.check_target("gg.example.org", 8074, true).is_ok());
}

#[test]
fn ids_versions_and_bad_modules() {
    assert!(valid_id("12345") && valid_id("a.b-c_d"));
    assert!(!valid_id("") && !valid_id("a@b") && !valid_id("a/b") && !valid_id(&"1".repeat(65)));
    let mut c = config(1, None);
    c.module = Arc::new(b"\0asm\x01\0\0\0".to_vec());
    assert!(matches!(spawn(c), Err(PluginError::Load(_))));
    for api in [0, 4] {
        assert!(matches!(spawn(config(api, None)), Err(PluginError::Load(e)) if e.contains("API")));
    }
}

#[test]
fn http_addresses() {
    assert_eq!(
        url_host("https://Avatars.GG.pl:443/a?b"),
        Ok(("avatars.gg.pl".into(), false))
    );
    assert_eq!(
        url_host("http://avatars.gg.pl/555/s,big"),
        Ok(("avatars.gg.pl".into(), true))
    );
    for bad in [
        "ftp://a.pl/",
        "http://a.pl:8080/",
        "https://user@a.pl/",
        "https://10.0.0.1/",
        "http://10.0.0.1/",
        "https://[::1]/",
        "https://localhost/",
        "https://a pl/",
    ] {
        assert!(url_host(bad).is_err(), "{bad}");
    }
    assert!(host_matches("*.gg.pl", "avatars.gg.pl"));
    assert!(!host_matches("*.gg.pl", "gg.pl") && !host_matches("*.gg.pl", "evilgg.pl"));
    assert!(host_matches("gg.pl", "gg.pl") && !host_matches("gg.pl", "a.gg.pl"));
}

#[test]
fn sent_times() {
    assert_eq!(sent_time(&json!({})), Ok(None));
    assert_eq!(
        sent_time(&json!({ "time": 1_700_000_000 })),
        Ok(Some(1_700_000_000))
    );
    assert_eq!(sent_time(&json!({ "time": 5 })), Ok(None));
    assert!(sent_time(&json!({ "time": "x" })).is_err());
}

/// `http-post`: treść tekstem do limitu, typ treści sprawdzany (bez dopisywania nagłówków).
#[test]
fn http_post_body() {
    assert_eq!(
        post_body(&json!({ "body": "a=1" })).unwrap(),
        ("a=1".to_owned(), "text/plain; charset=utf-8".to_owned())
    );
    assert_eq!(
        post_body(&json!({ "type": "application/json" })).unwrap().1,
        "application/json"
    );
    assert!(post_body(&json!({ "body": 5 })).is_err());
    assert!(post_body(&json!({ "body": "x".repeat(HTTP_POST_MAX + 1) })).is_err());
    assert!(post_body(&json!({ "type": "text/plain\r\nX-A: 1" })).is_err());
}

/// Lista pokoi sieci w widoku „Czaty” (API 3, `room-list`): usługa `rooms.<domena>`, foldery jako
/// węzły, opis pokoju z odpowiedzi, błąd wtyczki, wejście z listy.
#[tokio::test(flavor = "multi_thread")]
async fn api3_room_list() {
    let mut cfg = config(3, None);
    cfg.features = vec!["rooms".into(), "room-list".into()];
    let (handle, mut rx, mut peer) = online(cfg).await;
    let q = |query, jid: &str, node: Option<&str>| Command::Query {
        query,
        jid: jid.into(),
        node: node.map(Into::into),
    };
    handle.send(q(hejka_xmpp::Query::DiscoInfo, "rooms.demo", None));
    match next(&mut rx).await {
        Event::DiscoInfo {
            jid, identities, ..
        } => {
            assert_eq!(jid, "rooms.demo");
            assert_eq!(identities[0].category, "conference");
        }
        e => panic!("{e:?}"),
    }
    handle.send(q(hejka_xmpp::Query::DiscoItems, "rooms.demo", None));
    assert_eq!(
        peer.event("room-list").await,
        json!({ "request": 1, "folder": null })
    );
    // Odpowiedź na inne zapytanie – odrzucona.
    peer.act("room-list", json!({ "request": 7, "items": [] }));
    peer.act(
        "room-list",
        json!({ "request": 1, "items": [
            { "id": "g1", "name": "Serwer\u{7} Pierwszy", "folder": true, "count": 3 },
            { "id": "zły adres@x", "name": "pominięty" },
            { "id": "c1", "name": "#ogolny", "group": "Ogólne", "count": 5, "topic": "Witaj" }
        ] }),
    );
    match next(&mut rx).await {
        Event::DiscoItems { jid, node, items } => {
            assert_eq!(jid, "rooms.demo");
            assert_eq!(node, None);
            assert_eq!(items.len(), 2);
            assert_eq!(items[0].jid, "rooms.demo");
            assert_eq!(items[0].node.as_deref(), Some("g1"));
            assert_eq!(items[0].name, "Serwer  Pierwszy");
            assert_eq!(items[1].jid, "c1@rooms.demo");
        }
        e => panic!("{e:?}"),
    }
    handle.send(q(hejka_xmpp::Query::DiscoInfo, "c1@rooms.demo", None));
    match next(&mut rx).await {
        Event::DiscoInfo {
            identities,
            extended,
            ..
        } => {
            assert_eq!(identities[0].name, "#ogolny");
            assert!(extended.contains(&("muc#roominfo_occupants".into(), "5".into())));
            assert!(extended.contains(&("x-hejka#group".into(), "Ogólne".into())));
        }
        e => panic!("{e:?}"),
    }
    handle.send(q(hejka_xmpp::Query::DiscoInfo, "rooms.demo", Some("g1")));
    match next(&mut rx).await {
        Event::DiscoInfo { node, extended, .. } => {
            assert_eq!(node.as_deref(), Some("g1"));
            assert_eq!(extended, vec![("x-hejka#count".into(), "3".into())]);
        }
        e => panic!("{e:?}"),
    }
    handle.send(q(hejka_xmpp::Query::DiscoItems, "rooms.demo", Some("g1")));
    assert_eq!(
        peer.event("room-list").await,
        json!({ "request": 2, "folder": "g1" })
    );
    peer.act(
        "room-list",
        json!({ "request": 2, "error": "brak dostępu" }),
    );
    assert!(matches!(
        next(&mut rx).await,
        Event::QueryFailed { reason, .. } if reason == "brak dostępu"
    ));
    handle.send(Command::JoinRoom {
        room: "c1@rooms.demo".into(),
        nick: "ja".into(),
        password: None,
        history: false,
    });
    assert_eq!(peer.event("room-join").await, json!({ "room": "c1" }));
}

/// Drzewo kanałów (funkcja `channels`, od 0.9.5): przyjęte ze zdolnościami sieci, błędne – odrzucone
/// bez zdarzenia (poprzednie drzewo zostaje w programie).
#[tokio::test(flavor = "multi_thread")]
async fn api3_channels_tree() {
    let mut cfg = config(3, None);
    cfg.features = vec!["rooms".into(), "room-list".into(), "channels".into()];
    cfg.conversation = vec!["spaces".into(), "mentions".into()];
    let (_handle, mut rx, peer) = online(cfg).await;
    peer.act(
        "channels",
        json!({ "items": [
            { "id": "s1", "kind": "space", "name": "Hejka" },
            { "id": "c1", "kind": "channel", "parent": "s1", "name": "ogólny", "mentions": 2, "muted": true }
        ] }),
    );
    // Wątek bez zdolności „threads” – cała lista odrzucona; potem poprawna.
    peer.act(
        "channels",
        json!({ "items": [{ "id": "c1", "kind": "channel", "name": "a" }, { "id": "t", "kind": "thread", "parent": "c1", "name": "t" }] }),
    );
    peer.act("channels", json!({ "items": [] }));
    let mut trees = Vec::new();
    while trees.len() < 2 {
        if let Event::Channels { nodes } = next(&mut rx).await {
            trees.push(nodes);
        }
    }
    assert_eq!(trees[0].len(), 2);
    assert_eq!((trees[0][1].mentions, trees[0][1].muted), (2, false));
    assert!(trees[1].is_empty());
}

/// Konferencje sieci (API 3, `rooms`): tworzenie, wejście, uczestnicy, wiadomości w obie strony,
/// zaproszenie przyjęte i odrzucone, wyjście; bez funkcji `rooms` – odmowa.
#[tokio::test(flavor = "multi_thread")]
async fn api3_rooms() {
    let mut cfg = config(3, None);
    cfg.features = vec!["rooms".into()];
    let (handle, mut rx, mut peer) = online(cfg).await;
    handle.send(Command::Plugin {
        name: "room-create".into(),
        data: json!({ "participants": ["ala@demo", "bob@demo", "ala@demo", "obcy@example.org"] }),
    });
    // Uczestnik spoza sieci – cała prośba odrzucona.
    assert!(matches!(next(&mut rx).await, Event::Error(_)));
    handle.send(Command::Plugin {
        name: "room-create".into(),
        data: json!({ "participants": ["ala@demo", "bob@demo", "ala@demo", "ja@demo"] }),
    });
    assert_eq!(
        peer.event("room-create").await,
        json!({ "participants": ["ala", "bob"] })
    );
    // Wiadomość z pokoju, w którym sesji nie ma – odrzucona.
    peer.act(
        "room-message",
        json!({ "room": "k1", "from": "ala", "body": "x" }),
    );
    peer.act(
        "room-joined",
        json!({ "room": "k1", "title": "Nar\u{7}ada", "participants": ["ala", "bob", "zły@adres"] }),
    );
    assert_eq!(
        next(&mut rx).await,
        Event::RoomJoined {
            room: "k1@rooms.demo".into(),
            nick: "ja".into(),
            created: false
        }
    );
    let mut nicks = Vec::new();
    for _ in 0..3 {
        let Event::Occupant { occupant, .. } = next(&mut rx).await else {
            panic!("uczestnik")
        };
        nicks.push(occupant.nick);
    }
    assert_eq!(nicks, ["ja", "ala", "bob"]);
    assert!(
        matches!(next(&mut rx).await, Event::RoomSubject { subject, .. } if subject == "Nar ada")
    );
    peer.act(
        "room-message",
        json!({ "room": "k1", "from": "ala", "body": "Cześć wszystkim" }),
    );
    assert_eq!(
        next(&mut rx).await,
        Event::RoomMessage {
            room: "k1@rooms.demo".into(),
            nick: "ala".into(),
            body: "Cześć wszystkim".into(),
            time: None,
            truncated: false,
            ids: Default::default()
        }
    );
    peer.act(
        "room-participant",
        json!({ "room": "k1", "id": "bob", "present": false }),
    );
    assert!(matches!(
        next(&mut rx).await,
        Event::Occupant { removed: true, occupant, .. } if occupant.nick == "bob"
    ));
    // Pseudonim (od 0.9.2): wpis pod loginem znika, pojawia się pseudonim; powtórzony – z loginem.
    peer.act(
        "room-message",
        json!({ "room": "k1", "from": "ala", "nick": "Ala\u{7} Nowak", "body": "Już z nazwą" }),
    );
    assert!(matches!(
        next(&mut rx).await,
        Event::Occupant { removed: true, occupant, .. } if occupant.nick == "ala"
    ));
    assert!(matches!(
        next(&mut rx).await,
        Event::Occupant { removed: false, occupant, .. }
            if occupant.nick == "Ala  Nowak" && occupant.jid.as_deref() == Some("ala@demo")
    ));
    assert!(matches!(
        next(&mut rx).await,
        Event::RoomMessage { nick, .. } if nick == "Ala  Nowak"
    ));
    peer.act(
        "room-participant",
        json!({ "room": "k1", "id": "ola", "nick": "Ala  Nowak", "present": true }),
    );
    next(&mut rx).await;
    assert!(matches!(
        next(&mut rx).await,
        Event::Occupant { removed: false, occupant, .. } if occupant.nick == "Ala  Nowak (ola)"
    ));
    // Ta sama nazwa drugi raz – bez zmian na liście.
    peer.act(
        "room-message",
        json!({ "room": "k1", "from": "ala", "nick": "Ala  Nowak", "body": "x" }),
    );
    let ev = next(&mut rx).await;
    assert!(
        matches!(&ev, Event::RoomMessage { nick, .. } if nick == "Ala  Nowak"),
        "{ev:?}"
    );
    // Własna wiadomość: od razu w oknie (sieć jej nie odsyła) i do wtyczki.
    handle.send(Command::SendRoomMessage {
        room: "k1@rooms.demo".into(),
        body: "Hej".into(),
    });
    assert!(matches!(
        next(&mut rx).await,
        Event::RoomMessage { nick, body, .. } if nick == "ja" && body == "Hej"
    ));
    let sent = peer.event("room-send").await;
    assert_eq!(
        (&sent["room"], &sent["body"]),
        (&json!("k1"), &json!("Hej"))
    );
    assert!(
        sent["id"]
            .as_str()
            .is_some_and(hejka_xmpp::valid_message_id),
        "{sent}"
    );
    handle.send(Command::InviteToRoom {
        room: "k1@rooms.demo".into(),
        jid: "ewa@demo".into(),
        reason: String::new(),
    });
    assert_eq!(
        peer.event("room-invite").await,
        json!({ "room": "k1", "id": "ewa" })
    );
    // Przeczytany pokój – tylko taki, w którym jesteśmy.
    handle.send(Command::MarkRead {
        jid: "k9@rooms.demo".into(),
    });
    handle.send(Command::MarkRead {
        jid: "k1@rooms.demo".into(),
    });
    assert_eq!(peer.event("room-read").await, json!({ "room": "k1" }));
    // Przeczytany w innym programie – tylko pokój, w którym jesteśmy.
    peer.act("read-elsewhere", json!({ "room": "k9" }));
    peer.act("read-elsewhere", json!({ "room": "k1" }));
    assert_eq!(
        until(&mut rx, |e| matches!(e, Event::ReadElsewhere { .. })).await,
        Event::ReadElsewhere {
            peer: "k1@rooms.demo".into()
        }
    );
    // Funkcji pokoju, których sieć nie ma – komunikat w pokoju, nic do wtyczki.
    handle.send(Command::SetRoomSubject {
        room: "k1@rooms.demo".into(),
        subject: "x".into(),
    });
    assert!(matches!(next(&mut rx).await, Event::RoomError { .. }));
    handle.send(Command::LeaveRoom {
        room: "k1@rooms.demo".into(),
    });
    assert!(matches!(next(&mut rx).await, Event::RoomLeft { room, .. } if room == "k1@rooms.demo"));
    assert_eq!(peer.event("room-leave").await, json!({ "room": "k1" }));
    // Zaproszenie: przyjęte wejściem do pokoju, drugie – odrzucone; bez zaproszenia – odmowa.
    peer.act(
        "room-invitation",
        json!({ "room": "k2", "from": "ala", "text": "Chodź" }),
    );
    assert_eq!(
        next(&mut rx).await,
        Event::RoomInvitation {
            room: "k2@rooms.demo".into(),
            from: "ala@demo".into(),
            reason: "Chodź".into(),
            password: None
        }
    );
    handle.send(Command::JoinRoom {
        room: "k2@rooms.demo".into(),
        nick: "ja".into(),
        password: None,
        history: false,
    });
    assert_eq!(
        peer.event("room-invite-reply").await,
        json!({ "room": "k2", "accept": true })
    );
    peer.act("room-invitation", json!({ "room": "k3", "from": "bob" }));
    assert!(matches!(next(&mut rx).await, Event::RoomInvitation { .. }));
    handle.send(Command::Plugin {
        name: "room-decline".into(),
        data: json!({ "room": "k3@rooms.demo" }),
    });
    assert_eq!(
        peer.event("room-invite-reply").await,
        json!({ "room": "k3", "accept": false })
    );
    handle.send(Command::JoinRoom {
        room: "k3@rooms.demo".into(),
        nick: "ja".into(),
        password: None,
        history: false,
    });
    assert!(matches!(next(&mut rx).await, Event::RoomError { .. }));
    handle.send(Command::Disconnect);
    until(&mut rx, |e| *e == Event::Closed).await;

    // Sieć bez funkcji `rooms`: akcje pokojów odrzucone, polecenia – komunikat.
    let (handle, mut rx, peer) = online(config(3, None)).await;
    peer.act("room-joined", json!({ "room": "k1" }));
    handle.send(Command::SendRoomMessage {
        room: "k1@rooms.demo".into(),
        body: "x".into(),
    });
    assert!(matches!(next(&mut rx).await, Event::RoomError { .. }));
    handle.send(Command::Disconnect);
    until(&mut rx, |e| *e == Event::Closed).await;
}

/// Obrazki w wiadomościach (API 3, `images`): sprawdzone, zapisane pod nazwą rdzenia, znaczniki
/// w treści zamienione; obcy znacznik przestaje nim być; obrazek z okna – `send-image`.
#[tokio::test(flavor = "multi_thread")]
async fn api3_images() {
    let png = b"\x89PNG\r\n\x1a\nobrazek".to_vec();
    let name = format!("{}.png", hejka_xmpp::sha1_hex(&png));
    let host = Arc::new(TestHost::default());
    let mut cfg = config(3, None);
    cfg.host = Some(host.clone());
    cfg.features = vec!["images".into()];
    let (handle, mut rx, peer) = online(cfg).await;
    // SVG, za dużo obrazków, zły `type` – cała wiadomość odrzucona.
    peer.act(
        "message",
        json!({ "from": "ala", "body": "x", "images": [{ "name": "a", "data": B64.encode("<svg/>") }] }),
    );
    peer.act(
        "message",
        json!({ "from": "ala", "body": "x", "images": [{ "name": "a", "type": "image/gif", "data": B64.encode(&png) }] }),
    );
    peer.act(
        "message",
        json!({ "from": "ala", "body": "Zobacz {image:kot.png} i {image:../x}",
                "images": [{ "name": "kot.png", "type": "image/png", "data": B64.encode(&png) }] }),
    );
    let Event::Message { body, .. } = next(&mut rx).await else {
        panic!("wiadomość")
    };
    assert_eq!(body, format!("Zobacz {{image:{name}}} i [obrazek ../x]"));
    // Obrazek bez znacznika i bez tekstu – sam znacznik.
    peer.act(
        "message",
        json!({ "from": "ala", "body": "", "images": [{ "name": "b", "data": B64.encode(&png) }] }),
    );
    let Event::Message { body, .. } = next(&mut rx).await else {
        panic!("wiadomość")
    };
    assert_eq!(body, format!("{{image:{name}}}"));
    assert_eq!(host.images.lock().unwrap().len(), 2);
    handle.send(Command::Plugin {
        name: "send-image".into(),
        data: json!({ "to": "bob@demo", "name": "zdjęcie/1.png", "data": B64.encode(&png) }),
    });
    let mut peer = peer;
    let ev = peer.event("send-image").await;
    assert_eq!(
        (ev["to"].as_str(), ev["type"].as_str()),
        (Some("bob"), Some("image/png"))
    );
    assert!(!ev["name"].as_str().unwrap().contains('/'));
    handle.send(Command::Plugin {
        name: "send-image".into(),
        data: json!({ "to": "bob@demo", "name": "a.svg", "data": B64.encode("<svg/>") }),
    });
    assert!(matches!(next(&mut rx).await, Event::Error(_)));
    handle.send(Command::Disconnect);
    until(&mut rx, |e| *e == Event::Closed).await;

    // Sieć bez `images`: wiadomość z obrazkami odrzucona, treść bez zmian.
    let (handle, mut rx, peer) = online(config(3, None)).await;
    peer.act(
        "message",
        json!({ "from": "ala", "body": "x", "images": [{ "name": "a", "data": B64.encode(&png) }] }),
    );
    peer.act("message", json!({ "from": "ala", "body": "{image:a}" }));
    let Event::Message { body, .. } = next(&mut rx).await else {
        panic!("wiadomość")
    };
    assert_eq!(body, "{image:a}");
    handle.send(Command::Disconnect);
    until(&mut rx, |e| *e == Event::Closed).await;
}

/// Pliki (API 3, `files`): odbiór po zgodzie użytkownika porcjami w zgłoszonym rozmiarze, odmowa,
/// wysyłka porcjami na prośbę wtyczki, przerwanie, koniec sesji; bez `files` – odmowa.
#[tokio::test(flavor = "multi_thread")]
async fn api3_files() {
    let host = Arc::new(TestHost::default());
    let mut cfg = config(3, None);
    cfg.host = Some(host.clone());
    cfg.features = vec!["files".into()];
    let (handle, mut rx, mut peer) = online(cfg).await;
    let sync = |peer: &Peer| peer.act("storage-get", json!({ "key": "x" }));
    // Numer z puli programu, zły rozmiar – odrzucone; dobre zgłoszenie – do programu.
    peer.act(
        "file-offer",
        json!({ "transfer": OUT_BASE_TEST, "from": "ala", "name": "a", "size": 3 }),
    );
    peer.act(
        "file-offer",
        json!({ "transfer": 1, "from": "ala", "name": "a", "size": 0 }),
    );
    peer.act(
        "file-offer",
        json!({ "transfer": 1, "from": "ala", "name": "../notatka.txt", "size": 10 }),
    );
    // Dane przed zgodą – odrzucone.
    peer.act(
        "file-data",
        json!({ "transfer": 1, "data": B64.encode("01234") }),
    );
    sync(&peer);
    peer.event("storage").await;
    {
        let offers = host.offers.lock().unwrap();
        assert_eq!(offers.len(), 1);
        assert_eq!(
            (offers[0].0, offers[0].1.as_str(), offers[0].3),
            (1, "ala@demo", 10)
        );
        assert!(!offers[0].2.contains('/'));
    }
    handle.send(Command::Plugin {
        name: "file-answer".into(),
        data: json!({ "transfer": 1, "accept": true }),
    });
    assert_eq!(peer.event("file-accept").await, json!({ "transfer": 1 }));
    peer.act(
        "file-data",
        json!({ "transfer": 1, "data": B64.encode("01234") }),
    );
    // Reszta danych i koniec – plik odebrany.
    peer.act(
        "file-data",
        json!({ "transfer": 1, "data": B64.encode("56789") }),
    );
    peer.act("file-done", json!({ "transfer": 1 }));
    sync(&peer);
    peer.event("storage").await;
    assert_eq!(host.received.lock().unwrap()[&1], b"0123456789");
    assert_eq!(host.ends.lock().unwrap().pop(), Some((1, Ok(()))));
    // Drugi plik: dane ponad rozmiar – przerwany, wtyczka dostaje `file-cancel`.
    peer.act(
        "file-offer",
        json!({ "transfer": 2, "from": "ala", "name": "b", "size": 2 }),
    );
    sync(&peer);
    peer.event("storage").await;
    handle.send(Command::Plugin {
        name: "file-answer".into(),
        data: json!({ "transfer": 2, "accept": true }),
    });
    peer.event("file-accept").await;
    peer.act(
        "file-data",
        json!({ "transfer": 2, "data": B64.encode("abc") }),
    );
    assert_eq!(peer.event("file-cancel").await, json!({ "transfer": 2 }));
    assert!(matches!(host.ends.lock().unwrap().pop(), Some((2, Err(_)))));
    // Odmowa użytkownika.
    peer.act(
        "file-offer",
        json!({ "transfer": 3, "from": "ala", "name": "c", "size": 2 }),
    );
    sync(&peer);
    peer.event("storage").await;
    handle.send(Command::Plugin {
        name: "file-answer".into(),
        data: json!({ "transfer": 3, "accept": false }),
    });
    assert_eq!(peer.event("file-reject").await, json!({ "transfer": 3 }));
    // Wysyłka: numer programu, porcje na prośbę wtyczki, ostatnia z `eof`.
    let out = OUT_BASE_TEST + 7;
    handle.send(Command::Plugin {
        name: "file-send".into(),
        data: json!({ "transfer": out, "to": "bob@demo", "name": "raport.txt", "size": OUTGOING.len() }),
    });
    assert_eq!(
        peer.event("file-send").await,
        json!({ "transfer": out, "to": "bob", "name": "raport.txt", "size": OUTGOING.len() })
    );
    peer.act("file-next", json!({ "transfer": out, "max": 10 }));
    let r = peer.event("file-read").await;
    assert_eq!(
        (r["data"].as_str(), r["eof"].as_bool()),
        (Some(B64.encode(&OUTGOING[..10]).as_str()), Some(false))
    );
    peer.act("file-next", json!({ "transfer": out }));
    let r = peer.event("file-read").await;
    assert_eq!(
        (r["data"].as_str(), r["eof"].as_bool()),
        (Some(B64.encode(&OUTGOING[10..]).as_str()), Some(true))
    );
    peer.act("file-done", json!({ "transfer": out }));
    sync(&peer);
    peer.event("storage").await;
    assert_eq!(host.ends.lock().unwrap().pop(), Some((out, Ok(()))));
    // Wiadomość głosowa: `voice` przechodzi tylko jako prawdziwe `true`.
    for (voice, passed) in [
        (json!(true), true),
        (json!("true"), false),
        (json!(1), false),
    ] {
        let t = out + 10 + u32::from(passed);
        handle.send(Command::Plugin {
            name: "file-send".into(),
            data: json!({ "transfer": t, "to": "bob@demo", "name": "1.m4a", "size": 5, "voice": voice }),
        });
        let ev = peer.event("file-send").await;
        assert_eq!(ev.get("voice") == Some(&json!(true)), passed, "{ev}");
        handle.send(Command::Plugin {
            name: "file-cancel".into(),
            data: json!({ "transfer": t }),
        });
        peer.event("file-cancel").await;
    }
    // Przerwanie przez użytkownika i koniec sesji z trwającym odbiorem.
    handle.send(Command::Plugin {
        name: "file-send".into(),
        data: json!({ "transfer": out + 1, "to": "bob@demo", "name": "x", "size": 5 }),
    });
    peer.event("file-send").await;
    handle.send(Command::Plugin {
        name: "file-cancel".into(),
        data: json!({ "transfer": out + 1 }),
    });
    assert_eq!(
        peer.event("file-cancel").await,
        json!({ "transfer": out + 1 })
    );
    peer.act(
        "file-offer",
        json!({ "transfer": 4, "from": "ala", "name": "d", "size": 2 }),
    );
    sync(&peer);
    peer.event("storage").await;
    handle.send(Command::Disconnect);
    until(&mut rx, |e| *e == Event::Closed).await;
    assert!(matches!(host.ends.lock().unwrap().pop(), Some((4, Err(_)))));

    // Sieć bez `files`: zgłoszenie odrzucone, wysyłka – komunikat.
    let host = Arc::new(TestHost::default());
    let mut cfg = config(3, None);
    cfg.host = Some(host.clone());
    let (handle, mut rx, peer) = online(cfg).await;
    peer.act(
        "file-offer",
        json!({ "transfer": 1, "from": "ala", "name": "a", "size": 3 }),
    );
    handle.send(Command::Plugin {
        name: "file-send".into(),
        data: json!({ "transfer": OUT_BASE_TEST, "to": "bob@demo", "name": "x", "size": 5 }),
    });
    assert!(matches!(next(&mut rx).await, Event::Error(_)));
    assert!(host.offers.lock().unwrap().is_empty());
    handle.send(Command::Disconnect);
    until(&mut rx, |e| *e == Event::Closed).await;
}

const OUT_BASE_TEST: u32 = FILE_OUT_BASE;

/// Funkcje sieci API 3 (`vcard`, `typing`, `blocking`): bez wpisu – wizytówka od razu pusta, stan
/// pisania nie idzie do wtyczki, blokowanie – komunikat; z `vcard` – zapis własnej wizytówki.
#[tokio::test(flavor = "multi_thread")]
async fn api3_features_vcard_typing_blocking() {
    let (handle, mut rx, mut peer) = online(config(3, None)).await;
    handle.send(Command::RequestVCard {
        jid: Some("bob@demo".into()),
    });
    assert_eq!(
        next(&mut rx).await,
        Event::VCard {
            jid: Some("bob@demo".into()),
            card: Box::default()
        }
    );
    handle.send(Command::SetBlocked {
        jids: vec!["bob@demo".into()],
        block: true,
    });
    assert!(matches!(next(&mut rx).await, Event::Error(_)));
    handle.send(Command::SendChatState {
        to: "bob@demo".into(),
        state: ChatState::Composing,
    });
    handle.send(Command::SendMessage {
        to: "bob@demo".into(),
        body: "x".into(),
        id: None,
    });
    // Pierwsze zdarzenie po wiadomości – sama wiadomość (stanu pisania nie było).
    let line = tokio::time::timeout(Duration::from_secs(10), peer.lines.recv())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(line["event"], "send-message");
    handle.send(Command::Disconnect);
    until(&mut rx, |e| *e == Event::Closed).await;

    let mut cfg = config(3, None);
    cfg.features = vec!["vcard".into(), "typing".into(), "blocking".into()];
    let (handle, mut rx, mut peer) = online(cfg).await;
    let card = hejka_core::vcard::VCard {
        full_name: "Ja\u{7} Sam".into(),
        ..Default::default()
    };
    handle.send(Command::PublishVCard(Box::new(card)));
    let ev = peer.event("vcard-set").await;
    assert_eq!(ev["card"]["full_name"], "Ja  Sam");
    peer.act("vcard-saved", json!({}));
    assert_eq!(next(&mut rx).await, Event::VCardSaved);
    handle.send(Command::SendChatState {
        to: "bob@demo".into(),
        state: ChatState::Composing,
    });
    assert_eq!(peer.event("chat-state").await["state"], "composing");
    handle.send(Command::Disconnect);
    until(&mut rx, |e| *e == Event::Closed).await;
}

/// API 3, `avatar`: własny awatar – obrazek sprawdzony (rodzaj, limit) przed `avatar-set`,
/// `avatar-saved` tylko po zapisie w toku; po nim program ma obrazek (albo jego brak) od razu.
#[tokio::test(flavor = "multi_thread")]
async fn api3_own_avatar() {
    use hejka_xmpp::AvatarImage;
    let png = b"\x89PNG\r\n\x1a\nobrazek".to_vec();
    let img = |data: Vec<u8>| AvatarImage {
        data,
        width: 96,
        height: 96,
    };
    // Bez funkcji `avatar` – komunikat, nic do wtyczki.
    let (handle, mut rx, _peer) = online(config(3, None)).await;
    handle.send(Command::PublishAvatar(Some(img(png.clone()))));
    assert!(matches!(next(&mut rx).await, Event::Error(_)));
    handle.send(Command::Disconnect);
    until(&mut rx, |e| *e == Event::Closed).await;

    let mut cfg = config(3, None);
    cfg.features = vec!["avatar".into()];
    let (handle, mut rx, mut peer) = online(cfg).await;
    // „Zapisano” bez zapisu w toku – odrzucone (następne zdarzenie to już komunikat niżej).
    peer.act("avatar-saved", json!({}));
    // Nie obrazek i obrazek ponad limit – komunikat, bez zdarzenia.
    handle.send(Command::PublishAvatar(Some(img(b"GIF? nie".to_vec()))));
    assert!(matches!(next(&mut rx).await, Event::Error(_)));
    let mut big = png.clone();
    big.resize(MAX_OWN_AVATAR + 1, 0);
    handle.send(Command::PublishAvatar(Some(img(big))));
    assert!(matches!(next(&mut rx).await, Event::Error(_)));
    handle.send(Command::PublishAvatar(Some(img(png.clone()))));
    let ev = peer.event("avatar-set").await;
    assert_eq!(ev["type"], "image/png");
    assert_eq!(ev["width"], 96);
    assert_eq!(B64.decode(ev["data"].as_str().unwrap()).unwrap(), png);
    peer.act("avatar-saved", json!({}));
    assert_eq!(next(&mut rx).await, Event::AvatarPublished);
    assert_eq!(
        next(&mut rx).await,
        Event::Avatar {
            jid: "ja@demo".into(),
            hash: hejka_xmpp::sha1_hex(&png),
            data: png,
        }
    );
    // Usunięcie: `data: null`, po zapisie – brak awatara.
    handle.send(Command::PublishAvatar(None));
    assert!(peer.event("avatar-set").await["data"].is_null());
    peer.act("avatar-saved", json!({}));
    assert_eq!(next(&mut rx).await, Event::AvatarPublished);
    assert_eq!(
        next(&mut rx).await,
        Event::AvatarHint {
            jid: "ja@demo".into(),
            hash: None,
            pep: false,
        }
    );
    handle.send(Command::Disconnect);
    until(&mut rx, |e| *e == Event::Closed).await;
}

/// API 3: pliki użytkownika – okno zapisu i wyboru tylko po poleceniu, jedno naraz, odpowiedź
/// tylko na czekającą prośbę; treść pliku sprawdzona (UTF-8 jako tekst, inne – base64).
#[tokio::test(flavor = "multi_thread")]
async fn api3_user_files() {
    let host = Arc::new(TestHost::default());
    let mut cfg = config(3, None);
    cfg.host = Some(host.clone());
    let (handle, mut rx, mut peer) = online(cfg).await;
    let sync = |peer: &Peer| peer.act("storage-get", json!({ "key": "x" }));
    let command = |handle: &Handle| {
        handle.send(Command::Plugin {
            name: "command".into(),
            data: json!({ "command": "eksport" }),
        })
    };
    // Bez polecenia użytkownika – odmowa.
    peer.act(
        "save-file",
        json!({ "request": 1, "name": "a.xml", "text": "x" }),
    );
    sync(&peer);
    peer.event("storage").await;
    assert!(host.saves.lock().unwrap().is_empty());
    // Po poleceniu: zapis z oczyszczoną nazwą; drugie okno – odmowa (jedno na polecenie).
    command(&handle);
    peer.event("command").await;
    peer.act(
        "save-file",
        json!({ "request": 2, "name": "../lista/kontakty.xml", "text": "<ContactBook/>" }),
    );
    peer.act("open-file", json!({ "request": 3, "title": "Import" }));
    sync(&peer);
    peer.event("storage").await;
    {
        let saves = host.saves.lock().unwrap();
        assert_eq!(saves.len(), 1);
        assert_eq!(saves[0].0, 2);
        assert!(!saves[0].1.contains('/') && saves[0].1.ends_with("kontakty.xml"));
        assert_eq!(saves[0].2, "<ContactBook/>");
    }
    assert!(host.opens.lock().unwrap().is_empty());
    // Odpowiedź na inną prośbę – pominięta; na czekającą – zdarzenie, potem już nie.
    let reply = |handle: &Handle, name: &str, data: Value| {
        handle.send(Command::Plugin {
            name: name.into(),
            data,
        })
    };
    reply(
        &handle,
        "save-file-reply",
        json!({ "request": 9, "saved": true }),
    );
    reply(
        &handle,
        "open-file-reply",
        json!({ "request": 2, "data": "eA==" }),
    );
    reply(
        &handle,
        "save-file-reply",
        json!({ "request": 2, "saved": true }),
    );
    assert_eq!(
        peer.event("save-file-reply").await,
        json!({ "request": 2, "saved": true })
    );
    reply(
        &handle,
        "save-file-reply",
        json!({ "request": 2, "saved": true }),
    );

    // Wybór pliku: tekst UTF-8 (bez BOM), inne kodowanie – base64, rezygnacja, błąd, za duży.
    let open = |handle: &Handle, peer: &Peer, request: u32| {
        command(handle);
        peer.act(
            "open-file",
            json!({ "request": request, "title": "Import\nlisty" }),
        );
    };
    open(&handle, &peer, 4);
    peer.event("command").await;
    reply(
        &handle,
        "open-file-reply",
        json!({ "request": 4, "name": "C:\\lista.txt", "data": B64.encode("\u{feff}Zażółć") }),
    );
    let r = peer.event("open-file-reply").await;
    assert_eq!(r["text"], "Zażółć");
    assert!(!r["name"].as_str().unwrap().contains('\\'));
    assert_eq!(host.opens.lock().unwrap()[0], (4, "Import listy".into()));
    open(&handle, &peer, 5);
    peer.event("command").await;
    reply(
        &handle,
        "open-file-reply",
        json!({ "request": 5, "data": B64.encode([0xb9u8, 0xea]) }),
    );
    let r = peer.event("open-file-reply").await;
    assert_eq!(r["data"], B64.encode([0xb9u8, 0xea]));
    assert!(r.get("text").is_none());
    open(&handle, &peer, 6);
    peer.event("command").await;
    reply(&handle, "open-file-reply", json!({ "request": 6 }));
    assert_eq!(peer.event("open-file-reply").await, json!({ "request": 6 }));
    open(&handle, &peer, 7);
    peer.event("command").await;
    let big = B64.encode(vec![b'a'; MAX_USER_FILE + 1]);
    reply(
        &handle,
        "open-file-reply",
        json!({ "request": 7, "data": big }),
    );
    let r = peer.event("open-file-reply").await;
    assert!(r["error"].as_str().unwrap().contains("za duży"), "{r}");
    handle.send(Command::Disconnect);
    until(&mut rx, |e| *e == Event::Closed).await;
}

/// Serwer HTTP jednego żądania na tym komputerze: oddaje odebrane żądanie, odsyła `reply`.
async fn http_once(
    reply: &'static [u8],
) -> (std::net::SocketAddr, tokio::task::JoinHandle<String>) {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = l.local_addr().unwrap();
    let h = tokio::spawn(async move {
        let (mut s, _) = l.accept().await.unwrap();
        let mut req = Vec::new();
        let mut buf = [0u8; 4096];
        loop {
            let n = s.read(&mut buf).await.unwrap();
            req.extend_from_slice(&buf[..n]);
            if let Some(end) = req.windows(4).position(|w| w == b"\r\n\r\n") {
                let head = String::from_utf8_lossy(&req[..end]).to_ascii_lowercase();
                let len = head
                    .lines()
                    .find_map(|l| l.strip_prefix("content-length: "))
                    .and_then(|v| v.trim().parse::<usize>().ok())
                    .unwrap_or(0);
                if req.len() >= end + 4 + len {
                    break;
                }
            }
            if n == 0 {
                break;
            }
        }
        s.write_all(reply).await.unwrap();
        s.shutdown().await.ok();
        String::from_utf8_lossy(&req).into_owned()
    });
    (addr, h)
}

/// API 3 `http-request`: metoda, nagłówki z listy, formularz i plik z transferu programu;
/// odpowiedź z każdym kodem i wybranymi nagłówkami. Odmowy: nagłówek spoza listy, token po
/// `http://`, treść przy GET, host spoza listy – od razu `http-response` z błędem.
#[tokio::test(flavor = "multi_thread")]
async fn api3_http_request() {
    let host = Arc::new(TestHost::default());
    let mut cfg = config(3, None);
    cfg.host = Some(host.clone());
    cfg.features = vec!["files".into()];
    cfg.http = vec!["*.example.com".into(), "plain.example.org".into()];
    cfg.http_plain = vec!["plain.example.org".into()];
    let (addr, server) = http_once(
        b"HTTP/1.1 403 Forbidden\r\nContent-Type: application/json\r\nSet-Cookie: s=1\r\nX-Limit: 5\r\nContent-Length: 13\r\n\r\n{\"error\":\"l\"}",
    )
    .await;
    cfg.http_test = Some(addr);
    let (handle, mut rx, mut peer) = online(cfg).await;
    let sync = |peer: &Peer| peer.act("storage-get", json!({ "key": "x" }));
    for bad in [
        json!({ "request": 1, "method": "GET", "url": "https://api.example.com/", "headers": { "Host": "x" } }),
        json!({ "request": 1, "method": "GET", "url": "https://api.example.com/", "headers": { "Cookie": "a" } }),
        json!({ "request": 1, "method": "GET", "url": "http://plain.example.org/", "headers": { "Authorization": "IMToken t" } }),
        json!({ "request": 1, "method": "GET", "url": "https://api.example.com/", "body": "x" }),
        json!({ "request": 1, "method": "TRACE", "url": "https://api.example.com/" }),
        json!({ "request": 1, "method": "GET", "url": "https://example.net/" }),
        json!({ "request": 1, "method": "POST", "url": "https://api.example.com/", "body": "a", "form": {} }),
        json!({ "request": 1, "method": "PUT", "url": "https://api.example.com/", "file": 5 }),
    ] {
        peer.act("http-request", bad);
    }
    // Odmowa – od razu odpowiedź z błędem (wtyczka nie czeka bez końca), bez wartości nagłówków.
    for _ in 0..8 {
        let r = peer.event("http-response").await;
        assert_eq!((&r["request"], &r["ok"]), (&json!(1), &json!(false)), "{r}");
        let e = r["error"].as_str().unwrap();
        assert!(!e.is_empty() && !e.contains("IMToken"), "{e}");
    }
    sync(&peer);
    peer.event("storage").await;
    peer.act(
        "http-request",
        json!({ "request": 2, "method": "POST", "url": "https://vegas.example.com/r/pl:1",
                "headers": { "Authorization": "IMToken sekret", "Accept": "application/json" },
                "form": [["gender", 2], ["age_ranges[]", "16,30"]] }),
    );
    let r = peer.event("http-response").await;
    assert_eq!(r["request"], 2);
    assert_eq!(r["ok"], true);
    assert_eq!(r["status"], 403);
    assert_eq!(r["headers"]["x-limit"], "5");
    assert!(r["headers"].get("set-cookie").is_none());
    assert_eq!(
        B64.decode(r["data"].as_str().unwrap()).unwrap(),
        b"{\"error\":\"l\"}"
    );
    let req = server.await.unwrap();
    assert!(req.starts_with("POST /r/pl:1 HTTP/1.1\r\n"), "{req}");
    assert!(req.contains("Host: vegas.example.com\r\n"));
    assert!(req.contains("Authorization: IMToken sekret\r\n"));
    assert!(req.contains("Content-Type: application/x-www-form-urlencoded\r\n"));
    assert!(req.ends_with("\r\n\r\ngender=2&age_ranges%5B%5D=16%2C30"));
    // Plik z transferu programu jako treść PUT.
    handle.send(Command::Disconnect);
    until(&mut rx, |e| *e == Event::Closed).await;
    let (addr, server) = http_once(
        b"HTTP/1.1 201 Created\r\nX-Gged-Target-Path: /OUTBOX/a.txt\r\nContent-Length: 0\r\n\r\n",
    )
    .await;
    let mut cfg = config(3, None);
    cfg.host = Some(host.clone());
    cfg.features = vec!["files".into()];
    cfg.http = vec!["drive.example.com".into()];
    cfg.http_test = Some(addr);
    let (handle, mut rx, mut peer) = online(cfg).await;
    let out = OUT_BASE_TEST + 1;
    handle.send(Command::Plugin {
        name: "file-send".into(),
        data: json!({ "transfer": out, "to": "bob@demo", "name": "a.txt", "size": OUTGOING.len() }),
    });
    peer.event("file-send").await;
    peer.act(
        "http-request",
        json!({ "request": 3, "method": "PUT", "url": "https://drive.example.com/me/a.txt",
                "headers": { "X-Gged-Upload-Id": "77", "Content-Type": "text/plain" }, "file": out }),
    );
    let r = peer.event("http-response").await;
    assert_eq!(r["status"], 201);
    assert_eq!(r["headers"]["x-gged-target-path"], "/OUTBOX/a.txt");
    let req = server.await.unwrap();
    assert!(req.contains("X-Gged-Upload-Id: 77\r\n"), "{req}");
    assert!(req.ends_with(std::str::from_utf8(OUTGOING).unwrap()));
    // Ten sam plik drugi raz – odmowa (już przeczytany); koniec transferu – akcją wtyczki.
    peer.act(
        "http-request",
        json!({ "request": 4, "method": "PUT", "url": "https://drive.example.com/me/a.txt", "file": out }),
    );
    let r = peer.event("http-response").await;
    assert_eq!((&r["request"], &r["ok"]), (&json!(4), &json!(false)));
    peer.act("file-done", json!({ "transfer": out }));
    sync(&peer);
    peer.event("storage").await;
    assert_eq!(host.ends.lock().unwrap().pop(), Some((out, Ok(()))));
    handle.send(Command::Disconnect);
    until(&mut rx, |e| *e == Event::Closed).await;
}

/// API 3 `open-url` i `open`: tylko po poleceniu użytkownika albo odpowiedzi w oknie wtyczki,
/// raz na takie działanie; adres https://, okno ze stałej listy dla kontaktu tej sieci.
#[tokio::test(flavor = "multi_thread")]
async fn api3_open_after_user_action() {
    let host = Arc::new(TestHost::default());
    let mut cfg = config(3, None);
    cfg.host = Some(host.clone());
    let (handle, mut rx, mut peer) = online(cfg).await;
    let sync = |peer: &Peer| peer.act("storage-get", json!({ "key": "x" }));
    // Bez działania użytkownika – odmowa.
    peer.act("open-url", json!({ "url": "https://example.com/konto" }));
    sync(&peer);
    peer.event("storage").await;
    assert!(host.shown.lock().unwrap().is_empty());
    assert!(matches!(
        until(&mut rx, |e| matches!(e, Event::Error(_))).await,
        Event::Error(e) if e.contains("tylko po poleceniu użytkownika")
    ));
    handle.send(Command::Plugin {
        name: "command".into(),
        data: json!({ "command": "konto" }),
    });
    peer.event("command").await;
    for bad in [
        json!({ "url": "http://example.com/" }),
        json!({ "url": "https://example.com/a b" }),
        json!({ "url": "javascript:alert(1)" }),
    ] {
        peer.act("open-url", bad);
    }
    peer.act("open", json!({ "window": "settings", "id": "eve" }));
    peer.act("open", json!({ "window": "chat", "id": "eve@x" }));
    peer.act(
        "open-url",
        json!({ "url": "https://example.com/konto?code=1" }),
    );
    peer.act("open-url", json!({ "url": "https://example.com/drugi" }));
    sync(&peer);
    peer.event("storage").await;
    assert_eq!(
        *host.shown.lock().unwrap(),
        vec![Open::Url("https://example.com/konto?code=1".into())]
    );
    // Odpowiedź w oknie wtyczki – jedno okno programu.
    peer.act(
        "dialog",
        json!({ "request": 1, "title": "Wylosowano", "buttons": ["ok"] }),
    );
    sync(&peer);
    peer.event("storage").await;
    handle.send(Command::Plugin {
        name: "dialog-reply".into(),
        data: json!({ "request": 1, "button": "ok" }),
    });
    peer.event("dialog-reply").await;
    peer.act("open", json!({ "window": "chat", "id": "eve" }));
    peer.act("open", json!({ "window": "vcard", "id": "eve" }));
    sync(&peer);
    peer.event("storage").await;
    assert_eq!(
        host.shown.lock().unwrap().last(),
        Some(&Open::Chat("eve@demo".into()))
    );
    assert_eq!(host.shown.lock().unwrap().len(), 2);
    handle.send(Command::Disconnect);
    until(&mut rx, |e| *e == Event::Closed).await;
}

/// Akcja `info` (program 0.8.5): pary napis – wartość z limitami, pusty napis i zły kształt – błąd.
#[test]
fn info_rows_are_checked() {
    use crate::session::{MAX_INFO_ROWS, MAX_INFO_VALUE, info_rows};
    let rows =
        info_rows(&json!({ "rows": [["GG Premium", "aktywne\u{7}"], ["Pusta", ""]] })).unwrap();
    assert_eq!(
        rows,
        vec![
            ("GG Premium".to_owned(), "aktywne".to_owned()),
            ("Pusta".to_owned(), String::new())
        ]
    );
    let long = "x".repeat(MAX_INFO_VALUE + 50);
    assert_eq!(
        info_rows(&json!({ "rows": [["A", long]] })).unwrap()[0]
            .1
            .chars()
            .count(),
        MAX_INFO_VALUE
    );
    assert!(info_rows(&json!({ "rows": [["", "x"]] })).is_err());
    assert!(info_rows(&json!({ "rows": [["A"]] })).is_err());
    assert!(info_rows(&json!({})).is_err());
    let many: Vec<_> = (0..=MAX_INFO_ROWS)
        .map(|i| json!([format!("w{i}"), "v"]))
        .collect();
    assert!(info_rows(&json!({ "rows": many })).is_err());
}

/// API 3 `media` w wiadomości: zły odnośnik (http://, host spoza listy, za dużo, nagłówek) nie
/// gubi wiadomości i niczego nie pobiera; dobry – sesja pobiera plik z `User-Agent` sieci
/// i oddaje go programowi z adresem nadawcy i oczyszczoną nazwą.
#[tokio::test(flavor = "multi_thread")]
async fn api3_message_media() {
    let host = Arc::new(TestHost::default());
    let mut cfg = config(3, None);
    cfg.host = Some(host.clone());
    cfg.features = vec!["files".into()];
    cfg.http = vec!["drive.example.com".into()];
    let (addr, server) =
        http_once(b"HTTP/1.1 200 OK\r\nContent-Length: 8\r\n\r\nOggS\0\x02ab").await;
    cfg.http_test = Some(addr);
    let (_handle, mut rx, peer) = online(cfg).await;
    let link = |url: &str| json!({ "url": url, "name": "../glos.ogg" });
    for media in [
        json!([link("http://drive.example.com/a")]),
        json!([link("https://example.net/a")]),
        Value::Array(vec![link("https://drive.example.com/a"); 5]),
        json!([{ "url": "https://drive.example.com/a", "user_agent": "a\r\nX: b" }]),
        json!([{ "url": "https://drive.example.com/a", "cookie": "a=1; b=2" }]),
        json!([{ "url": "https://drive.example.com/a", "cookie": "a=1\r\nX: b" }]),
        json!([{ "url": "https://drive.example.com/a", "cookie": "bez-rownosci" }]),
        json!("https://drive.example.com/a"),
    ] {
        peer.act(
            "message",
            json!({ "from": "ala", "body": "zly", "media": media }),
        );
        until(
            &mut rx,
            |e| matches!(e, Event::Message { body, .. } if body == "zly"),
        )
        .await;
    }
    assert!(host.media.lock().unwrap().is_empty());
    peer.act(
        "message",
        json!({ "from": "ala", "body": "Wiadomość głosowa",
                "media": [{ "url": "https://drive.example.com/f/1", "name": "../glos.ogg",
                            "user_agent": "GG-Android/4.39.16", "cookie": "Ab-1_x=1" }] }),
    );
    until(
        &mut rx,
        |e| matches!(e, Event::Message { body, .. } if body == "Wiadomość głosowa"),
    )
    .await;
    let req = server.await.unwrap();
    assert!(req.starts_with("GET /f/1 HTTP/1.1\r\n"), "{req}");
    assert!(req.contains("User-Agent: GG-Android/4.39.16\r\n"), "{req}");
    assert!(req.contains("Cookie: Ab-1_x=1\r\n"), "{req}");
    for _ in 0..50 {
        if !host.media.lock().unwrap().is_empty() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    let media = host.media.lock().unwrap();
    assert_eq!(media.len(), 1);
    assert_eq!(media[0].0, "ala@demo");
    assert!(!media[0].1.contains('/'), "{}", media[0].1);
    assert_eq!(media[0].2, b"OggS\0\x02ab");
}

/// `contact-add` z zaproszeniem od programu – adres wymagany, nazwa i grupy oczyszczone.
#[test]
fn add_with_invite_is_checked() {
    let many: Vec<String> = (0..40).map(|i| format!("g{i}")).collect();
    let (jid, name, groups) = add_with_invite(&json!({
        "jid": "5@gg", "name": "Ala\u{7}", "groups": ["", "A", "A", 3, many[0]]
    }))
    .unwrap();
    assert_eq!((jid.as_str(), name.as_str()), ("5@gg", "Ala"));
    assert_eq!(groups, ["A", "g0"]);
    let (_, _, g) = add_with_invite(&json!({ "jid": "5@gg", "groups": many })).unwrap();
    assert_eq!(g.len(), contact::MAX_GROUPS);
    assert!(add_with_invite(&json!({ "name": "x" })).is_none());
}

#[test]
fn plugin_presence_priority_is_validated() {
    use serde_json::json;
    assert_eq!(super::presence_priority(&json!({})), Ok(0));
    assert_eq!(
        super::presence_priority(&json!({ "priority": -128 })),
        Ok(-128)
    );
    assert_eq!(
        super::presence_priority(&json!({ "priority": 127 })),
        Ok(127)
    );
    assert!(super::presence_priority(&json!({ "priority": 128 })).is_err());
    assert!(super::presence_priority(&json!({ "priority": "5" })).is_err());
}

/// Wolny port (UDP i TCP) do testów sieci lokalnej.
fn free_port() -> u16 {
    loop {
        let t = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = t.local_addr().unwrap().port();
        if std::net::UdpSocket::bind(("0.0.0.0", port)).is_ok() {
            return port;
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn lan_udp_and_incoming_tcp() {
    let (pu, pt, other) = (free_port(), free_port(), free_port());
    let mut cfg = config(3, None);
    cfg.lan = vec![pu, pt];
    let (handle, mut rx, mut peer) = online(cfg).await;
    // Port spoza `protocol.lan` – odrzucony (pakiet na niego nie dociera do wtyczki).
    peer.act("udp-bind", json!({ "port": other }));
    peer.act("udp-bind", json!({ "port": pu }));
    peer.act("tcp-listen", json!({ "port": pt }));
    tokio::time::sleep(Duration::from_millis(300)).await;
    let probe = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
    probe.send_to(b"inny", ("127.0.0.1", other)).unwrap();
    probe.send_to(b"hej", ("127.0.0.1", pu)).unwrap();
    let d = peer.event("udp-data").await;
    assert_eq!(d["port"], pu);
    assert_eq!(d["from"], "127.0.0.1");
    assert_eq!(d["data"], B64.encode("hej"));
    // Wysłanie do siebie (ten sam komputer) – wraca jako `udp-data`; adres spoza sieci lokalnej
    // i port spoza listy – odrzucone.
    peer.act(
        "udp-send",
        json!({ "port": pu, "to": "8.8.8.8", "to_port": pu, "data": B64.encode("x") }),
    );
    peer.act(
        "udp-send",
        json!({ "port": pu, "to": "127.0.0.1", "to_port": other, "data": B64.encode("x") }),
    );
    peer.act(
        "udp-send",
        json!({ "port": pu, "to": "127.0.0.1", "to_port": pu, "data": B64.encode("echo") }),
    );
    let d = peer.event("udp-data").await;
    assert_eq!(d["data"], B64.encode("echo"));
    // Połączenie przychodzące: numer od programu, dane jak z każdego gniazda (wtyczka
    // „Przekaźnik” wykonuje wiersze akcji z dowolnego gniazda).
    let mut tcp = tokio::net::TcpStream::connect(("127.0.0.1", pt))
        .await
        .unwrap();
    let a = peer.event("socket-accepted").await;
    assert!(a["socket"].as_u64().unwrap() >= u64::from(lan::ACCEPT_BASE));
    assert_eq!(
        (a["from"].as_str(), a["port"].as_u64()),
        (Some("127.0.0.1"), Some(u64::from(pt)))
    );
    tcp.write_all(b"{\"action\":\"error\",\"args\":{\"text\":\"z sieci lokalnej\"}}\n")
        .await
        .unwrap();
    let e = until(&mut rx, |e| matches!(e, Event::Error(_))).await;
    assert_eq!(e, Event::Error("z sieci lokalnej".into()));
    handle.send(Command::Disconnect);
    until(&mut rx, |e| *e == Event::Closed).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn lan_port_in_use_and_without_lan() {
    let busy = std::net::UdpSocket::bind(("0.0.0.0", 0)).unwrap();
    let port = busy.local_addr().unwrap().port();
    let mut cfg = config(3, None);
    cfg.lan = vec![port];
    let (handle, mut rx, mut peer) = online(cfg).await;
    peer.act("udp-bind", json!({ "port": port }));
    let e = peer.event("lan-error").await;
    assert_eq!(
        (e["port"].as_u64(), e["kind"].as_str()),
        (Some(u64::from(port)), Some("udp"))
    );
    handle.send(Command::Disconnect);
    until(&mut rx, |e| *e == Event::Closed).await;
    // Bez `protocol.lan` – akcje odrzucone, gniazdo nie powstaje.
    drop(busy);
    let (handle, mut rx, peer) = online(config(3, None)).await;
    peer.act("udp-bind", json!({ "port": port }));
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(std::net::UdpSocket::bind(("0.0.0.0", port)).is_ok());
    handle.send(Command::Disconnect);
    until(&mut rx, |e| *e == Event::Closed).await;
}

#[test]
fn lan_addresses() {
    use std::net::Ipv4Addr;
    for ok in [
        "192.168.1.5",
        "10.0.0.1",
        "172.16.4.4",
        "169.254.1.1",
        "127.0.0.1",
    ] {
        assert!(lan::lan_addr(ok.parse().unwrap()), "{ok}");
    }
    for bad in ["8.8.8.8", "172.32.0.1", "100.64.0.1", "255.255.255.255"] {
        assert!(!lan::lan_addr(bad.parse().unwrap()), "{bad}");
    }
    assert!(Ipv4Addr::BROADCAST.is_broadcast());
}

#[test]
fn start_gives_host_utc_offset() {
    let cfg = config(3, None);
    let m = start_message(&cfg, 60);
    assert_eq!(m["host"]["utc_offset"], 60);
    assert_eq!(m["host"]["api"], API);
    // Spoza zakresu stref – przycięte.
    assert_eq!(start_message(&cfg, -5000)["host"]["utc_offset"], -840);
    assert!(utc_offset_minutes().abs() <= MAX_UTC_OFFSET);
}

/// Serwer HTTP na kolejne żądania: odpowiedzi po kolei, zwraca treść każdego żądania.
async fn http_many(
    replies: Vec<&'static [u8]>,
) -> (std::net::SocketAddr, tokio::task::JoinHandle<Vec<String>>) {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = l.local_addr().unwrap();
    let h = tokio::spawn(async move {
        let mut all = Vec::new();
        for reply in replies {
            let (mut s, _) = l.accept().await.unwrap();
            let mut req = Vec::new();
            let mut buf = [0u8; 4096];
            loop {
                let n = s.read(&mut buf).await.unwrap();
                req.extend_from_slice(&buf[..n]);
                if n == 0 || req.windows(4).any(|w| w == b"\r\n\r\n") {
                    break;
                }
            }
            s.write_all(reply).await.unwrap();
            s.shutdown().await.ok();
            all.push(String::from_utf8_lossy(&req).into_owned());
        }
        all
    });
    (addr, h)
}

/// API 3 (0.9.4): losowość w `start`/`connect` i `random-get`, czas programu w zdarzeniach,
/// `PATCH`, ciasteczka sesji (wtyczka ich nie widzi), własne nagłówki z `plugin.headers`.
#[tokio::test(flavor = "multi_thread")]
async fn api3_entropy_time_cookies_headers() {
    let host = Arc::new(TestHost::default());
    let mut cfg = config(3, None);
    cfg.host = Some(host.clone());
    cfg.http = vec!["*.example.com".into()];
    cfg.headers = vec!["authentication".into()];
    let (addr, server) = http_many(vec![
        b"HTTP/1.1 200 OK\r\nSet-Cookie: sid=s3cr3t; Path=/\r\nContent-Length: 2\r\n\r\nok",
        b"HTTP/1.1 204 No Content\r\n\r\n",
        b"HTTP/1.1 204 No Content\r\n\r\n",
    ])
    .await;
    cfg.http_test = Some(addr);
    let (port, peer) = Peer::start().await;
    cfg.server = Some(("127.0.0.1".into(), port));
    let (handle, mut rx) = spawn(cfg).unwrap();
    let mut peer = peer.await.unwrap();
    let c = peer.event("connect").await;
    let entropy = B64.decode(c["entropy"].as_str().unwrap()).unwrap();
    assert_eq!(entropy.len(), changes::ENTROPY);
    peer.act("connection", json!({ "state": "online" }));
    until(&mut rx, |e| matches!(e, Event::Online { .. })).await;
    peer.act("random-get", json!({ "request": 7, "len": 16 }));
    peer.act("random-get", json!({ "request": 8, "len": 1000 }));
    let r = peer.lines.recv().await.unwrap();
    assert_eq!(r["event"], "random");
    assert_eq!(r["data"]["request"], 7);
    assert_eq!(
        B64.decode(r["data"]["data"].as_str().unwrap())
            .unwrap()
            .len(),
        16
    );
    // Czas programu: UTC w milisekundach i zegar sesji.
    assert!(r["time"]["utc"].as_u64().unwrap() > 1_700_000_000_000);
    assert!(r["time"]["mono"].as_u64().is_some());
    // Pierwsze żądanie zbiera ciasteczko, drugie (PATCH) je wysyła; trzecie – bez `cookies`.
    peer.act(
        "http-request",
        json!({ "request": 1, "method": "POST", "url": "https://login.example.com/a", "body": "x", "cookies": true }),
    );
    let r = peer.event("http-response").await;
    assert_eq!(r["status"], 200);
    assert!(r["headers"].get("set-cookie").is_none(), "{r}");
    peer.act(
        "http-request",
        json!({ "request": 2, "method": "PATCH", "url": "https://login.example.com/b",
                "headers": { "Authentication": "skypetoken=t" }, "body": "{}", "cookies": true }),
    );
    assert_eq!(peer.event("http-response").await["status"], 204);
    peer.act(
        "http-request",
        json!({ "request": 3, "method": "GET", "url": "https://login.example.com/c" }),
    );
    assert_eq!(peer.event("http-response").await["status"], 204);
    // Nagłówek spoza listy i `plugin.headers` – odmowa.
    peer.act(
        "http-request",
        json!({ "request": 4, "method": "GET", "url": "https://login.example.com/d", "headers": { "Proxy-X": "1" } }),
    );
    assert_eq!(peer.event("http-response").await["ok"], false);
    let reqs = server.await.unwrap();
    assert!(
        !reqs[0].to_ascii_lowercase().contains("cookie:"),
        "{}",
        reqs[0]
    );
    assert!(reqs[1].starts_with("PATCH /b HTTP/1.1\r\n"), "{}", reqs[1]);
    assert!(reqs[1].contains("Cookie: sid=s3cr3t\r\n"), "{}", reqs[1]);
    assert!(
        reqs[1].contains("Authentication: skypetoken=t\r\n"),
        "{}",
        reqs[1]
    );
    assert!(!reqs[2].contains("sid=s3cr3t"), "{}", reqs[2]);
    handle.send(Command::Disconnect);
    until(&mut rx, |e| *e == Event::Closed).await;
}

/// API 3 (0.9.4): WebSocket prowadzony przez program – powitanie z nagłówkami i podprotokołem,
/// wiadomości w obie strony, zamknięcie przez serwer, odmowy (adres, nagłówek).
#[tokio::test(flavor = "multi_thread")]
async fn api3_websocket() {
    use futures_util::{SinkExt, StreamExt};
    use tokio_tungstenite::tungstenite::{
        Message as WsMessage,
        handshake::server::{Request, Response},
        protocol::{CloseFrame, frame::coding::CloseCode},
    };
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let ws_port = l.local_addr().unwrap().port();
    let seen = Arc::new(Mutex::new(Vec::<(String, String)>::new()));
    let seen2 = seen.clone();
    let server = tokio::spawn(async move {
        let (s, _) = l.accept().await.unwrap();
        let cb = move |req: &Request, mut resp: Response| {
            let mut h = seen2.lock().unwrap();
            for (n, v) in req.headers() {
                h.push((n.as_str().to_owned(), v.to_str().unwrap_or("").to_owned()));
            }
            h.push(("path".into(), req.uri().to_string()));
            resp.headers_mut()
                .insert("sec-websocket-protocol", "json".parse().unwrap());
            Ok(resp)
        };
        let mut ws = tokio_tungstenite::accept_hdr_async(s, cb).await.unwrap();
        ws.send(WsMessage::Text("witaj".into())).await.unwrap();
        let got = loop {
            match ws.next().await.unwrap().unwrap() {
                WsMessage::Text(t) => break t.as_str().to_owned(),
                _ => continue,
            }
        };
        ws.send(WsMessage::Binary(vec![1u8, 2, 3].into()))
            .await
            .unwrap();
        ws.close(Some(CloseFrame {
            code: CloseCode::from(4000),
            reason: "koniec".into(),
        }))
        .await
        .unwrap();
        while ws.next().await.is_some() {}
        got
    });
    let mut cfg = config(3, None);
    cfg.allow = vec![Allow {
        host: "localhost".into(),
        port: ws_port,
        plain: true,
    }];
    cfg.headers = vec!["authentication".into()];
    let (handle, mut rx, mut peer) = online(cfg).await;
    // Odmowy: host spoza listy, nagłówek spoza list – od razu `ws-closed` z powodem.
    peer.act(
        "ws-open",
        json!({ "socket": 9, "url": "wss://evil.example.org/" }),
    );
    let r = peer.event("ws-closed").await;
    assert_eq!(r["socket"], 9);
    assert!(
        r["error"].as_str().unwrap().contains("evil.example.org"),
        "{r}"
    );
    peer.act(
        "ws-open",
        json!({ "socket": 9, "url": format!("ws://localhost:{ws_port}/"), "headers": { "Cookie": "a=1" } }),
    );
    assert!(
        peer.event("ws-closed").await["error"]
            .as_str()
            .unwrap()
            .contains("Cookie")
    );
    peer.act(
        "ws-open",
        json!({ "socket": 5, "url": format!("ws://localhost:{ws_port}/gw?v=9"),
                "headers": { "Origin": "https://app.example.com", "Authentication": "tok" },
                "protocols": ["json"] }),
    );
    let o = peer.event("ws-open").await;
    assert_eq!(
        (o["socket"].as_u64(), o["protocol"].as_str()),
        (Some(5), Some("json"))
    );
    let m = peer.event("ws-message").await;
    assert_eq!(
        (m["socket"].as_u64(), m["text"].as_str()),
        (Some(5), Some("witaj"))
    );
    peer.act("ws-send", json!({ "socket": 5, "text": "zażółć" }));
    let m = peer.event("ws-message").await;
    assert_eq!(B64.decode(m["data"].as_str().unwrap()).unwrap(), [1, 2, 3]);
    let c = peer.event("ws-closed").await;
    assert_eq!(
        (c["code"].as_u64(), c["reason"].as_str()),
        (Some(4000), Some("koniec"))
    );
    assert_eq!(server.await.unwrap(), "zażółć");
    let h = seen.lock().unwrap().clone();
    let get = |n: &str| h.iter().find(|(k, _)| k == n).map(|(_, v)| v.clone());
    assert_eq!(get("authentication").as_deref(), Some("tok"));
    assert_eq!(get("origin").as_deref(), Some("https://app.example.com"));
    assert_eq!(get("sec-websocket-protocol").as_deref(), Some("json"));
    assert_eq!(get("path").as_deref(), Some("/gw?v=9"));
    // Gniazdo zamknięte – wysyłka to błąd akcji, sesja trwa.
    peer.act("ws-send", json!({ "socket": 5, "text": "x" }));
    handle.send(Command::Disconnect);
    until(&mut rx, |e| *e == Event::Closed).await;
}

/// API 3 (0.9.4): magazyn konta – zapis, odczyt, klucze z przedrostkiem, plik po sesji.
#[tokio::test(flavor = "multi_thread")]
async fn api3_account_store() {
    let dir = std::env::temp_dir().join(format!("hejka-wasm-store-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let path = dir.join("demo.json");
    let mut cfg = config(3, None);
    cfg.store = Some(path.clone());
    // Bez funkcji `store` – odmowa (akcja do dziennika, bez zdarzenia).
    let (handle, mut rx, mut peer) = online(cfg.clone()).await;
    peer.act("store-set", json!({ "key": "a", "value": "1" }));
    peer.act("random-get", json!({ "request": 1, "len": 1 }));
    peer.event("random").await;
    handle.send(Command::Disconnect);
    until(&mut rx, |e| *e == Event::Closed).await;
    assert!(!path.exists());
    cfg.features = vec!["store".into()];
    let (handle, mut rx, mut peer) = online(cfg.clone()).await;
    peer.act("store-set", json!({ "key": "signal/s:1", "value": "A" }));
    peer.act("store-set", json!({ "key": "signal/s:2", "value": "B" }));
    peer.act("store-set", json!({ "key": "zly klucz", "value": "C" }));
    peer.act("store-set", json!({ "key": "inne", "value": "D" }));
    peer.act("store-keys", json!({ "prefix": "signal/" }));
    assert_eq!(
        peer.event("store-keys").await["keys"],
        json!(["signal/s:1", "signal/s:2"])
    );
    peer.act("store-get", json!({ "key": "inne" }));
    assert_eq!(
        peer.event("store").await,
        json!({ "key": "inne", "value": "D" })
    );
    peer.act("store-set", json!({ "key": "inne", "value": null }));
    peer.act("store-get", json!({ "key": "inne" }));
    assert_eq!(peer.event("store").await["value"], Value::Null);
    handle.send(Command::Disconnect);
    until(&mut rx, |e| *e == Event::Closed).await;
    // Zapis na końcu sesji; nowa sesja widzi dane.
    let saved: HashMap<String, String> =
        serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    assert_eq!(saved.len(), 2);
    let (handle, mut rx, mut peer) = online(cfg).await;
    peer.act("store-get", json!({ "key": "signal/s:2" }));
    assert_eq!(peer.event("store").await["value"], "B");
    handle.send(Command::Disconnect);
    until(&mut rx, |e| *e == Event::Closed).await;
    let _ = std::fs::remove_dir_all(&dir);
}

/// API 3 (0.9.4): identyfikatory wiadomości, poprawki, wycofania, reakcje i odpowiedzi w obie
/// strony, wiadomość bez powiadomienia, historia z sieci, stan własny, pliki do konferencji.
#[tokio::test(flavor = "multi_thread")]
async fn api3_message_changes() {
    let mut cfg = config(3, None);
    cfg.features = [
        "corrections",
        "retraction",
        "reactions",
        "replies",
        "history",
        "rooms",
        "files",
    ]
    .map(String::from)
    .to_vec();
    let (handle, mut rx, mut peer) = online(cfg).await;
    handle.send(Command::SetExtras(hejka_xmpp::Extras {
        markers: true,
        corrections: true,
        replies: true,
        reactions: true,
        retraction: true,
    }));
    peer.act(
        "message",
        json!({ "from": "bob", "body": "Cześć", "id": "n-1", "silent": true, "reply_to": "m-0" }),
    );
    let Event::Message { ids, extra, .. } =
        until(&mut rx, |e| matches!(e, Event::Message { .. })).await
    else {
        unreachable!()
    };
    assert_eq!((ids.mid.as_str(), ids.sid.as_str()), ("n-1", "n-1"));
    assert!(extra.silent);
    assert_eq!(extra.reply_to, "m-0");
    peer.act(
        "message",
        json!({ "from": "bob", "body": "x", "id": "zły id" }),
    );
    peer.act(
        "message-correct",
        json!({ "from": "bob", "id": "n-1", "body": "Cześć!" }),
    );
    assert_eq!(
        until(&mut rx, |e| matches!(e, Event::Corrected { .. })).await,
        Event::Corrected {
            peer: "bob@demo".into(),
            incoming: true,
            replaces: "n-1".into(),
            body: "Cześć!".into()
        }
    );
    peer.act(
        "message-retract",
        json!({ "to": "bob", "sent": true, "id": "o-1" }),
    );
    assert_eq!(
        until(&mut rx, |e| matches!(e, Event::Retracted { .. })).await,
        Event::Retracted {
            peer: "bob@demo".into(),
            incoming: false,
            id: "o-1".into()
        }
    );
    peer.act(
        "message-react",
        json!({ "from": "bob", "id": "o-2", "reactions": ["👍", "👍", "<b>", "❤️"] }),
    );
    let Event::Reacted { reactions, .. } =
        until(&mut rx, |e| matches!(e, Event::Reacted { .. })).await
    else {
        unreachable!()
    };
    assert!(
        reactions.contains(&"👍".to_owned()) && reactions.len() <= 3,
        "{reactions:?}"
    );
    assert_eq!(reactions.iter().filter(|r| *r == "👍").count(), 1);
    // Z okna rozmowy do wtyczki.
    handle.send(Command::SendExtra {
        to: "bob@demo".into(),
        id: Some("o-3".into()),
        kind: hejka_xmpp::Outgoing::Reply {
            body: "Tak".into(),
            reply_to: "n-1".into(),
            quote: "Cześć".into(),
        },
    });
    assert_eq!(
        peer.event("send-message").await,
        json!({ "to": "bob", "body": "Tak", "id": "o-3", "reply_to": "n-1" })
    );
    handle.send(Command::SendExtra {
        to: "bob@demo".into(),
        id: Some("o-4".into()),
        kind: hejka_xmpp::Outgoing::Correction {
            body: "Tak!".into(),
            replaces: "o-3".into(),
        },
    });
    assert_eq!(
        peer.event("correct-message").await,
        json!({ "to": "bob", "id": "o-3", "body": "Tak!" })
    );
    handle.send(Command::SendExtra {
        to: "bob@demo".into(),
        id: None,
        kind: hejka_xmpp::Outgoing::Reactions {
            target: "n-1".into(),
            reactions: vec!["👍".into()],
        },
    });
    assert_eq!(
        peer.event("react").await,
        json!({ "to": "bob", "id": "n-1", "reactions": ["👍"] })
    );
    handle.send(Command::SendExtra {
        to: "bob@demo".into(),
        id: Some("o-5".into()),
        kind: hejka_xmpp::Outgoing::Retraction {
            target: "o-3".into(),
        },
    });
    assert_eq!(
        peer.event("retract-message").await,
        json!({ "to": "bob", "id": "o-3" })
    );
    // Historia z serwera sieci.
    handle.send(Command::SyncArchive {
        after: Some("p-1".into()),
    });
    assert_eq!(peer.event("history-sync").await, json!({ "after": "p-1" }));
    peer.act(
        "history-message",
        json!({ "from": "bob", "body": "stara", "time": 1_700_000_000, "id": "h-1" }),
    );
    peer.act(
        "history-message",
        json!({ "from": "bob", "body": "bez czasu", "id": "h-2" }),
    );
    peer.act("history-done", json!({ "last": "p-2" }));
    assert!(matches!(
        until(&mut rx, |e| matches!(e, Event::ArchivedMessage { .. })).await,
        Event::ArchivedMessage { ref peer, incoming: true, time: 1_700_000_000, ref ids, .. }
            if peer == "bob@demo" && ids.mid == "h-1"
    ));
    assert_eq!(
        until(&mut rx, |e| matches!(e, Event::ArchiveSynced { .. })).await,
        Event::ArchiveSynced {
            last: Some("p-2".into()),
            ok: true
        }
    );
    // Stan własny z innego programu; rozłączony – odrzucony.
    peer.act("own-status", json!({ "status": "unavailable" }));
    peer.act(
        "own-status",
        json!({ "status": "away", "description": "w\npodróży" }),
    );
    assert_eq!(
        until(&mut rx, |e| matches!(e, Event::OwnStatus { .. })).await,
        Event::OwnStatus {
            availability: Availability::Away,
            status: "w\npodróży".into()
        }
    );
    // Plik do konferencji, w której sesja jest.
    peer.act(
        "room-joined",
        json!({ "room": "k1", "participants": ["bob"] }),
    );
    until(&mut rx, |e| matches!(e, Event::RoomJoined { .. })).await;
    handle.send(Command::Plugin {
        name: "file-send".into(),
        data: json!({ "transfer": files::OUT_BASE + 1, "to": "k1@rooms.demo", "name": "a.txt", "size": 3 }),
    });
    let f = peer.event("file-send").await;
    assert_eq!((f["room"].as_str(), f.get("to")), (Some("k1"), None));
    // Poprawki wyłączone w ustawieniach – poprawka od rozmówcy jak zwykła wiadomość.
    handle.send(Command::SetExtras(hejka_xmpp::Extras::default()));
    peer.act(
        "message-correct",
        json!({ "from": "bob", "id": "n-1", "body": "Nowa" }),
    );
    assert!(matches!(
        until(&mut rx, |e| matches!(e, Event::Message { .. } | Event::Corrected { .. })).await,
        Event::Message { ref body, .. } if body == "Nowa"
    ));
    handle.send(Command::Disconnect);
    until(&mut rx, |e| *e == Event::Closed).await;
}

/// API 3 (0.9.6): poprawki, wycofania i reakcje w konferencjach – własna wiadomość z okna dostaje
/// identyfikator (`room-send` z `id`), zmiany z sieci niosą `room`, polecenia okna pokoju – `room`;
/// konferencja, w której sesji nie ma, i odpowiedź z okna pokoju – odrzucone.
#[tokio::test(flavor = "multi_thread")]
async fn api3_room_message_changes() {
    let mut cfg = config(3, None);
    cfg.features = ["corrections", "retraction", "reactions", "rooms"]
        .map(String::from)
        .to_vec();
    let (handle, mut rx, mut peer) = online(cfg).await;
    handle.send(Command::SetExtras(hejka_xmpp::Extras {
        markers: true,
        corrections: true,
        replies: true,
        reactions: true,
        retraction: true,
    }));
    peer.act(
        "room-joined",
        json!({ "room": "k1", "participants": ["bob"] }),
    );
    until(&mut rx, |e| matches!(e, Event::RoomJoined { .. })).await;
    // Własna wiadomość: wiersz i zdarzenie dla wtyczki z tym samym identyfikatorem.
    handle.send(Command::SendRoomMessage {
        room: "k1@rooms.demo".into(),
        body: "Hej".into(),
    });
    let Event::RoomMessage { ids, .. } =
        until(&mut rx, |e| matches!(e, Event::RoomMessage { .. })).await
    else {
        unreachable!()
    };
    assert!(
        hejka_xmpp::valid_message_id(&ids.mid) && ids.mid == ids.sid,
        "{ids:?}"
    );
    let sent = peer.event("room-send").await;
    assert_eq!(sent, json!({ "room": "k1", "body": "Hej", "id": ids.mid }));
    // Z sieci: poprawka uczestnika, wycofanie własnej, reakcje; obca konferencja – odrzucona.
    peer.act(
        "message-correct",
        json!({ "room": "k9", "id": "n-1", "body": "x" }),
    );
    peer.act(
        "message-correct",
        json!({ "room": "k1", "id": "n-1", "body": "Poprawione" }),
    );
    assert_eq!(
        until(&mut rx, |e| matches!(e, Event::Corrected { .. })).await,
        Event::Corrected {
            peer: "k1@rooms.demo".into(),
            incoming: true,
            replaces: "n-1".into(),
            body: "Poprawione".into()
        }
    );
    peer.act(
        "message-retract",
        json!({ "room": "k1", "sent": true, "id": ids.mid }),
    );
    assert_eq!(
        until(&mut rx, |e| matches!(e, Event::Retracted { .. })).await,
        Event::Retracted {
            peer: "k1@rooms.demo".into(),
            incoming: false,
            id: ids.mid.clone()
        }
    );
    peer.act(
        "message-react",
        json!({ "room": "k1", "id": "n-1", "reactions": ["👍", "❤️"] }),
    );
    assert!(matches!(
        until(&mut rx, |e| matches!(e, Event::Reacted { .. })).await,
        Event::Reacted { ref peer, incoming: true, ref reactions, .. }
            if peer == "k1@rooms.demo" && reactions.len() == 2
    ));
    // Z okna pokoju do wtyczki.
    handle.send(Command::SendExtra {
        to: "k1@rooms.demo".into(),
        id: Some("o-1".into()),
        kind: hejka_xmpp::Outgoing::Correction {
            body: "Hej!".into(),
            replaces: ids.mid.clone(),
        },
    });
    assert_eq!(
        peer.event("correct-message").await,
        json!({ "room": "k1", "id": ids.mid, "body": "Hej!" })
    );
    handle.send(Command::SendExtra {
        to: "k1@rooms.demo".into(),
        id: None,
        kind: hejka_xmpp::Outgoing::Reactions {
            target: "n-1".into(),
            reactions: vec!["👍".into()],
        },
    });
    assert_eq!(
        peer.event("react").await,
        json!({ "room": "k1", "id": "n-1", "reactions": ["👍"] })
    );
    handle.send(Command::SendExtra {
        to: "k1@rooms.demo".into(),
        id: None,
        kind: hejka_xmpp::Outgoing::Retraction {
            target: ids.mid.clone(),
        },
    });
    assert_eq!(
        peer.event("retract-message").await,
        json!({ "room": "k1", "id": ids.mid })
    );
    // Odpowiedź z okna pokoju – komunikat, bez zdarzenia dla wtyczki.
    handle.send(Command::SendExtra {
        to: "k1@rooms.demo".into(),
        id: Some("o-2".into()),
        kind: hejka_xmpp::Outgoing::Reply {
            body: "Tak".into(),
            reply_to: "n-1".into(),
            quote: String::new(),
        },
    });
    assert!(matches!(
        until(&mut rx, |e| matches!(e, Event::Error(_))).await,
        Event::Error(t) if t.contains("nie jest jeszcze dostępna")
    ));
    handle.send(Command::Disconnect);
    until(&mut rx, |e| *e == Event::Closed).await;
}

/// API 3 (0.9.6): temat konferencji – z sieci (`room-subject`, także pusty i od uczestnika) i z okna
/// pokoju (zdarzenie `room-subject`, tylko z funkcją `subject`).
#[tokio::test(flavor = "multi_thread")]
async fn api3_room_subject() {
    for with_feature in [true, false] {
        let mut cfg = config(3, None);
        cfg.features = if with_feature {
            vec!["rooms".into(), "subject".into()]
        } else {
            vec!["rooms".into()]
        };
        let (handle, mut rx, mut peer) = online(cfg).await;
        peer.act(
            "room-joined",
            json!({ "room": "k1", "participants": ["bob"], "title": "Grupa" }),
        );
        until(&mut rx, |e| matches!(e, Event::RoomJoined { .. })).await;
        until(&mut rx, |e| matches!(e, Event::RoomSubject { .. })).await;
        peer.act("room-subject", json!({ "room": "k9", "subject": "obca" }));
        peer.act(
            "room-subject",
            json!({ "room": "k1", "from": "bob", "subject": "Nowy\ntemat" }),
        );
        assert_eq!(
            until(&mut rx, |e| matches!(e, Event::RoomSubject { .. })).await,
            Event::RoomSubject {
                room: "k1@rooms.demo".into(),
                nick: "bob".into(),
                subject: "Nowy temat".into()
            }
        );
        handle.send(Command::SetRoomSubject {
            room: "k1@rooms.demo".into(),
            subject: "Mój".into(),
        });
        if with_feature {
            assert_eq!(
                peer.event("room-subject").await,
                json!({ "room": "k1", "subject": "Mój" })
            );
        } else {
            assert!(matches!(
                until(&mut rx, |e| matches!(e, Event::RoomError { .. })).await,
                Event::RoomError { ref text, .. } if text.contains("tej funkcji nie ma")
            ));
        }
        handle.send(Command::Disconnect);
        until(&mut rx, |e| *e == Event::Closed).await;
    }
}

/// API 3 (0.9.6): obrazki spoza kontaktów – własne konto, konferencja, przestrzeń (`kind`);
/// `avatar-get` z tym samym rodzajem; zły rodzaj – odrzucony.
#[tokio::test(flavor = "multi_thread")]
async fn api3_avatar_kinds() {
    let (handle, mut rx, mut peer) = online(config(3, None)).await;
    let png = B64.encode(include_bytes!("../../../../app/icons/32x32.png"));
    for (args, jid) in [
        (json!({ "kind": "own", "version": "v1" }), "ja@demo"),
        (
            json!({ "kind": "room", "id": "100", "version": "v1" }),
            "100@rooms.demo",
        ),
        (
            json!({ "kind": "space", "id": "7", "version": "v1" }),
            "7@spaces.demo",
        ),
        (json!({ "id": "ola", "version": "v1" }), "ola@demo"),
    ] {
        peer.act("avatar-hint", args);
        assert!(matches!(
            until(&mut rx, |e| matches!(e, Event::AvatarHint { .. })).await,
            Event::AvatarHint { jid: ref j, hash: Some(_), .. } if j == jid
        ));
    }
    peer.act(
        "avatar-hint",
        json!({ "kind": "grupa", "id": "1", "version": "v1" }),
    );
    peer.act(
        "avatar",
        json!({ "kind": "space", "id": "7", "data": png, "version": "v1" }),
    );
    assert!(matches!(
        until(&mut rx, |e| matches!(e, Event::Avatar { .. } | Event::AvatarHint { .. })).await,
        Event::Avatar { ref jid, .. } if jid == "7@spaces.demo"
    ));
    // Program prosi o obrazek – wtyczka dostaje rodzaj i numer.
    for (jid, want) in [
        ("7@spaces.demo", json!({ "kind": "space", "id": "7" })),
        ("100@rooms.demo", json!({ "kind": "room", "id": "100" })),
        ("ja@demo", json!({ "kind": "own" })),
        ("ola@demo", json!({ "id": "ola" })),
    ] {
        handle.send(Command::FetchAvatar {
            jid: jid.into(),
            hash: "h".into(),
            pep: false,
        });
        let ev = peer.event("avatar-get").await;
        for (k, v) in want.as_object().unwrap() {
            assert_eq!(&ev[k], v, "{ev}");
        }
        assert!(
            ev.get("kind").is_some() == want.get("kind").is_some(),
            "{ev}"
        );
    }
    handle.send(Command::Disconnect);
    until(&mut rx, |e| *e == Event::Closed).await;
}

/// API 3 bez funkcji zmian: polecenia okna – komunikat, akcje sieci – odrzucone.
#[tokio::test(flavor = "multi_thread")]
async fn api3_changes_need_features() {
    let (handle, mut rx, mut peer) = online(config(3, None)).await;
    handle.send(Command::SendExtra {
        to: "bob@demo".into(),
        id: Some("o-1".into()),
        kind: hejka_xmpp::Outgoing::Retraction {
            target: "o-0".into(),
        },
    });
    assert!(matches!(
        until(&mut rx, |e| matches!(e, Event::Error(_))).await,
        Event::Error(t) if t.contains("nie jest jeszcze dostępna")
    ));
    // Odpowiedź bez funkcji `replies` – zwykła wiadomość.
    handle.send(Command::SendExtra {
        to: "bob@demo".into(),
        id: Some("o-2".into()),
        kind: hejka_xmpp::Outgoing::Reply {
            body: "Tak".into(),
            reply_to: "n-1".into(),
            quote: String::new(),
        },
    });
    assert_eq!(
        peer.event("send-message").await,
        json!({ "to": "bob", "body": "Tak", "id": "o-2" })
    );
    handle.send(Command::SyncArchive { after: None });
    peer.act(
        "message-correct",
        json!({ "from": "bob", "id": "n-1", "body": "x" }),
    );
    peer.act("history-done", json!({}));
    peer.act("random-get", json!({ "request": 2, "len": 4 }));
    // Pierwsze zdarzenie po odrzuconych akcjach – `random` (bez `history-sync`).
    let r = peer.lines.recv().await.unwrap();
    assert_eq!(r["event"], "random", "{r}");
    handle.send(Command::Disconnect);
    until(&mut rx, |e| *e == Event::Closed).await;
}

#[test]
fn entropy_and_time_only_for_api3_sessions() {
    // `start_message` ich nie ma – dokłada je sesja API 3 (`run`); API 1–2 bez zmian.
    let cfg = config(2, None);
    let m = start_message(&cfg, 0);
    assert!(m.get("entropy").is_none() && m.get("time").is_none());
}

/// API 3 (0.9.4): rozmowy w sieci wtyczki – sygnalizacja `call-*` w obie strony, serwery
/// STUN/TURN (także pusta lista po czasie), koniec rozmów z końcem sesji.
#[tokio::test(flavor = "multi_thread")]
async fn api3_calls() {
    let mut cfg = config(3, None);
    cfg.features = vec!["calls".into()];
    let (handle, mut rx, mut peer) = online(cfg).await;
    // Wychodząca: program → wtyczka.
    let out = calls::OUT_BASE + 7;
    handle.send(Command::CallStart {
        call: out,
        to: "bob@demo".into(),
        video: true,
    });
    assert_eq!(
        peer.event("call-start").await,
        json!({ "call": out, "to": "bob", "video": true })
    );
    peer.act("call-proceed", json!({ "call": out }));
    assert_eq!(
        until(&mut rx, |e| matches!(e, Event::CallProceed { .. })).await,
        Event::CallProceed { call: out }
    );
    handle.send(Command::CallServers { call: out });
    peer.event("call-servers").await;
    peer.act(
        "call-servers",
        json!({ "call": out, "servers": [{ "kind": "stun", "host": "stun.example.com", "port": 3478 }] }),
    );
    let Event::CallServers { servers, .. } =
        until(&mut rx, |e| matches!(e, Event::CallServers { .. })).await
    else {
        unreachable!()
    };
    assert_eq!(servers.len(), 1);
    handle.send(Command::CallSdp {
        call: out,
        sdp: "v=0\r\nm=audio 9 UDP/TLS/RTP/SAVPF 111\r\n".into(),
    });
    assert!(
        peer.event("call-sdp").await["sdp"]
            .as_str()
            .unwrap()
            .starts_with("v=0")
    );
    peer.act(
        "call-sdp",
        json!({ "call": out, "sdp": "zły", "offer": false }),
    );
    peer.act(
        "call-sdp",
        json!({ "call": out, "sdp": "v=0\r\ns=-\r\n", "offer": false }),
    );
    assert!(matches!(
        until(&mut rx, |e| matches!(e, Event::CallRemoteSdp { .. })).await,
        Event::CallRemoteSdp { offer: false, .. }
    ));
    peer.act(
        "call-candidate",
        json!({ "call": out, "mid": "0", "candidate": "candidate:1 1 udp 1 192.168.1.2 5000 typ host" }),
    );
    assert!(matches!(
        until(&mut rx, |e| matches!(e, Event::CallCandidate { .. })).await,
        Event::CallCandidate { ref mid, .. } if mid == "0"
    ));
    handle.send(Command::CallHangup {
        call: out,
        reject: false,
    });
    assert_eq!(
        peer.event("call-hangup").await,
        json!({ "call": out, "reject": false })
    );
    // Rozmowy już nie ma – akcje dla niej odrzucone.
    peer.act("call-proceed", json!({ "call": out }));
    // Przychodząca: numer wtyczki poniżej 2³¹; numer programu – odrzucony.
    peer.act(
        "call-incoming",
        json!({ "call": calls::OUT_BASE + 1, "from": "ala" }),
    );
    peer.act("call-incoming", json!({ "call": 3, "from": "ala" }));
    assert_eq!(
        until(&mut rx, |e| matches!(
            e,
            Event::CallIncoming { .. } | Event::CallProceed { .. }
        ))
        .await,
        Event::CallIncoming {
            call: 3,
            from: "ala@demo".into(),
            video: false
        }
    );
    handle.send(Command::CallAccept { call: 3 });
    assert_eq!(peer.event("call-accept").await, json!({ "call": 3 }));
    // Wtyczka nie podaje serwerów – po chwili pusta lista od programu.
    handle.send(Command::CallServers { call: 3 });
    peer.event("call-servers").await;
    assert_eq!(
        until(&mut rx, |e| matches!(e, Event::CallServers { .. })).await,
        Event::CallServers {
            call: 3,
            servers: Vec::new()
        }
    );
    // Koniec sesji kończy trwającą rozmowę.
    handle.send(Command::Disconnect);
    assert!(matches!(
        until(&mut rx, |e| matches!(e, Event::CallEnded { .. })).await,
        Event::CallEnded { call: 3, .. }
    ));
    until(&mut rx, |e| *e == Event::Closed).await;
}

/// Sieć bez funkcji `calls`: rozmowa z programu kończy się od razu, akcje wtyczki – odrzucone.
#[tokio::test(flavor = "multi_thread")]
async fn api3_calls_need_feature() {
    let (handle, mut rx, peer) = online(config(3, None)).await;
    peer.act("call-incoming", json!({ "call": 1, "from": "ala" }));
    handle.send(Command::CallStart {
        call: calls::OUT_BASE,
        to: "bob@demo".into(),
        video: false,
    });
    assert!(matches!(
        until(&mut rx, |e| matches!(e, Event::CallEnded { .. } | Event::CallIncoming { .. })).await,
        Event::CallEnded { ref reason, .. } if reason.contains("nie ma rozmów")
    ));
    handle.send(Command::Disconnect);
    until(&mut rx, |e| *e == Event::Closed).await;
}

/// Starsze wiadomości przy przewijaniu w górę (`history-request` → `history-page`, od 0.9.6).
#[tokio::test]
async fn api3_history_pages() {
    use hejka_xmpp::HistoryBefore;
    let mut cfg = config(3, None);
    cfg.features = ["history", "rooms"].map(String::from).to_vec();
    let (handle, mut rx, mut peer) = online(cfg).await;
    let ask = |request, jid: &str, before| {
        handle.send(Command::RequestHistory {
            request,
            jid: jid.into(),
            before,
        })
    };
    ask(
        1,
        "bob@demo",
        Some(HistoryBefore {
            time: 1_700_000_000,
            id: "n-9".into(),
        }),
    );
    assert_eq!(
        peer.event("history-request").await,
        json!({ "request": 1, "to": "bob", "limit": 50,
                "before": { "time": 1_700_000_000, "id": "n-9" } })
    );
    peer.act(
        "history-page",
        json!({ "request": 1, "more": true, "items": [
            { "sent": true, "body": "druga", "time": 1_600_000_100, "id": "n-2" },
            { "from": "bob", "body": "pierw\u{7}sza", "time": 1_600_000_000, "id": "n-1" },
            { "from": "bob", "body": "bez czasu", "id": "n-3" },
            { "from": "bob", "body": "zły id", "time": 1_600_000_000, "id": "a b" },
            { "from": "zły@adres", "body": " ", "time": 1_600_000_000 }
        ] }),
    );
    let page = |e: Event| match e {
        Event::HistoryPage { request, result } => (request, result),
        e => panic!("{e:?}"),
    };
    let is_page = |e: &Event| matches!(e, Event::HistoryPage { .. });
    let (n, r) = page(until(&mut rx, is_page).await);
    let (lines, more) = r.unwrap();
    assert!(n == 1 && more);
    let got: Vec<_> = lines
        .iter()
        .map(|l| (l.incoming, l.body.as_str(), l.ids.mid.as_str()))
        .collect();
    assert_eq!(got, [(true, "pierwsza", "n-1"), (false, "druga", "n-2")]);
    // Druga odpowiedź na tę samą prośbę – odrzucona; konferencja, w której sesji nie ma – błąd od razu.
    peer.act("history-page", json!({ "request": 1, "items": [] }));
    ask(2, "k1@rooms.demo", None);
    let (n, r) = page(until(&mut rx, is_page).await);
    assert!(n == 2 && r.is_err());
    peer.act(
        "room-joined",
        json!({ "room": "k1", "nick": "Ja sam", "participants": ["ala"] }),
    );
    until(&mut rx, |e| matches!(e, Event::RoomJoined { .. })).await;
    ask(3, "k1@rooms.demo", None);
    assert_eq!(
        peer.event("history-request").await,
        json!({ "request": 3, "room": "k1", "before": null, "limit": 50 })
    );
    peer.act(
        "history-page",
        json!({ "request": 3, "items": [
            { "from": "ala", "nick": "Ala N.", "body": "hej", "time": 1_600_000_000, "id": "r-1" },
            { "sent": true, "body": "cześć", "time": 1_600_000_001, "id": "r-2" }
        ] }),
    );
    let (_, r) = page(until(&mut rx, is_page).await);
    let (lines, more) = r.unwrap();
    assert!(!more);
    assert_eq!(
        (lines[0].nick.as_str(), lines[0].incoming),
        ("Ala N.", true)
    );
    assert_eq!(
        (lines[1].nick.as_str(), lines[1].incoming),
        ("Ja sam", false)
    );
    // Błąd sieci i zła strona – okno dostaje powód, nie czeka.
    for (n, answer) in [
        (4, json!({ "request": 4, "error": "brak\u{7} dostępu" })),
        (5, json!({ "request": 5, "items": vec![json!({}); 101] })),
        (6, json!({ "request": 6 })),
    ] {
        ask(n, "bob@demo", None);
        peer.event("history-request").await;
        peer.act("history-page", answer);
        let (got, r) = page(until(&mut rx, is_page).await);
        assert!(got == n && r.is_err(), "{n}: {r:?}");
    }
    // Identyfikator wiadomości w konferencji.
    peer.act(
        "room-message",
        json!({ "room": "k1", "from": "ala", "body": "x", "id": "r-9" }),
    );
    let Event::RoomMessage { ids, .. } =
        until(&mut rx, |e| matches!(e, Event::RoomMessage { .. })).await
    else {
        unreachable!()
    };
    assert_eq!(ids.mid, "r-9");
}

#[tokio::test]
async fn api3_history_needs_feature() {
    let (handle, mut rx, _peer) = online(config(3, None)).await;
    handle.send(Command::RequestHistory {
        request: 1,
        jid: "bob@demo".into(),
        before: None,
    });
    assert!(matches!(
        until(&mut rx, |e| matches!(e, Event::HistoryPage { .. })).await,
        Event::HistoryPage {
            request: 1,
            result: Err(_)
        }
    ));
}
