//! Ciasteczka sesji wtyczki (API 3, od programu 0.9.4): `cookies: true` w `http-request`
//! i `ws-open` – program dołącza ciasteczka ze słoika sesji i zapamiętuje te z odpowiedzi
//! (`Set-Cookie`). Potrzebne usługom sieci, które logują ciasteczkiem (np. logowanie kodem
//! urządzenia w Teams).
//!
//! Granica danych: **wtyczka ciasteczek nie widzi** – ani wartości z odpowiedzi, ani tego, co
//! program wysyła (nie trafią do jej danych, dziennika ani komunikatów). Słoik jest tylko
//! w pamięci sesji konta i znika z nią; obejmuje tylko hosty, do których wtyczka i tak może
//! wysyłać (`plugin.http`, `protocol.network`). Limity: [`MAX_COOKIES`] ciasteczek, każde do
//! [`MAX_COOKIE`] bajtów; ponad limit nowe są pomijane. Reguły domeny, ścieżki, `Secure`
//! i wygasania – biblioteka `cookie_store`.

use cookie_store::{CookieStore, RawCookie};
use url::Url;

/// Najwięcej ciasteczek w słoiku sesji.
pub const MAX_COOKIES: usize = 64;
/// Najdłuższy nagłówek `Set-Cookie` przyjmowany do słoika (bajty).
pub const MAX_COOKIE: usize = 4096;

#[derive(Default)]
pub(super) struct Jar(CookieStore);

impl Jar {
    /// Wartość nagłówka `Cookie` dla adresu (`None` – brak ciasteczek).
    pub(super) fn header(&self, url: &str) -> Option<String> {
        let url = Url::parse(url).ok()?;
        let pairs: Vec<String> = self
            .0
            .get_request_values(&url)
            .map(|(n, v)| format!("{n}={v}"))
            .collect();
        (!pairs.is_empty()).then(|| pairs.join("; "))
    }

    /// Ciasteczka z nagłówków odpowiedzi (`set-cookie`, bez względu na wielkość liter).
    pub(super) fn store<'a>(
        &mut self,
        url: &str,
        headers: impl Iterator<Item = (&'a str, &'a str)>,
    ) {
        let Ok(url) = Url::parse(url) else {
            return;
        };
        for (name, value) in headers {
            if !name.eq_ignore_ascii_case("set-cookie") || value.len() > MAX_COOKIE {
                continue;
            }
            let Ok(c) = RawCookie::parse(value.to_owned()) else {
                continue;
            };
            // Zmiana ciasteczka o znanej nazwie nie powiększa słoika.
            let known = self.0.iter_any().any(|x| x.name() == c.name());
            if !known && self.0.iter_any().count() >= MAX_COOKIES {
                continue;
            }
            let _ = self.0.insert_raw(&c, &url);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stores_and_sends_by_host() {
        let mut j = Jar::default();
        let headers = [
            ("Set-Cookie", "sid=abc; Path=/; Secure; HttpOnly"),
            ("content-type", "text/html"),
            ("set-cookie", "lang=pl"),
        ];
        j.store(
            "https://login.example.com/oauth",
            headers.iter().map(|(a, b)| (*a, *b)),
        );
        let h = j.header("https://login.example.com/token").unwrap();
        assert!(h.contains("sid=abc") && h.contains("lang=pl"), "{h}");
        // Inny host – bez ciasteczek; `Secure` – nie po http://.
        assert_eq!(j.header("https://other.example.org/"), None);
        assert_eq!(
            j.header("http://login.example.com/x").as_deref(),
            Some("lang=pl")
        );
    }

    #[test]
    fn limits() {
        let mut j = Jar::default();
        let long = format!("x={}", "a".repeat(MAX_COOKIE));
        j.store(
            "https://a.example.com/",
            [("set-cookie", long.as_str())].into_iter(),
        );
        assert_eq!(j.header("https://a.example.com/"), None);
        let many: Vec<String> = (0..MAX_COOKIES + 10).map(|i| format!("c{i}=1")).collect();
        j.store(
            "https://a.example.com/",
            many.iter().map(|v| ("set-cookie", v.as_str())),
        );
        assert_eq!(j.0.iter_any().count(), MAX_COOKIES);
        // Zmiana znanego ciasteczka przy pełnym słoiku – przyjęta.
        j.store(
            "https://a.example.com/",
            [("set-cookie", "c0=2")].into_iter(),
        );
        assert!(j.header("https://a.example.com/").unwrap().contains("c0=2"));
    }
}
