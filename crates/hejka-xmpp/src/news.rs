//! Źródła powiadomień (etap 10; wzór: „Centrum powiadomień” – kanały RSS/Atom i poczta IMAP,
//! okna `frmSourceRSSEditor`, `frmSourceMailEditor`): pobranie kanału i sprawdzenie nowych
//! wiadomości w skrzynce. Wpisy trafiają do widoku „Powiadomienia” (aplikacja).
//!
//! Dane z sieci są obce: kanał do [`MAX_FEED`] bajtów (klient HTTP programu: limity, pośrednik,
//! bez sieci lokalnej), najwięcej [`MAX_ITEMS`] wpisów, teksty jednowierszowe i przycięte, adres
//! wpisu – tylko `https://`. Poczta: tylko odczyt (`EXAMINE`), nieprzeczytane od ostatniego
//! znanego UID, najwyżej [`MAX_MAIL`] naraz; hasło nie trafia do błędów ani logów; bez szyfrowania
//! – tylko serwer na tym komputerze (testy), inaczej TLS albo STARTTLS.

use std::sync::Arc;
use std::time::Duration;

use futures::TryStreamExt;
use hejka_core::account::Secret;
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::net::TcpStream;
use tokio_rustls::TlsConnector;
use tokio_xmpp::rustls::pki_types::ServerName;
use tokio_xmpp::rustls::{ClientConfig, RootCertStore};

use crate::http;

/// Największy pobierany kanał.
pub const MAX_FEED: usize = 4 * 1024 * 1024;
/// Najwięcej wpisów z jednego kanału naraz.
pub const MAX_ITEMS: usize = 50;
/// Najwięcej nowych wiadomości pocztowych naraz.
pub const MAX_MAIL: usize = 20;
const MAX_TITLE: usize = 300;
const MAX_TEXT: usize = 500;
/// Czas na całe sprawdzenie skrzynki.
const MAIL_TIMEOUT: Duration = Duration::from_secs(40);

/// Wpis kanału.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FeedItem {
    /// Stały identyfikator wpisu (z kanału albo z adresu i tytułu).
    pub id: String,
    pub title: String,
    pub text: String,
    /// `https://…` albo pusty.
    pub url: String,
    /// Sekundy od 1970 (publikacja albo zmiana).
    pub time: Option<i64>,
}

/// Kanał: tytuł i wpisy od najnowszego.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Feed {
    pub title: String,
    pub items: Vec<FeedItem>,
}

/// Tekst jednowierszowy: bez znaczników HTML i znaków sterujących, przycięty.
fn line(t: &str, max: usize) -> String {
    let mut out = String::new();
    let mut tag = false;
    for c in t.chars() {
        match c {
            '<' => tag = true,
            '>' if tag => {
                tag = false;
                out.push(' ');
            }
            _ if tag => {}
            c if c.is_control() => out.push(' '),
            c => out.push(c),
        }
    }
    let out = out
        .replace("&nbsp;", " ")
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'");
    out.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(max)
        .collect()
}

fn https(url: &str) -> String {
    let u = url.trim();
    if hejka_core::events::valid_news_url(u) {
        u.to_owned()
    } else {
        String::new()
    }
}

/// Rozbiór kanału RSS, Atom albo JSON Feed.
pub fn parse_feed(data: &[u8]) -> Result<Feed, String> {
    let f =
        feed_rs::parser::parse(data).map_err(|_| "To nie jest kanał RSS ani Atom".to_owned())?;
    let title = f
        .title
        .as_ref()
        .map(|t| line(&t.content, MAX_TITLE))
        .unwrap_or_default();
    let mut items: Vec<FeedItem> = f
        .entries
        .iter()
        .filter_map(|e| {
            let url = e.links.first().map(|l| https(&l.href)).unwrap_or_default();
            let title = e
                .title
                .as_ref()
                .map(|t| line(&t.content, MAX_TITLE))
                .filter(|t| !t.is_empty())
                .or_else(|| {
                    e.summary
                        .as_ref()
                        .map(|s| line(&s.content, 80))
                        .filter(|t| !t.is_empty())
                })?;
            let text = e
                .summary
                .as_ref()
                .map(|s| line(&s.content, MAX_TEXT))
                .or_else(|| {
                    e.content
                        .as_ref()
                        .and_then(|c| c.body.as_ref())
                        .map(|b| line(b, MAX_TEXT))
                })
                .unwrap_or_default();
            let id = if e.id.trim().is_empty() {
                format!("{url}\n{title}")
            } else {
                e.id.chars().take(512).collect()
            };
            Some(FeedItem {
                id,
                title,
                text,
                url,
                time: e
                    .published
                    .as_ref()
                    .or(e.updated.as_ref())
                    .map(|d| d.timestamp().as_second()),
            })
        })
        .collect();
    items.sort_by_key(|i| std::cmp::Reverse(i.time.unwrap_or(0)));
    items.truncate(MAX_ITEMS);
    Ok(Feed { title, items })
}

/// Pobranie i rozbiór kanału.
pub async fn fetch_feed(url: &str, opts: &http::Options) -> Result<Feed, String> {
    let (data, _) = http::fetch(url, MAX_FEED, opts).await?;
    parse_feed(&data)
}

/// Skrzynka IMAP.
#[derive(Clone, Debug)]
pub struct Mailbox {
    pub host: String,
    pub port: u16,
    /// TLS od początku (zwykle 993); inaczej STARTTLS (zwykle 143).
    pub tls: bool,
    pub user: String,
    pub password: Secret,
    /// Bez szyfrowania – tylko serwer na tym komputerze (testy).
    pub allow_plain_local: bool,
}

/// Nowa wiadomość w skrzynce.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Mail {
    pub uid: u32,
    pub from: String,
    pub subject: String,
    pub time: Option<i64>,
}

/// Wynik sprawdzenia: `UIDVALIDITY` skrzynki, liczba nieprzeczytanych i nowe od `after_uid`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MailCheck {
    pub validity: u32,
    pub unseen: usize,
    pub new: Vec<Mail>,
}

trait Io: AsyncRead + AsyncWrite + Unpin + Send + std::fmt::Debug {}
impl<T: AsyncRead + AsyncWrite + Unpin + Send + std::fmt::Debug> Io for T {}

fn tls() -> Result<TlsConnector, String> {
    let mut roots = RootCertStore::empty();
    roots.add_parsable_certificates(rustls_native_certs::load_native_certs().certs);
    if roots.is_empty() {
        return Err("Brak certyfikatów systemu".into());
    }
    let config = ClientConfig::builder()
        .with_root_certificates(roots)
        .with_no_client_auth();
    Ok(TlsConnector::from(Arc::new(config)))
}

/// Tekst nagłówka poczty (MIME „=?…?=”), jednowierszowy.
fn header(raw: Option<&[u8]>, max: usize) -> String {
    let Some(raw) = raw else {
        return String::new();
    };
    let s = String::from_utf8_lossy(raw);
    let decoded = rfc2047_decoder::decode(s.as_bytes()).unwrap_or_else(|_| s.into_owned());
    line(&decoded, max)
}

fn imap_error(e: async_imap::error::Error) -> String {
    match e {
        async_imap::error::Error::No(_) | async_imap::error::Error::Bad(_) => {
            "Serwer pocztowy odrzucił twój login lub hasło.".into()
        }
        e => format!("Błąd połączenia z serwerem pocztowym: {e}"),
    }
}

/// Sprawdzenie skrzynki (tylko odczyt): nieprzeczytane w INBOX, nowe – o UID większym od
/// `after_uid` (przy tej samej `validity`; inna – wszystkie nieprzeczytane są „nowe”).
pub async fn check_mail(m: &Mailbox, last: Option<(u32, u32)>) -> Result<MailCheck, String> {
    tokio::time::timeout(MAIL_TIMEOUT, check_mail_inner(m, last))
        .await
        .map_err(|_| "Serwer pocztowy nie odpowiada (limit czasu)".to_owned())?
}

async fn check_mail_inner(m: &Mailbox, last: Option<(u32, u32)>) -> Result<MailCheck, String> {
    if m.host.is_empty() || m.host.len() > 253 || m.port == 0 || m.user.is_empty() {
        return Err("Proszę wypełnić cały formularz – wszystkie pola są wymagane.".into());
    }
    let tcp = TcpStream::connect((m.host.as_str(), m.port))
        .await
        .map_err(|e| format!("Błąd połączenia z serwerem pocztowym: {e}"))?;
    let local = tcp
        .peer_addr()
        .map(|a| http::is_local(a.ip()))
        .unwrap_or(false);
    let name = || {
        ServerName::try_from(m.host.clone()).map_err(|_| "Nieprawidłowy adres serwera".to_owned())
    };
    let stream: Box<dyn Io> = if m.tls {
        Box::new(
            tls()?
                .connect(name()?, tcp)
                .await
                .map_err(|e| format!("Błąd połączenia szyfrowanego: {e}"))?,
        )
    } else {
        // STARTTLS: powitanie, polecenie, potem TLS na tym samym połączeniu.
        let mut client = async_imap::Client::new(tcp);
        client
            .read_response()
            .await
            .map_err(|e| format!("Błąd połączenia z serwerem pocztowym: {e}"))?
            .ok_or("Serwer pocztowy zamknął połączenie")?;
        let starttls = client.run_command_and_check_ok("STARTTLS", None).await;
        match starttls {
            Ok(()) => {
                let tcp = client.into_inner();
                Box::new(
                    tls()?
                        .connect(name()?, tcp)
                        .await
                        .map_err(|e| format!("Błąd połączenia szyfrowanego: {e}"))?,
                )
            }
            Err(_) if m.allow_plain_local && local => {
                return session_check(client_plain(client.into_inner()), m, last, false).await;
            }
            Err(_) => {
                return Err(
                    "Serwer pocztowy nie obsługuje szyfrowania (STARTTLS) – zaznacz SSL/TLS albo zmień port"
                        .into(),
                );
            }
        }
    };
    session_check(async_imap::Client::new(stream), m, last, true).await
}

fn client_plain(tcp: TcpStream) -> async_imap::Client<Box<dyn Io>> {
    async_imap::Client::new(Box::new(tcp) as Box<dyn Io>)
}

async fn session_check(
    mut client: async_imap::Client<Box<dyn Io>>,
    m: &Mailbox,
    last: Option<(u32, u32)>,
    greet: bool,
) -> Result<MailCheck, String> {
    if greet {
        client
            .read_response()
            .await
            .map_err(|e| format!("Błąd połączenia z serwerem pocztowym: {e}"))?
            .ok_or("Serwer pocztowy zamknął połączenie")?;
    }
    let mut session = client
        .login(&m.user, m.password.expose())
        .await
        .map_err(|(e, _)| imap_error(e))?;
    let mbox = session.examine("INBOX").await.map_err(imap_error)?;
    let validity = mbox.uid_validity.unwrap_or(0);
    let unseen = session.uid_search("UNSEEN").await.map_err(imap_error)?;
    let after = match last {
        Some((v, uid)) if v == validity => uid,
        _ => 0,
    };
    let mut fresh: Vec<u32> = unseen.iter().copied().filter(|u| *u > after).collect();
    fresh.sort_unstable();
    let skip = fresh.len().saturating_sub(MAX_MAIL);
    let fresh = &fresh[skip..];
    let mut new = Vec::new();
    if !fresh.is_empty() {
        let set = fresh
            .iter()
            .map(u32::to_string)
            .collect::<Vec<_>>()
            .join(",");
        let fetches: Vec<_> = session
            .uid_fetch(&set, "(UID ENVELOPE INTERNALDATE)")
            .await
            .map_err(imap_error)?
            .try_collect()
            .await
            .map_err(imap_error)?;
        for f in &fetches {
            let Some(uid) = f.uid else { continue };
            let env = f.envelope();
            let subject = header(env.and_then(|e| e.subject.as_deref()), MAX_TITLE);
            let from = env
                .and_then(|e| e.from.as_ref())
                .and_then(|l| l.first())
                .map(|a| {
                    let name = header(a.name.as_deref(), 120);
                    if name.is_empty() {
                        let mbox =
                            String::from_utf8_lossy(a.mailbox.as_deref().unwrap_or_default());
                        let host = String::from_utf8_lossy(a.host.as_deref().unwrap_or_default());
                        line(&format!("{mbox}@{host}"), 120)
                    } else {
                        name
                    }
                })
                .unwrap_or_default();
            new.push(Mail {
                uid,
                from,
                subject: if subject.is_empty() {
                    "(bez tematu)".into()
                } else {
                    subject
                },
                time: f.internal_date().map(|d| d.timestamp()),
            });
        }
        new.sort_by_key(|m| m.uid);
    }
    let _ = session.logout().await;
    Ok(MailCheck {
        validity,
        unseen: unseen.len(),
        new,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rss_items_are_cleaned_and_limited() {
        let rss = r#"<?xml version="1.0"?><rss version="2.0"><channel><title>Wiad&#243;mo&#347;ci</title>
          <item><title>Pierwszy &lt;b&gt;wpis&lt;/b&gt;</title><link>https://example.org/1</link>
            <guid>id-1</guid><description>&lt;p&gt;Tekst&lt;br/&gt;dalej&lt;/p&gt;</description>
            <pubDate>Sat, 12 Dec 2026 10:00:00 GMT</pubDate></item>
          <item><title>Drugi</title><link>http://example.org/2</link><guid>id-2</guid>
            <pubDate>Sun, 13 Dec 2026 10:00:00 GMT</pubDate></item>
          <item><description>bez tytułu, sam opis</description></item>
        </channel></rss>"#;
        let f = parse_feed(rss.as_bytes()).unwrap();
        assert_eq!(f.title, "Wiadómości");
        assert_eq!(f.items.len(), 3);
        // Najnowszy pierwszy; adres http – pominięty (tylko https).
        assert_eq!(f.items[0].title, "Drugi");
        assert_eq!(f.items[0].url, "");
        let first = f.items.iter().find(|i| i.id == "id-1").unwrap();
        assert_eq!(first.title, "Pierwszy wpis");
        assert_eq!(first.text, "Tekst dalej");
        assert_eq!(first.url, "https://example.org/1");
        assert!(f.items.iter().any(|i| i.title == "bez tytułu, sam opis"));
    }

    #[test]
    fn atom_feed_parses() {
        let atom = r#"<?xml version="1.0" encoding="utf-8"?>
          <feed xmlns="http://www.w3.org/2005/Atom"><title>Blog</title><id>urn:b</id><updated>2026-12-13T08:00:00Z</updated>
          <entry><title>Nowość</title><id>urn:e1</id><link href="https://blog.example/e1"/>
            <updated>2026-12-13T08:00:00Z</updated><summary>Krótko</summary></entry></feed>"#;
        let f = parse_feed(atom.as_bytes()).unwrap();
        assert_eq!(f.items[0].url, "https://blog.example/e1");
        assert_eq!(f.items[0].time, Some(1_797_148_800));
        assert!(parse_feed(b"<html><body>nie kanal</body></html>").is_err());
    }

    #[test]
    fn mime_headers_are_decoded() {
        assert_eq!(header(Some(b"=?UTF-8?B?WmHFvMOzxYLEhw==?="), 50), "Zażółć");
        assert_eq!(header(Some(b"Zwykly\r\ntemat"), 50), "Zwykly temat");
        assert_eq!(header(None, 50), "");
    }
}
