//! Obrazki i nagrania z odnośników w wiadomości (API 3, `media`, program 0.8.7): sieć podaje
//! bezpośredni odnośnik do pliku (np. załącznik Dysku GG), sesja pobiera go sama, a program pokazuje
//! obrazek albo odtwarzacz w oknie rozmowy ([`super::PluginHost::chat_media`]).
//!
//! Granica danych: tylko w sieci z funkcją `files`, najwyżej [`MAX_MEDIA_LINKS`] odnośników na
//! wiadomość, adres `https://` z hostów `plugin.http`, bez przekierowań i adresów lokalnych,
//! z nagłówków – tylko `User-Agent` i `Cookie` (jedna para `nazwa=wartość`, np. Dysk GG wydaje
//! plik tylko z ciasteczkiem odwiedzonej strony pliku); treść do [`hejka_core::media::MAX_CHAT_MEDIA`], rodzaj
//! rozpoznaje program po zawartości. Błąd pobrania – wpis w dzienniku, wiadomość zostaje.

use hejka_core::media;
use hejka_xmpp::http;
use serde_json::Value;

use super::{Session, host_matches, url_host};

/// Najwięcej odnośników `media` w jednej wiadomości.
pub const MAX_MEDIA_LINKS: usize = 4;

/// Odnośnik sprawdzony: adres, nazwa z sieci (oczyszczona), opcjonalny `User-Agent` i `Cookie`.
#[derive(Debug, PartialEq)]
pub(super) struct MediaLink {
    pub url: String,
    pub name: String,
    pub agent: Option<String>,
    pub cookie: Option<String>,
}

/// Ciasteczko `nazwa=wartość`: jedna para, znaki tokenu (RFC 6265), do 256 bajtów.
fn cookie_ok(c: &str) -> bool {
    let token = |s: &str| {
        !s.is_empty()
            && s.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"-_.~!#$&'*+^`|".contains(&b))
    };
    c.len() <= 256 && c.split_once('=').is_some_and(|(n, v)| token(n) && token(v))
}

impl Session {
    /// Odnośniki `media` z akcji `message`; brak pola – pusta lista.
    pub(super) fn media_links(&self, args: &Value) -> Result<Vec<MediaLink>, String> {
        let list = match args.get("media") {
            None | Some(Value::Null) => return Ok(Vec::new()),
            Some(Value::Array(a)) => a,
            Some(_) => return Err("„media”: lista".into()),
        };
        if !self.files_on() {
            return Err("„media” tylko w sieci z funkcją „files”".into());
        }
        if list.len() > MAX_MEDIA_LINKS {
            return Err(format!("„media”: najwyżej {MAX_MEDIA_LINKS}"));
        }
        let mut out = Vec::new();
        for m in list {
            let url = m
                .get("url")
                .and_then(Value::as_str)
                .filter(|u| u.len() <= http::MAX_URL)
                .ok_or("„media”: zły „url”")?;
            let (host, plain) = url_host(url)?;
            if plain {
                return Err("„media”: tylko https://".into());
            }
            if !self.cfg.http.iter().any(|p| host_matches(p, &host)) {
                return Err(format!("serwer „{host}” nie jest na liście „http” wtyczki"));
            }
            let name = media::safe_file_name(m.get("name").and_then(Value::as_str).unwrap_or(""));
            let agent = match m.get("user_agent") {
                None | Some(Value::Null) => None,
                Some(v) => Some(
                    v.as_str()
                        .filter(|a| a.len() <= 256 && http::header_value_ok(a))
                        .ok_or("„media”: zły „user_agent”")?
                        .to_owned(),
                ),
            };
            let cookie = match m.get("cookie") {
                None | Some(Value::Null) => None,
                Some(v) => Some(
                    v.as_str()
                        .filter(|c| cookie_ok(c))
                        .ok_or("„media”: złe „cookie”")?
                        .to_owned(),
                ),
            };
            out.push(MediaLink {
                url: url.to_owned(),
                name,
                agent,
                cookie,
            });
        }
        Ok(out)
    }

    /// Pobranie odnośników w tle; plik trafia do programu z adresem kontaktu `from`.
    pub(super) fn fetch_media(&self, from: String, links: Vec<MediaLink>) {
        let Some(host) = self.cfg.host.clone() else {
            return;
        };
        let opts = http::Options {
            proxy: self.cfg.network.proxy.clone(),
            allow_local: false,
            no_redirects: true,
            connect_to: self.cfg.http_test,
        };
        let plugin = self.cfg.plugin.clone();
        tokio::spawn(async move {
            for link in links {
                let mut headers: Vec<(String, String)> = Vec::new();
                if let Some(a) = link.agent {
                    headers.push(("User-Agent".to_owned(), a));
                }
                if let Some(c) = link.cookie {
                    headers.push(("Cookie".to_owned(), c));
                }
                let r = http::request(
                    "GET",
                    &link.url,
                    &headers,
                    &[],
                    media::MAX_CHAT_MEDIA,
                    &opts,
                )
                .await;
                let res = match r {
                    Ok(r) if r.status == 200 => {
                        let (from, name, host) = (from.clone(), link.name, host.clone());
                        tokio::task::spawn_blocking(move || host.chat_media(&from, &name, &r.data))
                            .await
                            .unwrap_or_else(|e| Err(e.to_string()))
                    }
                    Ok(r) => Err(format!("kod {}", r.status)),
                    Err(e) => Err(e),
                };
                if let Err(e) = res {
                    eprintln!("wtyczka {plugin}: plik z wiadomości nie pobrany: {e}");
                }
            }
        });
    }
}
