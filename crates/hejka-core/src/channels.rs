//! Drzewo kanałów sieci z wtyczki (etap 12c, API 3 – funkcja `channels`, od programu 0.9.5):
//! przestrzenie (np. serwery Discorda), kategorie, kanały, wątki i kanały głosowe z liczbą
//! nieprzeczytanych, wzmianek i wyciszeniem. Wtyczka podaje dane (nie HTML) akcją `channels`;
//! tu – granica danych: rodzaje dozwolone zdolnościami sieci (`protocol.conversation`), poprawne
//! identyfikatory, rodzic przed dzieckiem, limity liczby węzłów i długości nazw.

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::contact::clean_text;

/// Najwięcej węzłów drzewa jednego konta.
pub const MAX_NODES: usize = 2000;
/// Najdłuższa nazwa węzła (znaki).
pub const MAX_NAME: usize = 100;
/// Najdłuższy identyfikator węzła (bajty; jak identyfikatory pokojów sieci).
pub const MAX_ID: usize = 64;
/// Liczniki powyżej – przycięte (okno pokazuje „9999”).
pub const MAX_COUNT: u32 = 9999;

/// Zdolności rozmów sieci (`protocol.conversation`): `spaces` – przestrzenie (szyna z lewej),
/// `threads` – wątki pod kanałami, `voice` – kanały głosowe (tylko widoczne), `mentions` – liczba
/// wzmianek, `mute` – wyciszone kanały. Kategorie i kanały ma każda sieć z funkcją `channels`.
pub const CAPABILITIES: [&str; 5] = ["spaces", "threads", "voice", "mentions", "mute"];

/// Rodzaj węzła.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    /// Przestrzeń (serwer, społeczność) – tylko na początku drzewa.
    Space,
    /// Kategoria (nagłówek grupy kanałów).
    Category,
    /// Kanał tekstowy – pokój sieci (`<id>@rooms.<domena>`).
    Channel,
    /// Wątek pod kanałem – też pokój.
    Thread,
    /// Kanał głosowy – widoczny, bez wejścia z okna rozmowy.
    Voice,
}

impl Kind {
    /// Węzeł, do którego się wchodzi jak do pokoju.
    pub fn joinable(self) -> bool {
        matches!(self, Kind::Channel | Kind::Thread)
    }
}

/// Sprawdzony węzeł drzewa.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Node {
    pub id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parent: Option<String>,
    pub kind: Kind,
    pub name: String,
    pub unread: u32,
    pub mentions: u32,
    pub muted: bool,
}

/// Identyfikator węzła: 1–64 bajty, litery i cyfry ASCII oraz `. _ -`.
pub fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= MAX_ID
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
}

fn count(v: Option<&Value>, what: &str) -> Result<u32, String> {
    match v {
        None | Some(Value::Null) => Ok(0),
        Some(v) => v
            .as_u64()
            .map(|n| n.min(u64::from(MAX_COUNT)) as u32)
            .ok_or_else(|| format!("zły „{what}”")),
    }
}

/// Lista węzłów z akcji wtyczki (`items`) – sprawdzona względem zdolności `caps`. Błąd – tekst
/// dla wtyczki (cała lista odrzucona, poprzednie drzewo zostaje).
pub fn parse(items: &Value, caps: &[String]) -> Result<Vec<Node>, String> {
    let has = |c: &str| caps.iter().any(|x| x == c);
    let list = items.as_array().ok_or("„items” – lista węzłów")?;
    if list.len() > MAX_NODES {
        return Err(format!("najwięcej {MAX_NODES} węzłów"));
    }
    let mut out: Vec<Node> = Vec::with_capacity(list.len());
    let mut seen = std::collections::HashMap::<String, Kind>::new();
    for (i, it) in list.iter().enumerate() {
        let bad = |what: &str| format!("węzeł {i}: {what}");
        let id = it
            .get("id")
            .and_then(Value::as_str)
            .filter(|s| valid_id(s))
            .ok_or_else(|| bad("zły „id”"))?;
        if seen.contains_key(id) {
            return Err(bad("powtórzony „id”"));
        }
        let kind: Kind = it
            .get("kind")
            .cloned()
            .and_then(|k| serde_json::from_value(k).ok())
            .ok_or_else(|| bad("„kind”: space, category, channel, thread albo voice"))?;
        let needs = match kind {
            Kind::Space => Some("spaces"),
            Kind::Thread => Some("threads"),
            Kind::Voice => Some("voice"),
            Kind::Category | Kind::Channel => None,
        };
        if let Some(c) = needs.filter(|c| !has(c)) {
            return Err(bad(&format!(
                "rodzaj wymaga zdolności „{c}” w protocol.conversation"
            )));
        }
        let parent = match it.get("parent") {
            None | Some(Value::Null) => None,
            Some(p) => Some(
                p.as_str()
                    .filter(|s| valid_id(s))
                    .ok_or_else(|| bad("zły „parent”"))?
                    .to_owned(),
            ),
        };
        let parent_kind = match &parent {
            None => None,
            Some(p) => Some(
                *seen
                    .get(p.as_str())
                    .ok_or_else(|| bad("„parent” musi być wcześniej na liście"))?,
            ),
        };
        let fits = match kind {
            Kind::Space => parent_kind.is_none(),
            Kind::Category => matches!(parent_kind, None | Some(Kind::Space)),
            Kind::Channel | Kind::Voice => {
                matches!(parent_kind, None | Some(Kind::Space | Kind::Category))
            }
            Kind::Thread => matches!(parent_kind, Some(Kind::Channel)),
        };
        if !fits {
            return Err(bad("niedozwolony rodzic dla tego rodzaju"));
        }
        let name = clean_text(
            it.get("name").and_then(Value::as_str).unwrap_or_default(),
            MAX_NAME,
        );
        if name.is_empty() {
            return Err(bad("pusta „name”"));
        }
        let mentions = count(it.get("mentions"), "mentions")?;
        let muted = match it.get("muted") {
            None | Some(Value::Null) => false,
            Some(v) => v.as_bool().ok_or_else(|| bad("zły „muted”"))?,
        };
        seen.insert(id.to_owned(), kind);
        out.push(Node {
            id: id.to_owned(),
            parent,
            kind,
            name,
            unread: count(it.get("unread"), "unread")?,
            mentions: if has("mentions") { mentions } else { 0 },
            muted: muted && has("mute"),
        });
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn caps(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| (*s).to_owned()).collect()
    }

    #[test]
    fn tree_is_checked_against_capabilities_and_limits() {
        let all = caps(&CAPABILITIES);
        let items = json!([
            { "id": "s1", "kind": "space", "name": "Hejka IM" },
            { "id": "c1", "kind": "category", "parent": "s1", "name": "Rozmowy" },
            { "id": "ch1", "kind": "channel", "parent": "c1", "name": "wydania\u{7}", "unread": 3, "mentions": 1 },
            { "id": "t1", "kind": "thread", "parent": "ch1", "name": "błąd logowania" },
            { "id": "v1", "kind": "voice", "parent": "c1", "name": "Salon", "muted": true },
            { "id": "ch2", "kind": "channel", "name": "x".repeat(300), "unread": 1_000_000 }
        ]);
        let nodes = parse(&items, &all).unwrap();
        assert_eq!(nodes.len(), 6);
        assert_eq!(nodes[2].name, "wydania");
        assert_eq!((nodes[2].unread, nodes[2].mentions), (3, 1));
        assert!(nodes[4].muted && !nodes[4].kind.joinable());
        assert_eq!(nodes[5].name.chars().count(), MAX_NAME);
        assert_eq!(nodes[5].unread, MAX_COUNT);

        // Bez zdolności: przestrzeń odrzucona, wzmianki i wyciszenie pominięte.
        let none = caps(&[]);
        assert!(parse(&items, &none).unwrap_err().contains("spaces"));
        let flat =
            json!([{ "id": "a", "kind": "channel", "name": "a", "mentions": 4, "muted": true }]);
        let n = parse(&flat, &none).unwrap();
        assert_eq!((n[0].mentions, n[0].muted), (0, false));

        // Rodzic: tylko wcześniejszy i pasujący; identyfikatory, nazwy, liczba węzłów.
        for bad in [
            json!([{ "id": "t", "kind": "thread", "name": "t" }]),
            json!([{ "id": "c", "kind": "channel", "parent": "x", "name": "c" }]),
            json!([{ "id": "a", "kind": "channel", "name": "a" }, { "id": "s", "kind": "space", "parent": "a", "name": "s" }]),
            json!([{ "id": "a b", "kind": "channel", "name": "a" }]),
            json!([{ "id": "a", "kind": "channel", "name": "a" }, { "id": "a", "kind": "channel", "name": "b" }]),
            json!([{ "id": "a", "kind": "channel", "name": " \u{1} " }]),
            json!([{ "id": "a", "kind": "room", "name": "a" }]),
            json!([{ "id": "a", "kind": "channel", "name": "a", "unread": -1 }]),
            json!({ "id": "a" }),
        ] {
            assert!(parse(&bad, &all).is_err(), "{bad}");
        }
        let many: Vec<Value> = (0..=MAX_NODES)
            .map(|i| json!({ "id": format!("c{i}"), "kind": "channel", "name": "c" }))
            .collect();
        assert!(parse(&Value::Array(many), &all).is_err());
    }
}
