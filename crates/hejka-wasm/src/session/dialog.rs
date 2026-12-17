//! Okno dialogowe wtyczki protokołowej (API 3): akcja `dialog` i zdarzenie `dialog-reply`.
//!
//! Granica danych: wtyczka nie podaje HTML – tylko tekst, przyciski z listy stałych, pola
//! tekstowe i hasła, obrazek PNG/JPEG/GIF i tabelę. Rdzeń sprawdza i przycina wszystko tutaj,
//! a okno programu składa się z tych danych (tekst wstawiany jako tekst, nie HTML). Odpowiedź
//! z okna też jest obca (przychodzi przez polecenie programu) – przechodzi tylko przycisk
//! z tego okna i wartości jego pól, przycięte do limitu pola.
//!
//! Od programu 0.8.4 okno może też czekać na wtyczkę z animacją z puli programu (`busy` –
//! wtyczka wybiera rodzaj z listy stałej, bez własnego HTML), zostać otwarte po odpowiedzi
//! (`keep` – wtyczka podmienia je następną akcją `dialog`) i pokazać kartę osoby (`card`:
//! nazwa, pary „etykieta – wartość”, obrazek jako awatar albo sylwetka programu).

use base64::Engine;
use base64::engine::general_purpose::STANDARD as B64;
use hejka_core::contact;
use hejka_core::media::{ImageKind, sniff};
use serde_json::{Map, Value, json};

/// Przyciski okna (stała lista – napisy daje program).
pub const BUTTONS: &[&str] = &["ok", "cancel", "yes", "no", "accept", "reject"];
/// Najwięcej przycisków, pól, kolumn i wierszy tabeli.
pub const MAX_BUTTONS: usize = 4;
pub const MAX_FIELDS: usize = 8;
pub const MAX_COLUMNS: usize = 8;
pub const MAX_ROWS: usize = 100;
/// Najdłuższy tytuł, treść, etykieta pola i komórka tabeli (znaki).
pub const MAX_TITLE: usize = 120;
pub const MAX_TEXT: usize = 2000;
pub const MAX_LABEL: usize = 80;
pub const MAX_CELL: usize = 200;
/// Najdłuższa nazwa pola (ASCII) i domyślny oraz największy limit wartości pola (znaki).
pub const MAX_FIELD_NAME: usize = 32;
pub const FIELD_DEFAULT: usize = 200;
pub const FIELD_MAX: usize = 1000;
/// Największy obrazek okna (bajty po dekodowaniu base64) – od 0.8.4 jak awatar kontaktu.
pub const MAX_IMAGE: usize = 256 * 1024;
/// Animacje oczekiwania z puli programu (`busy`): `draw` – losowanie (przewijające się sylwetki
/// osób), `wait` – wirujące koło.
pub const BUSY: &[&str] = &["draw", "wait"];
/// Karta osoby: najwięcej par, najdłuższa nazwa, etykieta i wartość (znaki).
pub const MAX_DETAILS: usize = 12;
pub const MAX_CARD_NAME: usize = 120;
pub const MAX_DETAIL_LABEL: usize = 40;
pub const MAX_DETAIL_VALUE: usize = 1000;
/// Najdłuższy własny napis przycisku (znaki) i najwięcej możliwości pola wyboru.
pub const MAX_BUTTON_LABEL: usize = 30;
pub const MAX_OPTIONS: usize = 16;

/// Sprawdzone okno wtyczki: numer prośby, dane dla okna programu (`view`) i to, czego trzeba
/// do sprawdzenia odpowiedzi.
#[derive(Debug, Clone, PartialEq)]
pub struct Dialog {
    pub request: u32,
    /// Dane okna: `request`, `title`, `text`, `buttons`, `fields` (`name`, `label`, `kind` –
    /// `text`/`password`, `max`, `value`), `image` (`type`, `data` base64) albo `null`,
    /// `table` (`columns`, `rows`) albo `null`.
    pub view: Value,
    buttons: Vec<&'static str>,
    /// Przyciski, po których okno zostaje otwarte i czeka na następne okno wtyczki (`keep`).
    keep: Vec<&'static str>,
    /// Pola: nazwa, limit, pole hasła.
    fields: Vec<(String, usize, bool)>,
    /// Pola wyboru: nazwa → możliwości (odpowiedź spoza listy – pierwsza możliwość).
    choices: Vec<(String, Vec<String>)>,
    /// Pola przedziału (`range`): nazwa → (najmniej, najwięcej, wartość domyślna).
    ranges: Vec<(String, i64, i64, (i64, i64))>,
}

/// Największy zakres liczb pola przedziału (`range`).
pub const RANGE_LIMIT: i64 = 1_000_000;
/// Najdłuższy symbol możliwości (`symbols` pola wyboru) – znaki.
pub const MAX_SYMBOL: usize = 4;

/// Wartość pola przedziału „od,do” w granicach `lo..=hi` (od ≤ do); `None` – zła.
pub fn range_value(v: &str, lo: i64, hi: i64) -> Option<(i64, i64)> {
    let (a, b) = v.split_once(',')?;
    let (a, b) = (a.trim().parse::<i64>().ok()?, b.trim().parse::<i64>().ok()?);
    ((lo..=hi).contains(&a) && (lo..=hi).contains(&b) && a <= b).then_some((a, b))
}

fn line(args: &Value, key: &str, max: usize) -> String {
    args.get(key)
        .and_then(Value::as_str)
        .map(|t| contact::clean_text(t, max))
        .unwrap_or_default()
}

/// Tekst w wielu wierszach (bez innych znaków sterujących), do `max` znaków.
fn lines(t: &str, max: usize) -> String {
    t.chars()
        .filter(|c| *c == '\n' || !c.is_control())
        .take(max)
        .collect::<String>()
        .trim()
        .to_owned()
}

/// Treść okna – wiele wierszy, do [`MAX_TEXT`] znaków.
fn body(args: &Value) -> String {
    args.get("text")
        .and_then(Value::as_str)
        .map(|t| lines(t, MAX_TEXT))
        .unwrap_or_default()
}

/// Karta osoby (`card`): niepusta nazwa i do [`MAX_DETAILS`] par `[etykieta, wartość]`
/// (wartość – tekst albo liczba, w wielu wierszach; pary z pustą wartością są pomijane).
fn card(v: &Value) -> Result<Value, String> {
    let name = v
        .get("name")
        .and_then(Value::as_str)
        .map(|n| contact::clean_text(n, MAX_CARD_NAME))
        .filter(|n| !n.is_empty())
        .ok_or("„card”: brak „name”")?;
    let mut details = Vec::new();
    if let Some(list) = v.get("details").filter(|d| !d.is_null()) {
        let list = list.as_array().ok_or("„card.details”: lista par")?;
        if list.len() > MAX_DETAILS {
            return Err(format!("„card.details”: najwięcej {MAX_DETAILS} par"));
        }
        for pair in list {
            let (label, value) = match pair.as_array().map(Vec::as_slice) {
                Some([Value::String(l), Value::String(v)]) => (l.clone(), v.clone()),
                Some([Value::String(l), Value::Number(n)]) => (l.clone(), n.to_string()),
                _ => return Err("„card.details”: para [etykieta, wartość]".into()),
            };
            let value = lines(&value, MAX_DETAIL_VALUE);
            if !value.is_empty() {
                details.push(json!([
                    contact::clean_text(&label, MAX_DETAIL_LABEL),
                    value
                ]));
            }
        }
    }
    Ok(json!({ "name": name, "details": details }))
}

fn valid_field_name(n: &str) -> bool {
    !n.is_empty()
        && n.len() <= MAX_FIELD_NAME
        && n.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
}

/// Wartość pola: jeden wiersz, bez znaków sterujących, do `max` znaków.
fn field_value(v: &str, max: usize) -> String {
    v.chars().filter(|c| !c.is_control()).take(max).collect()
}

impl Dialog {
    /// Okno z argumentów akcji `dialog`; `Err` – powód odmowy (do dziennika wtyczki).
    pub fn parse(args: &Value) -> Result<Self, String> {
        let request = args
            .get("request")
            .and_then(Value::as_u64)
            .and_then(|v| u32::try_from(v).ok())
            .ok_or("brak „request”")?;
        let title = line(args, "title", MAX_TITLE);
        let text = body(args);

        let busy_given = args.get("busy").is_some_and(|b| !b.is_null());
        let buttons: Vec<&'static str> = match args.get("buttons") {
            // Okno czekające (`busy`) – domyślnie tylko „Anuluj”.
            None | Some(Value::Null) if busy_given => vec!["cancel"],
            None | Some(Value::Null) => vec!["ok"],
            Some(Value::Array(list)) => {
                let mut out = Vec::new();
                for b in list {
                    let b = b.as_str().ok_or("„buttons”: lista nazw")?;
                    let known = BUTTONS.iter().find(|x| **x == b).ok_or_else(|| {
                        format!("nieznany przycisk „{}”", contact::clean_text(b, 20))
                    })?;
                    if !out.contains(known) {
                        out.push(*known);
                    }
                }
                if out.is_empty() || out.len() > MAX_BUTTONS {
                    return Err(format!("od 1 do {MAX_BUTTONS} przycisków"));
                }
                out
            }
            Some(_) => return Err("„buttons”: lista nazw".into()),
        };
        // Własne napisy przycisków (np. „Losuj ponownie”) – tylko dla przycisków tego okna.
        let mut labels = Map::new();
        match args.get("labels") {
            None | Some(Value::Null) => {}
            Some(Value::Object(m)) => {
                for (b, l) in m {
                    if !buttons.contains(&b.as_str()) {
                        return Err(format!(
                            "„labels”: przycisku „{}” nie ma w oknie",
                            contact::clean_text(b, 20)
                        ));
                    }
                    let l = l
                        .as_str()
                        .map(|l| contact::clean_text(l, MAX_BUTTON_LABEL))
                        .filter(|l| !l.is_empty())
                        .ok_or("„labels”: napisy – niepusty tekst")?;
                    labels.insert(b.clone(), Value::String(l));
                }
            }
            Some(_) => return Err("„labels”: obiekt { przycisk: napis }".into()),
        }
        // Przyciski, po których okno czeka na następne okno wtyczki (nie „cancel” – zamyka zawsze).
        let mut keep = Vec::new();
        match args.get("keep") {
            None | Some(Value::Null) => {}
            Some(Value::Array(list)) => {
                for b in list {
                    let b = b.as_str().ok_or("„keep”: lista nazw przycisków")?;
                    let known = buttons
                        .iter()
                        .find(|x| **x == b && **x != "cancel")
                        .ok_or_else(|| {
                            format!(
                                "„keep”: przycisku „{}” nie ma w oknie (albo to „cancel”)",
                                contact::clean_text(b, 20)
                            )
                        })?;
                    if !keep.contains(known) {
                        keep.push(*known);
                    }
                }
            }
            Some(_) => return Err("„keep”: lista nazw przycisków".into()),
        }
        let busy = match args.get("busy") {
            None | Some(Value::Null) => Value::Null,
            Some(Value::String(b)) if BUSY.contains(&b.as_str()) => Value::String(b.clone()),
            Some(_) => return Err(format!("„busy”: jedno z {}", BUSY.join(", "))),
        };

        let mut fields = Vec::new();
        let mut choices = Vec::new();
        let mut ranges = Vec::new();
        let mut field_views = Vec::new();
        if let Some(list) = args.get("fields").filter(|f| !f.is_null()) {
            let list = list.as_array().ok_or("„fields”: lista pól")?;
            if list.len() > MAX_FIELDS {
                return Err(format!("najwięcej {MAX_FIELDS} pól"));
            }
            for f in list {
                let name = f
                    .get("name")
                    .and_then(Value::as_str)
                    .filter(|n| valid_field_name(n))
                    .ok_or("pole: zła „name” (litery, cyfry, _ i -, do 32 znaków)")?;
                if fields.iter().any(|(n, _, _)| n == name) {
                    return Err(format!("pole „{name}” powtórzone"));
                }
                let kind = match f.get("kind").and_then(Value::as_str) {
                    None | Some("text") => "text",
                    Some("password") => "password",
                    Some("choice") => "choice",
                    Some("range") => "range",
                    Some(_) => {
                        return Err("pole: „kind” – text, password, choice albo range".into());
                    }
                };
                // Pole przedziału (program 0.8.5): dwa suwaki „od–do” w granicach `min`–`max`.
                if kind == "range" {
                    let num = |k: &str| f.get(k).and_then(Value::as_i64);
                    let (Some(lo), Some(hi)) = (num("min"), num("max")) else {
                        return Err("pole przedziału: „min” i „max” – liczby".into());
                    };
                    if lo >= hi || lo < -RANGE_LIMIT || hi > RANGE_LIMIT {
                        return Err(format!(
                            "pole przedziału: „min” < „max”, w granicach ±{RANGE_LIMIT}"
                        ));
                    }
                    let value = f
                        .get("value")
                        .and_then(Value::as_str)
                        .and_then(|v| range_value(v, lo, hi))
                        .unwrap_or((lo, hi));
                    field_views.push(json!({
                        "name": name,
                        "label": line(f, "label", MAX_LABEL),
                        "kind": kind,
                        "min": lo,
                        "max": hi,
                        "value": format!("{},{}", value.0, value.1),
                        "options": [],
                    }));
                    ranges.push((name.to_owned(), lo, hi, value));
                    fields.push((name.to_owned(), 32, false));
                    continue;
                }
                let options: Vec<String> = if kind == "choice" {
                    let list = f
                        .get("options")
                        .and_then(Value::as_array)
                        .ok_or("pole wyboru: brak „options”")?;
                    let opts: Vec<String> = list
                        .iter()
                        .map(|o| o.as_str().map(|o| contact::clean_text(o, MAX_LABEL)))
                        .collect::<Option<_>>()
                        .ok_or("„options”: lista napisów")?;
                    if opts.is_empty()
                        || opts.len() > MAX_OPTIONS
                        || opts.iter().any(String::is_empty)
                    {
                        return Err(format!("„options”: od 1 do {MAX_OPTIONS} niepustych"));
                    }
                    opts
                } else {
                    Vec::new()
                };
                let max = match f.get("max") {
                    None | Some(Value::Null) => FIELD_DEFAULT,
                    Some(v) => v
                        .as_u64()
                        .filter(|n| (1..=FIELD_MAX as u64).contains(n))
                        .ok_or_else(|| format!("pole: „max” od 1 do {FIELD_MAX}"))?
                        as usize,
                };
                // Hasło nie wraca do okna z wtyczki – pole hasła jest zawsze puste.
                let value = match kind {
                    "password" => String::new(),
                    "choice" => f
                        .get("value")
                        .and_then(Value::as_str)
                        .filter(|v| options.iter().any(|o| o == v))
                        .unwrap_or(&options[0])
                        .to_owned(),
                    _ => f
                        .get("value")
                        .and_then(Value::as_str)
                        .map(|v| field_value(v, max))
                        .unwrap_or_default(),
                };
                // Wybór przyciskami z symbolami (program 0.8.5): `style: "symbols"`, `symbols` – po
                // jednym krótkim znaku na możliwość (np. ♀ ♂).
                let symbols: Vec<String> = match (kind, f.get("style").and_then(Value::as_str)) {
                    (_, None) => Vec::new(),
                    ("choice", Some("symbols")) => {
                        let list = f
                            .get("symbols")
                            .and_then(Value::as_array)
                            .ok_or("pole wyboru: brak „symbols”")?;
                        let syms: Vec<String> = list
                            .iter()
                            .map(|o| {
                                o.as_str()
                                    .map(|o| contact::clean_text(o, MAX_SYMBOL))
                                    .filter(|o| !o.is_empty())
                            })
                            .collect::<Option<_>>()
                            .ok_or("„symbols”: niepuste napisy")?;
                        if syms.len() != options.len() {
                            return Err("„symbols”: tyle, ile „options”".into());
                        }
                        syms
                    }
                    _ => return Err("pole: „style” – tylko „symbols” pola wyboru".into()),
                };
                field_views.push(json!({
                    "name": name,
                    "label": line(f, "label", MAX_LABEL),
                    "kind": kind,
                    "max": max,
                    "value": value,
                    "options": options,
                    "symbols": symbols,
                }));
                if kind == "choice" {
                    choices.push((name.to_owned(), options));
                }
                fields.push((name.to_owned(), max, kind == "password"));
            }
        }

        let image = match args.get("image") {
            None | Some(Value::Null) => Value::Null,
            Some(Value::String(d)) => {
                if d.len() > MAX_IMAGE * 4 / 3 + 4 {
                    return Err(format!("obrazek większy niż {} KiB", MAX_IMAGE / 1024));
                }
                let data = B64.decode(d).map_err(|_| "zły „image” (base64)")?;
                let kind = sniff(&data)
                    .filter(|k| {
                        matches!(
                            k,
                            ImageKind::Png | ImageKind::Jpeg | ImageKind::Gif | ImageKind::Webp
                        )
                    })
                    .filter(|_| data.len() <= MAX_IMAGE)
                    .ok_or("„image”: obrazek PNG, JPEG, GIF albo WebP do 256 KiB")?;
                json!({ "type": kind.mime(), "data": B64.encode(&data) })
            }
            Some(_) => return Err("zły „image”".into()),
        };

        let table = match args.get("table") {
            None | Some(Value::Null) => Value::Null,
            Some(t) => {
                let columns: Vec<String> = t
                    .get("columns")
                    .and_then(Value::as_array)
                    .ok_or("„table”: brak „columns”")?
                    .iter()
                    .map(|c| c.as_str().map(|c| contact::clean_text(c, MAX_LABEL)))
                    .collect::<Option<_>>()
                    .ok_or("„table.columns”: lista napisów")?;
                if columns.is_empty() || columns.len() > MAX_COLUMNS {
                    return Err(format!("tabela: od 1 do {MAX_COLUMNS} kolumn"));
                }
                let rows = t
                    .get("rows")
                    .and_then(Value::as_array)
                    .ok_or("„table”: brak „rows”")?;
                if rows.len() > MAX_ROWS {
                    return Err(format!("tabela: najwięcej {MAX_ROWS} wierszy"));
                }
                let mut out = Vec::with_capacity(rows.len());
                for r in rows {
                    let cells = r.as_array().ok_or("„table.rows”: wiersz to lista")?;
                    // Wiersz ma tyle komórek, ile kolumn: brakujące puste, nadmiarowe pominięte.
                    let row: Vec<String> = (0..columns.len())
                        .map(|i| match cells.get(i) {
                            Some(Value::String(s)) => contact::clean_text(s, MAX_CELL),
                            Some(Value::Number(n)) => n.to_string(),
                            _ => String::new(),
                        })
                        .collect();
                    out.push(row);
                }
                json!({ "columns": columns, "rows": out })
            }
        };

        let card = match args.get("card") {
            None | Some(Value::Null) => Value::Null,
            Some(c) => card(c)?,
        };
        // Okno czekające to tylko tytuł, tekst, animacja i przyciski.
        if !busy.is_null()
            && (!fields.is_empty() || !table.is_null() || !card.is_null() || !image.is_null())
        {
            return Err("okno z „busy” nie ma pól, tabeli, karty ani obrazka".into());
        }
        if title.is_empty()
            && text.is_empty()
            && fields.is_empty()
            && table.is_null()
            && card.is_null()
        {
            return Err("puste okno (bez „title”, „text”, „fields”, „table” i „card”)".into());
        }
        let view = json!({
            "request": request,
            "title": title,
            "text": text,
            "buttons": buttons,
            "labels": labels,
            "fields": field_views,
            "image": image,
            "table": table,
            "busy": busy,
            "keep": keep,
            "card": card,
        });
        Ok(Self {
            request,
            view,
            buttons,
            keep,
            fields,
            choices,
            ranges,
        })
    }

    /// Odpowiedź z okna (`request`, `button`, `values`) → dane zdarzenia `dialog-reply`.
    /// Zamknięcie okna to zawsze `cancel`; inny przycisk – tylko z tego okna.
    pub fn reply(&self, data: &Value) -> Result<Value, String> {
        if data.get("request").and_then(Value::as_u64) != Some(u64::from(self.request)) {
            return Err("odpowiedź na inne okno".into());
        }
        let button = data
            .get("button")
            .and_then(Value::as_str)
            .and_then(|b| {
                self.buttons
                    .iter()
                    .copied()
                    .chain(["cancel"])
                    .find(|x| *x == b)
            })
            .ok_or("przycisku nie ma w tym oknie")?;
        let given = data.get("values").and_then(Value::as_object);
        let mut values = Map::new();
        for (name, max, _) in &self.fields {
            let v = given
                .and_then(|g| g.get(name))
                .and_then(Value::as_str)
                .map(|v| field_value(v, *max))
                .unwrap_or_default();
            let v = match self.choices.iter().find(|(n, _)| n == name) {
                Some((_, opts)) if !opts.contains(&v) => opts[0].clone(),
                _ => v,
            };
            // Przedział spoza granic – wartość z okna wtyczki.
            let v = match self.ranges.iter().find(|(n, ..)| n == name) {
                Some((_, lo, hi, d)) => {
                    let (a, b) = range_value(&v, *lo, *hi).unwrap_or(*d);
                    format!("{a},{b}")
                }
                None => v,
            };
            values.insert(name.clone(), Value::String(v));
        }
        Ok(json!({ "request": self.request, "button": button, "values": values }))
    }

    /// Czy po tym przycisku okno zostaje otwarte (`keep`) – czeka na następne okno wtyczki.
    pub fn keeps(&self, button: &str) -> bool {
        self.keep.contains(&button)
    }

    /// Niepuste wartości pól hasła z odpowiedzi [`Dialog::reply`] potwierdzonej przyciskiem
    /// `ok`, `yes` albo `accept` – hasła wpisane i zatwierdzone przez użytkownika (dla
    /// `account-password`).
    pub fn typed_passwords(&self, reply: &Value) -> Vec<String> {
        if !matches!(reply["button"].as_str(), Some("ok" | "yes" | "accept")) {
            return Vec::new();
        }
        self.fields
            .iter()
            .filter(|(_, _, password)| *password)
            .filter_map(|(name, _, _)| reply["values"][name].as_str())
            .filter(|v| !v.is_empty())
            .map(str::to_owned)
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const GIF: &[u8] = b"GIF89a\x01\0\x01\0\0\0\0;";

    #[test]
    fn dialog_is_checked_and_trimmed() {
        let d = Dialog::parse(&json!({
            "request": 7,
            "title": "Aktywne\nsesje",
            "text": "Wiersz 1\nWiersz 2\u{7}",
            "buttons": ["reject", "ok", "ok"],
            "fields": [
                { "name": "kod", "label": "Kod z obrazka", "max": 6, "value": "abcdefgh" },
                { "name": "haslo", "kind": "password", "value": "nie-wraca" }
            ],
            "image": B64.encode(GIF),
            "table": { "columns": ["Adres", "Program"], "rows": [["1.2.3.4", "GG", "nadmiar"], [5]] }
        }))
        .unwrap();
        assert_eq!(d.view["title"], "Aktywne sesje");
        assert_eq!(d.view["text"], "Wiersz 1\nWiersz 2");
        assert_eq!(d.view["buttons"], json!(["reject", "ok"]));
        assert_eq!(d.view["fields"][0]["value"], "abcdef");
        assert_eq!(d.view["fields"][1]["value"], "");
        assert_eq!(d.view["image"]["type"], "image/gif");
        assert_eq!(
            d.view["table"]["rows"],
            json!([["1.2.3.4", "GG"], ["5", ""]])
        );
    }

    #[test]
    fn bad_dialogs_are_refused() {
        let bad = [
            json!({ "title": "x" }),
            json!({ "request": 1 }),
            json!({ "request": 1, "title": "x", "buttons": ["usun"] }),
            json!({ "request": 1, "title": "x", "buttons": [] }),
            json!({ "request": 1, "title": "x", "buttons": ["ok", "cancel", "yes", "no", "accept"] }),
            json!({ "request": 1, "fields": [{ "name": "a b" }] }),
            json!({ "request": 1, "fields": [{ "name": "a" }, { "name": "a" }] }),
            json!({ "request": 1, "fields": [{ "name": "a", "kind": "html" }] }),
            json!({ "request": 1, "fields": [{ "name": "a", "max": 5000 }] }),
            json!({ "request": 1, "fields": (0..9).map(|i| json!({ "name": format!("p{i}") })).collect::<Vec<_>>() }),
            json!({ "request": 1, "title": "x", "image": B64.encode(b"<svg/>") }),
            json!({ "request": 1, "title": "x", "image": B64.encode(vec![b'G'; MAX_IMAGE + 1]) }),
            json!({ "request": 1, "table": { "columns": [], "rows": [] } }),
            json!({ "request": 1, "table": { "columns": ["a"], "rows": vec![json!(["x"]); MAX_ROWS + 1] } }),
        ];
        for args in bad {
            assert!(Dialog::parse(&args).is_err(), "{args}");
        }
    }

    #[test]
    fn symbols_and_ranges() {
        let d = Dialog::parse(&json!({ "request": 3, "fields": [
            { "name": "g", "kind": "choice", "options": ["Wszyscy", "Kobiety"], "style": "symbols",
              "symbols": ["⚥", "♀"] },
            { "name": "wiek", "kind": "range", "min": 16, "max": 120, "value": "20,35" }] }))
        .unwrap();
        assert_eq!(d.view["fields"][0]["symbols"], json!(["⚥", "♀"]));
        assert_eq!(d.view["fields"][1]["value"], "20,35");
        let r = d
            .reply(&json!({ "request": 3, "button": "ok", "values": { "g": "Kobiety", "wiek": "18,200" } }))
            .unwrap();
        assert_eq!(
            r["values"]["wiek"], "20,35",
            "spoza granic – wartość z okna"
        );
        let r = d
            .reply(&json!({ "request": 3, "button": "ok", "values": { "wiek": " 30 , 40" } }))
            .unwrap();
        assert_eq!(r["values"]["wiek"], "30,40");
        for bad in [
            json!({ "name": "a", "kind": "range", "min": 5, "max": 5 }),
            json!({ "name": "a", "kind": "range", "min": 1 }),
            json!({ "name": "a", "kind": "choice", "options": ["x"], "style": "symbols", "symbols": [] }),
            json!({ "name": "a", "kind": "text", "style": "symbols" }),
        ] {
            assert!(
                Dialog::parse(&json!({ "request": 1, "fields": [bad.clone()] })).is_err(),
                "{bad}"
            );
        }
        assert_eq!(range_value("16,120", 16, 120), Some((16, 120)));
        assert_eq!(range_value("40,30", 16, 120), None);
    }

    #[test]
    fn labels_and_choices() {
        let d = Dialog::parse(&json!({
            "request": 5, "title": "Losuj", "buttons": ["ok", "cancel"],
            "labels": { "ok": "Losuj\nponownie" },
            "fields": [{ "name": "plec", "kind": "choice", "options": ["Wszyscy", "Kobiety"],
                         "value": "Inne" }]
        }))
        .unwrap();
        assert_eq!(d.view["labels"], json!({ "ok": "Losuj ponownie" }));
        assert_eq!(d.view["fields"][0]["value"], "Wszyscy");
        assert_eq!(
            d.view["fields"][0]["options"],
            json!(["Wszyscy", "Kobiety"])
        );
        let r = |v: &str| {
            d.reply(&json!({ "request": 5, "button": "ok", "values": { "plec": v } }))
                .unwrap()["values"]["plec"]
                .clone()
        };
        assert_eq!(r("Kobiety"), "Kobiety");
        assert_eq!(r("Mężczyźni"), "Wszyscy");
        for bad in [
            json!({ "request": 1, "title": "x", "labels": { "yes": "Tak!" } }),
            json!({ "request": 1, "title": "x", "labels": { "ok": "" } }),
            json!({ "request": 1, "title": "x", "labels": ["ok"] }),
            json!({ "request": 1, "fields": [{ "name": "a", "kind": "choice" }] }),
            json!({ "request": 1, "fields": [{ "name": "a", "kind": "choice", "options": [] }] }),
            json!({ "request": 1, "fields": [{ "name": "a", "kind": "choice", "options": [1] }] }),
        ] {
            assert!(Dialog::parse(&bad).is_err(), "{bad}");
        }
    }

    /// Od 0.8.4: okno czekające z animacją z puli programu, okno zostające po przycisku i karta
    /// osoby z awatarem (WebP i obrazki do 256 KiB).
    #[test]
    fn busy_keep_and_card() {
        let d = Dialog::parse(
            &json!({ "request": 3, "title": "Losowanie", "text": "Szukam…",
                                       "busy": "draw" }),
        )
        .unwrap();
        assert_eq!(d.view["busy"], "draw");
        assert_eq!(d.view["buttons"], json!(["cancel"]));
        assert!(!d.keeps("cancel"));

        let webp = [b"RIFF\0\0\0\0WEBPVP8 ".as_slice(), &[0u8; 200_000]].concat();
        let d = Dialog::parse(&json!({
            "request": 3, "title": "Wylosowana osoba", "buttons": ["ok", "yes", "no"],
            "keep": ["yes", "yes"], "image": B64.encode(&webp),
            "card": { "name": "Ola\nz testu", "details": [
                ["Wiek", 27], ["Miasto", "Kraków"], ["O mnie", "Wiersz 1\nWiersz 2\u{7}"],
                ["Opis", ""] ] }
        }))
        .unwrap();
        assert_eq!(d.view["image"]["type"], "image/webp");
        assert_eq!(d.view["keep"], json!(["yes"]));
        assert!(d.keeps("yes") && !d.keeps("ok") && !d.keeps("no"));
        assert_eq!(d.view["card"]["name"], "Ola z testu");
        assert_eq!(
            d.view["card"]["details"],
            json!([
                ["Wiek", "27"],
                ["Miasto", "Kraków"],
                ["O mnie", "Wiersz 1\nWiersz 2"]
            ])
        );
        // Sama karta wystarcza na okno.
        assert!(Dialog::parse(&json!({ "request": 1, "card": { "name": "X" } })).is_ok());

        for bad in [
            json!({ "request": 1, "title": "x", "busy": "html" }),
            json!({ "request": 1, "title": "x", "busy": true }),
            json!({ "request": 1, "title": "x", "busy": "wait", "fields": [{ "name": "a" }] }),
            json!({ "request": 1, "title": "x", "busy": "wait", "card": { "name": "a" } }),
            json!({ "request": 1, "title": "x", "busy": "wait", "image": B64.encode(GIF) }),
            json!({ "request": 1, "title": "x", "keep": ["yes"] }),
            json!({ "request": 1, "title": "x", "buttons": ["ok", "cancel"], "keep": ["cancel"] }),
            json!({ "request": 1, "title": "x", "keep": "ok" }),
            json!({ "request": 1, "card": { "name": "" } }),
            json!({ "request": 1, "card": { "name": "a", "details": [["a"]] } }),
            json!({ "request": 1, "card": { "name": "a", "details": [["a", {}]] } }),
            json!({ "request": 1, "card": { "name": "a", "details": vec![json!(["a", "b"]); MAX_DETAILS + 1] } }),
            json!({ "request": 1, "title": "x", "image": B64.encode(vec![0x89; MAX_IMAGE + 1]) }),
        ] {
            assert!(Dialog::parse(&bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn replies_only_for_this_dialog() {
        let d = Dialog::parse(&json!({
            "request": 3, "title": "Hasło", "buttons": ["ok"],
            "fields": [{ "name": "nowe", "kind": "password", "max": 4 }]
        }))
        .unwrap();
        assert_eq!(
            d.reply(&json!({ "request": 3, "button": "ok", "values": { "nowe": "12345\n", "obce": "x" } }))
                .unwrap(),
            json!({ "request": 3, "button": "ok", "values": { "nowe": "1234" } })
        );
        // Zamknięcie okna – zawsze „cancel”, także bez takiego przycisku; puste pola.
        assert_eq!(
            d.reply(&json!({ "request": 3, "button": "cancel" }))
                .unwrap()["values"],
            json!({ "nowe": "" })
        );
        let r = d
            .reply(&json!({ "request": 3, "button": "ok", "values": { "nowe": "abcd" } }))
            .unwrap();
        assert_eq!(d.typed_passwords(&r), ["abcd"]);
        let r = d
            .reply(&json!({ "request": 3, "button": "cancel", "values": { "nowe": "abcd" } }))
            .unwrap();
        assert!(d.typed_passwords(&r).is_empty());
        assert!(d.reply(&json!({ "request": 4, "button": "ok" })).is_err());
        assert!(d.reply(&json!({ "request": 3, "button": "yes" })).is_err());
    }
}
