//! Tłumaczenia dodatku (program od 0.9.29): katalog z paczki (sekcja `languages` w `addon.json`), który
//! program podaje w wiadomości `start` w polu `texts`. Kluczem jest polski tekst z kodu.

use std::collections::BTreeMap;

use serde_json::Value;

/// Teksty w języku programu; bez katalogu (program po polsku albo starszy) – teksty z kodu.
#[derive(Debug, Clone, Default)]
pub struct Texts(BTreeMap<String, String>);

impl Texts {
    /// Z wiadomości `start`.
    pub fn from_start(start: &Value) -> Self {
        let texts = start.pointer("/texts/texts").and_then(Value::as_object);
        Self(
            texts
                .into_iter()
                .flatten()
                .filter_map(|(k, v)| {
                    Some((k.clone(), v.as_str().filter(|t| !t.is_empty())?.into()))
                })
                .collect(),
        )
    }

    /// Tekst z polami `{nazwa}`: `texts.tr("Brak komputera {ip}", &[("ip", &ip)])`.
    pub fn tr(&self, text: &str, args: &[(&str, &str)]) -> String {
        let mut rest = self.0.get(text).map_or(text, String::as_str);
        let mut out = String::with_capacity(rest.len());
        // Jedno przejście: klamry we wstawionej wartości zostają tekstem.
        while let Some(open) = rest.find('{') {
            let (before, after) = rest.split_at(open);
            out.push_str(before);
            let field = after[1..].split_once('}');
            match field
                .and_then(|(name, tail)| Some((args.iter().find(|(k, _)| *k == name)?.1, tail)))
            {
                Some((value, tail)) => {
                    out.push_str(value);
                    rest = tail;
                }
                None => {
                    out.push('{');
                    rest = &after[1..];
                }
            }
        }
        out.push_str(rest);
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn translates_and_fills_once() {
        let t = Texts::from_start(&json!({ "texts": { "language": "en", "texts": {
            "Brak {ip}": "No {ip}", "Puste": "", "n|n|n": { "one": "x", "other": "y" } } } }));
        assert_eq!(t.tr("Brak {ip}", &[("ip", "{ip}")]), "No {ip}");
        assert_eq!(t.tr("Puste", &[]), "Puste");
        assert_eq!(t.tr("{a} i {b}", &[("b", "2")]), "{a} i 2");
        assert_eq!(Texts::from_start(&json!({})).tr("Tekst {", &[]), "Tekst {");
    }
}
