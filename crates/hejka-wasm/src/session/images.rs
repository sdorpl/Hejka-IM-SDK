//! Obrazki w wiadomościach sieci wtyczki – API 3, funkcja `images` w `protocol.features`.
//!
//! Wtyczka dołącza do akcji `message` (i `room-message`) listę `images` (`name`, `type`, `data`
//! w base64), a w treści stawia znaczniki `{image:<name>}`. Rdzeń sprawdza obrazki (rodzaj po
//! treści: PNG, JPEG, GIF, WebP; do [`MAX_IMAGE`], do [`MAX_IMAGES`] na wiadomość), zapisuje je
//! przez program pod nazwą `<SHA-1>.<rozszerzenie>` (nie od nadawcy) i zamienia znaczniki na
//! `{image:<ta nazwa>}` – okno rozmowy pokazuje w ich miejscu obrazek. Obrazek bez znacznika
//! trafia na koniec treści; znacznik bez obrazka (także wpisany przez rozmówcę) przestaje być
//! znacznikiem. W drugą stronę program wysyła obrazek z okna rozmowy zdarzeniem `send-image`.

use base64::Engine;
use hejka_core::media::{self, MAX_CHAT_IMAGE};
use serde_json::{Value, json};

use super::{B64, Session};

/// Najwięcej obrazków w jednej wiadomości.
pub const MAX_IMAGES: usize = 4;
/// Największy obrazek (bajty).
pub const MAX_IMAGE: usize = MAX_CHAT_IMAGE;
/// Najdłuższa nazwa obrazka od wtyczki (znacznik w treści).
const MAX_NAME: usize = 64;
const MARK: &str = "{image:";

/// Obrazek sprawdzony przez rdzeń.
struct Image {
    /// Nazwa od wtyczki (ze znacznika).
    name: String,
    data: Vec<u8>,
    kind: media::ImageKind,
}

fn image_name_ok(n: &str) -> bool {
    !n.is_empty()
        && n.len() <= MAX_NAME
        && n.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
}

/// Dane obrazka z base64: rozmiar w limicie, rodzaj po treści zgodny z `type` (gdy podany).
fn decode(data: &str, kind: Option<&str>) -> Result<(Vec<u8>, media::ImageKind), String> {
    if data.len() > MAX_IMAGE * 4 / 3 + 4 {
        return Err(format!("obrazek ponad {} KiB", MAX_IMAGE / 1024));
    }
    let bytes = B64.decode(data).map_err(|_| "zły „data” (base64)")?;
    let found = media::sniff(&bytes)
        .filter(|_| !bytes.is_empty() && bytes.len() <= MAX_IMAGE)
        .ok_or("obrazek nie jest PNG, JPEG, GIF ani WebP w limicie")?;
    if kind.is_some_and(|k| k != found.mime()) {
        return Err(format!(
            "„type” nie zgadza się z obrazkiem ({})",
            found.mime()
        ));
    }
    Ok((bytes, found))
}

/// Znaczniki obrazków spoza `names` w treści przestają być znacznikami (`{image:x}` → `[obrazek x]`).
fn neutralize(body: &str, names: &[(String, String)]) -> String {
    let mut out = String::with_capacity(body.len());
    let mut rest = body;
    while let Some(i) = rest.find(MARK) {
        out.push_str(&rest[..i]);
        let after = &rest[i + MARK.len()..];
        match after.find('}') {
            Some(end) => {
                let name = &after[..end];
                match names.iter().find(|(n, _)| n == name) {
                    Some((_, saved)) => {
                        out.push_str(MARK);
                        out.push_str(saved);
                        out.push('}');
                    }
                    None => {
                        out.push_str("[obrazek ");
                        out.push_str(name);
                        out.push(']');
                    }
                }
                rest = &after[end + 1..];
            }
            None => {
                out.push_str("[obrazek ");
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

impl Session {
    pub(super) fn images_on(&self) -> bool {
        self.v3() && self.cfg.features.iter().any(|f| f == "images")
    }

    /// Treść wiadomości z obrazkami z akcji (`images`): obrazki zapisane przez program, znaczniki
    /// zamienione na nazwy rdzenia. Sieć bez `images` – treść bez zmian (okno nie pokazuje
    /// znaczników takich sieci).
    pub(super) fn with_images(&self, args: &Value, body: &str) -> Result<String, String> {
        if !self.images_on() {
            if args.get("images").is_some_and(|i| !i.is_null()) {
                return Err("sieć bez funkcji „images” w protocol.features".into());
            }
            return Ok(body.to_owned());
        }
        let list = match args.get("images") {
            None | Some(Value::Null) => Vec::new(),
            Some(Value::Array(a)) if a.len() <= MAX_IMAGES => a.clone(),
            Some(_) => return Err(format!("„images”: lista do {MAX_IMAGES} obrazków")),
        };
        let mut images: Vec<Image> = Vec::new();
        for i in &list {
            let name = i
                .get("name")
                .and_then(Value::as_str)
                .filter(|n| image_name_ok(n))
                .ok_or("zła nazwa obrazka (litery, cyfry, . _ -, do 64 znaków)")?;
            if images.iter().any(|x| x.name == name) {
                return Err(format!("obrazek „{name}” powtórzony"));
            }
            let data = i
                .get("data")
                .and_then(Value::as_str)
                .ok_or("brak „data” obrazka")?;
            let (data, kind) = decode(data, i.get("type").and_then(Value::as_str))?;
            images.push(Image {
                name: name.to_owned(),
                data,
                kind,
            });
        }
        let mut saved: Vec<(String, String)> = Vec::new();
        if !images.is_empty() {
            let host = self.cfg.host.clone().ok_or("obrazki niedostępne")?;
            for img in &images {
                let file = format!("{}.{}", hejka_xmpp::sha1_hex(&img.data), img.kind.ext());
                host.save_image(&file, &img.data)?;
                saved.push((img.name.clone(), file));
            }
        }
        let mut out = neutralize(body, &saved);
        // Obrazki bez znacznika w treści – na końcu wiadomości.
        for (name, file) in &saved {
            if !body.contains(&format!("{MARK}{name}}}")) {
                if !out.is_empty() {
                    out.push('\n');
                }
                out.push_str(&format!("{MARK}{file}}}"));
            }
        }
        Ok(out)
    }

    /// `send-image` z okna rozmowy: `to` – kontakt sieci (albo `room` – konferencja, od 0.9.4),
    /// `name`, `data` (base64).
    pub(super) fn send_image(&self, data: &Value) -> Result<Value, String> {
        if !self.images_on() {
            return Err(format!("Sieć {} nie przyjmuje obrazków", self.cfg.name));
        }
        let (key, to) = data
            .get("to")
            .and_then(Value::as_str)
            .and_then(|j| self.send_target(j))
            .ok_or("Nieprawidłowy adres odbiorcy obrazka")?;
        let name = data
            .get("name")
            .and_then(Value::as_str)
            .map(media::safe_file_name)
            .unwrap_or_default();
        let raw = data
            .get("data")
            .and_then(Value::as_str)
            .ok_or("Brak danych obrazka")?;
        let (_, kind) = decode(raw, None)?;
        Ok(self.event(
            "send-image",
            json!({ key: to, "name": name, "type": kind.mime(), "data": raw }),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn markers_only_for_images_of_the_message() {
        let saved = [("a.png".to_owned(), "abc.png".to_owned())];
        assert_eq!(
            neutralize("x {image:a.png} y {image:../etc} {image:b", &saved),
            "x {image:abc.png} y [obrazek ../etc] [obrazek b"
        );
        assert_eq!(neutralize("bez znaczników", &[]), "bez znaczników");
    }

    #[test]
    fn image_data_is_checked() {
        let png = B64.encode(b"\x89PNG\r\n\x1a\n0000");
        assert!(decode(&png, Some("image/png")).is_ok());
        assert!(decode(&png, Some("image/jpeg")).is_err());
        assert!(decode(&B64.encode(b"<svg/>"), None).is_err());
        assert!(decode("%%%", None).is_err());
        let big = B64.encode(vec![0u8; MAX_IMAGE + 1]);
        assert!(decode(&big, None).is_err());
        assert!(image_name_ok("kot-1.png") && !image_name_ok("a/b") && !image_name_ok(""));
    }
}
