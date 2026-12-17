//! Żądania HTTP wtyczki protokołowej – akcja `http-request` (API 3): metody `GET`, `POST`, `PUT`,
//! `PATCH` (od 0.9.4), `DELETE`, ciasteczka sesji (`cookies: true`, od 0.9.4; [`super::cookies`]), nagłówki z listy dozwolonych, treść tekstowa, formularz, dane (base64) albo plik
//! wysyłany przez program (numer transferu z `file-send`, funkcja `files`); w odpowiedzi
//! (zdarzenie `http-response`) kod, wybrane nagłówki i treść – także przy kodach 3xx–5xx (usługi
//! sieci podają w nich powód, np. limit). Potrzebne do usług sieci z tokenem sesji (Dysk GG,
//! awatar, wizytówka, losowanie rozmówcy).
//!
//! Granica danych: adres jak w `http-get` (tylko hosty `plugin.http`, `https://`, `http://` –
//! z hostów `plain`, bez przekierowań i adresów lokalnych); nagłówek `Authorization` – tylko po
//! `https://` (token sesji nie idzie otwartym tekstem); wartości nagłówków nie trafiają do
//! komunikatów błędów ani dziennika. Odpowiedź jest obca: nagłówki tylko z listy, przycięte.

use base64::Engine;
use hejka_xmpp::http::{self, Response};
use serde_json::{Map, Value, json};

use super::{
    B64, HTTP_DEFAULT, HTTP_MAX, MAX_HTTP, MAX_REASON, Session, SocketEvent, files, host_matches,
    u32_arg, url_host,
};
use hejka_core::contact;

/// Najwięcej nagłówków żądania.
pub const MAX_HEADERS: usize = 16;
/// Największa treść żądania podana wprost (`body`, `form`, `data`), bajty – mieści plik
/// wybrany przez użytkownika (`open-file`, [`super::MAX_USER_FILE`]).
pub const MAX_BODY: usize = 4 * 1024 * 1024;
/// Największy plik wysyłany z transferu programu (`file`), bajty.
pub const MAX_UPLOAD: u64 = 100 * 1024 * 1024;
/// Najwięcej nagłówków odpowiedzi przekazanych wtyczce i najdłuższa wartość.
const MAX_REPLY_HEADERS: usize = 32;
const MAX_REPLY_VALUE: usize = 1024;
/// Domyślny typ treści formularza.
const FORM_TYPE: &str = "application/x-www-form-urlencoded";

/// Nagłówek żądania, który wtyczka może ustawić.
pub fn request_header_allowed(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    matches!(
        n.as_str(),
        "authorization"
            | "accept"
            | "accept-language"
            | "content-language"
            | "content-type"
            | "if-match"
            | "if-none-match"
            | "user-agent"
            // Strona logowania sieci (np. Discord `/auth/login`); program nie wysyła ciasteczek,
            // a wtyczka sięga tylko hostów z listy „http”.
            | "origin"
            | "referer"
            // Pobieranie pliku porcjami (odpowiedź ma najwyżej 1 MiB) – wartość: [`range_ok`].
            | "range"
    ) || (n.starts_with("x-") && !n.starts_with("x-forwarded-") && n != "x-real-ip")
}

/// Wartość `Range`: jeden przedział bajtów `bytes=<od>-[<do>]`.
pub fn range_ok(value: &str) -> bool {
    let Some((from, to)) = value.strip_prefix("bytes=").and_then(|r| r.split_once('-')) else {
        return false;
    };
    let num = |s: &str| (1..=15).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_digit());
    num(from)
        && (to.is_empty() || num(to))
        && to
            .parse::<u64>()
            .map_or(true, |t| from.parse::<u64>().is_ok_and(|f| f <= t))
}

/// Nagłówek odpowiedzi przekazywany wtyczce (bez ciasteczek).
fn reply_header_allowed(name: &str) -> bool {
    matches!(
        name,
        "content-type" | "location" | "etag" | "retry-after" | "last-modified" | "content-range"
    ) || name.starts_with("x-")
}

/// Kodowanie `application/x-www-form-urlencoded` (spacja – `%20`).
fn form_encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// Pola formularza: obiekt `{ nazwa: wartość }` albo lista par `[[nazwa, wartość], …]`
/// (powtórzone nazwy, np. `age_ranges[]`); wartości – tekst albo liczba.
fn form_body(form: &Value) -> Result<String, String> {
    let pairs: Vec<(String, String)> = match form {
        Value::Object(m) => m
            .iter()
            .map(|(k, v)| Ok((k.clone(), form_value(v)?)))
            .collect::<Result<_, String>>()?,
        Value::Array(a) => a
            .iter()
            .map(|p| match p.as_array().map(Vec::as_slice) {
                Some([Value::String(k), v]) => Ok((k.clone(), form_value(v)?)),
                _ => Err("„form”: lista par [nazwa, wartość]".to_owned()),
            })
            .collect::<Result<_, String>>()?,
        _ => return Err("„form”: obiekt albo lista par".into()),
    };
    if pairs.len() > 64 || pairs.iter().any(|(k, _)| k.is_empty() || k.len() > 64) {
        return Err("„form”: do 64 pól, nazwy do 64 znaków".into());
    }
    let body = pairs
        .iter()
        .map(|(k, v)| format!("{}={}", form_encode(k), form_encode(v)))
        .collect::<Vec<_>>()
        .join("&");
    if body.len() > MAX_BODY {
        return Err("„form”: za duży".into());
    }
    Ok(body)
}

fn form_value(v: &Value) -> Result<String, String> {
    match v {
        Value::String(s) => Ok(s.clone()),
        Value::Number(n) => Ok(n.to_string()),
        Value::Bool(b) => Ok(b.to_string()),
        _ => Err("„form”: wartości – tekst, liczba albo tak/nie".into()),
    }
}

/// Treść żądania: gotowe bajty albo plik z transferu programu (numer, rozmiar).
enum Body {
    Bytes(Vec<u8>),
    File(u32, u64),
}

impl Session {
    /// `http-request`: sprawdzenie i wysłanie w tle; wynik – zdarzenie `http-response`.
    pub(super) fn http_request(&mut self, args: &Value) -> Result<(), String> {
        let id = u32_arg(args, "request").ok_or("brak „request”")?;
        let method = args
            .get("method")
            .and_then(Value::as_str)
            .filter(|m| http::METHODS.contains(m))
            .ok_or("„method”: GET, POST, PUT, PATCH albo DELETE")?
            .to_owned();
        let url = args
            .get("url")
            .and_then(Value::as_str)
            .filter(|u| u.len() <= http::MAX_URL)
            .ok_or("zły „url”")?
            .to_owned();
        let max = match args.get("max") {
            None | Some(Value::Null) => HTTP_DEFAULT,
            Some(v) => v
                .as_u64()
                .filter(|n| (1..=HTTP_MAX as u64).contains(n))
                .ok_or_else(|| format!("„max”: od 1 do {HTTP_MAX} bajtów"))?
                as usize,
        };
        let (host, plain) = url_host(&url)?;
        if !self.cfg.http.iter().any(|p| host_matches(p, &host)) {
            return Err(format!("serwer „{host}” nie jest na liście „http” wtyczki"));
        }
        if plain && !self.cfg.http_plain.iter().any(|p| host_matches(p, &host)) {
            return Err(format!(
                "z serwera „{host}” tylko przez https:// (bez „plain” w opisie wtyczki)"
            ));
        }
        let mut headers: Vec<(String, String)> = Vec::new();
        match args.get("headers") {
            None | Some(Value::Null) => {}
            Some(Value::Object(m)) => {
                if m.len() > MAX_HEADERS {
                    return Err(format!("„headers”: najwyżej {MAX_HEADERS}"));
                }
                for (name, value) in m {
                    let value = value.as_str().ok_or("„headers”: wartości – tekst")?;
                    if !self.header_allowed(name)
                        || !http::header_value_ok(value)
                        || (name.eq_ignore_ascii_case("range") && !range_ok(value))
                    {
                        // Bez wartości w komunikacie – może to być token.
                        return Err(format!(
                            "niedozwolony nagłówek „{}”",
                            contact::clean_text(name, 64)
                        ));
                    }
                    if name.eq_ignore_ascii_case("authorization") && plain {
                        return Err("nagłówek „Authorization” tylko po https://".into());
                    }
                    if name.eq_ignore_ascii_case("content-type") && !http::content_type_ok(value) {
                        return Err("zły „Content-Type”".into());
                    }
                    headers.push((name.clone(), value.to_owned()));
                }
            }
            Some(_) => return Err("„headers”: obiekt { nazwa: wartość }".into()),
        }
        let given: Vec<&str> = ["body", "form", "data", "file"]
            .into_iter()
            .filter(|k| args.get(*k).is_some_and(|v| !v.is_null()))
            .collect();
        if given.len() > 1 {
            return Err("treść: tylko jedno z „body”, „form”, „data”, „file”".into());
        }
        if method == "GET" && !given.is_empty() {
            return Err("GET bez treści".into());
        }
        let has_type = headers
            .iter()
            .any(|(n, _)| n.eq_ignore_ascii_case("content-type"));
        let body = match given.first().copied() {
            None => Body::Bytes(Vec::new()),
            Some("body") => {
                let b = args["body"].as_str().ok_or("„body” musi być tekstem")?;
                if b.len() > MAX_BODY {
                    return Err(format!("„body”: najwięcej {MAX_BODY} bajtów"));
                }
                Body::Bytes(b.as_bytes().to_vec())
            }
            Some("form") => {
                if !has_type {
                    headers.push(("Content-Type".into(), FORM_TYPE.into()));
                }
                Body::Bytes(form_body(&args["form"])?.into_bytes())
            }
            Some("data") => {
                let d = args["data"]
                    .as_str()
                    .filter(|d| d.len() <= MAX_BODY / 3 * 4 + 8)
                    .and_then(|d| B64.decode(d).ok())
                    .filter(|d| d.len() <= MAX_BODY)
                    .ok_or_else(|| format!("zły „data” (base64, do {MAX_BODY} bajtów)"))?;
                Body::Bytes(d)
            }
            _ => {
                let transfer = u32_arg(args, "file").ok_or("zły „file” (numer transferu)")?;
                if !self.files_on() {
                    return Err("„file” tylko w sieci z funkcją „files”".into());
                }
                let size = self.upload_file(transfer)?;
                Body::File(transfer, size)
            }
        };
        if self.http.contains(&id) {
            return Err(format!("prośba {id} już trwa"));
        }
        if self.http.len() >= MAX_HTTP {
            return Err(format!("najwięcej {MAX_HTTP} pobrań naraz"));
        }
        // Ciasteczka ze słoika sesji (od 0.9.4) – wtyczka ich nie podaje i nie dostaje.
        if args.get("cookies").and_then(Value::as_bool) == Some(true) {
            if let Some(c) = self.jar.header(&url) {
                headers.push(("Cookie".into(), c));
            }
            self.cookie_requests.insert(id, url.clone());
        }
        if let Body::File(transfer, size) = body {
            self.transfer_taken(transfer, size);
        }
        self.http.push(id);
        let tx = self.sock_tx.clone();
        let host_api = self.cfg.host.clone();
        let opts = http::Options {
            proxy: self.cfg.network.proxy.clone(),
            allow_local: false,
            no_redirects: true,
            connect_to: self.cfg.http_test,
        };
        tokio::spawn(async move {
            let data = match body {
                Body::Bytes(b) => Ok(b),
                Body::File(transfer, size) => match host_api {
                    Some(h) => {
                        tokio::task::spawn_blocking(move || read_upload(h.as_ref(), transfer, size))
                            .await
                            .unwrap_or_else(|_| Err("błąd odczytu pliku".into()))
                    }
                    None => Err("pliki niedostępne".into()),
                },
            };
            let r = match data {
                Ok(data) => http::request(&method, &url, &headers, &data, max, &opts).await,
                Err(e) => Err(e),
            };
            let _ = tx.send(SocketEvent::HttpRequest(id, r)).await;
        });
        Ok(())
    }

    /// Wysyłka pliku z transferu programu: tylko nieczytany jeszcze transfer wychodzący w limicie.
    fn upload_file(&self, transfer: u32) -> Result<u64, String> {
        let (incoming, size, done) = self
            .transfers
            .get(&transfer)
            .map(files::Transfer::state)
            .ok_or("nie ma takiej wysyłki pliku")?;
        if incoming || done != 0 {
            return Err("plik z tego transferu już jest wysyłany".into());
        }
        if size > MAX_UPLOAD {
            return Err(format!(
                "plik jest za duży (najwięcej {} MiB)",
                MAX_UPLOAD / 1024 / 1024
            ));
        }
        Ok(size)
    }

    /// Transfer czytany przez żądanie – `file-next` już nic nie odda.
    fn transfer_taken(&mut self, transfer: u32, size: u64) {
        if let Some(t) = self.transfers.get_mut(&transfer) {
            t.mark_read(size);
        }
    }
}

/// Cały plik transferu (porcjami przez program).
fn read_upload(host: &dyn super::PluginHost, transfer: u32, size: u64) -> Result<Vec<u8>, String> {
    let mut data = Vec::with_capacity(size as usize);
    while (data.len() as u64) < size {
        let want = (size - data.len() as u64).min(files::CHUNK as u64) as usize;
        let part = host.file_read(transfer, data.len() as u64, want)?;
        if part.is_empty() || part.len() > want {
            return Err("plik zmienił się w trakcie wysyłania".into());
        }
        data.extend_from_slice(&part);
    }
    Ok(data)
}

/// Treść zdarzenia `http-response` dla `http-request`.
pub(super) fn response(id: u32, result: Result<Response, String>) -> Value {
    match result {
        Ok(r) => {
            let mut headers = Map::new();
            for (name, value) in r.headers.iter().filter(|(n, _)| reply_header_allowed(n)) {
                if headers.len() >= MAX_REPLY_HEADERS {
                    break;
                }
                headers
                    .entry(name.clone())
                    .or_insert_with(|| Value::String(contact::clean_text(value, MAX_REPLY_VALUE)));
            }
            let kind = headers.get("content-type").cloned().unwrap_or(Value::Null);
            json!({ "request": id, "ok": true, "status": r.status, "type": kind,
                    "headers": headers, "data": B64.encode(&r.data) })
        }
        Err(e) => {
            json!({ "request": id, "ok": false, "error": contact::clean_text(&e, MAX_REASON) })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn headers_and_forms_are_checked() {
        for ok in [
            "Authorization",
            "accept",
            "Content-Type",
            "X-Gged-Upload-Id",
        ] {
            assert!(request_header_allowed(ok), "{ok}");
        }
        for bad in [
            "Host",
            "Cookie",
            "Proxy-Authorization",
            "X-Forwarded-For",
            "X-Real-IP",
        ] {
            assert!(!request_header_allowed(bad), "{bad}");
        }
        assert!(request_header_allowed("Range"));
        assert!(reply_header_allowed("content-range"));
        for ok in ["bytes=0-1048575", "bytes=1048576-", "bytes=5-5"] {
            assert!(range_ok(ok), "{ok}");
        }
        for bad in [
            "bytes=",
            "bytes=-5",
            "bytes=5-1",
            "bytes=0-1,5-9",
            "items=0-1",
            "bytes=a-b",
            "bytes=1234567890123456-",
        ] {
            assert!(!range_ok(bad), "{bad}");
        }
        assert!(!reply_header_allowed("set-cookie"));
        assert!(reply_header_allowed("x-gged-target-path"));
        assert_eq!(
            form_body(&json!([["age_ranges[]", "16,30"], ["gender", 2]])).unwrap(),
            "age_ranges%5B%5D=16%2C30&gender=2"
        );
        assert_eq!(form_body(&json!({ "a b": "ż" })).unwrap(), "a%20b=%C5%BC");
        assert!(form_body(&json!([["a"]])).is_err());
        assert!(form_body(&json!({ "a": {} })).is_err());
        assert!(form_body(&json!("a=1")).is_err());
    }

    #[test]
    fn reply_keeps_only_listed_headers() {
        let r = Response {
            status: 403,
            headers: vec![
                ("content-type".into(), "application/json".into()),
                ("set-cookie".into(), "s=1".into()),
                ("x-gged-target-path".into(), "/a".into()),
            ],
            data: b"{}".to_vec(),
        };
        let v = response(7, Ok(r));
        assert_eq!(v["status"], 403);
        assert_eq!(v["type"], "application/json");
        assert_eq!(v["headers"]["x-gged-target-path"], "/a");
        assert!(v["headers"].get("set-cookie").is_none());
        assert_eq!(v["data"], "e30=");
        let v = response(7, Err("x".into()));
        assert_eq!(v["ok"], false);
    }
}
