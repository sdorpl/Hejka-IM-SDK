//! Katalog sieci z wtyczki (`protocol.directory`, API 2). Okno „Wyszukiwanie kontaktów” zna
//! katalogi XMPP (przeglądarka usług, formularz, wyniki w tabeli) – sesja wtyczki udaje jedną
//! usługę wyszukiwania pod adresem domeny sieci (np. `gg`), więc okno działa bez zmian.
//! Formularz ustala rdzeń (stałe pola – wtyczka nie podaje własnych), odpowiedź okna staje się
//! zdarzeniem `directory-search`, a akcja wtyczki `directory-result` – tabelą wyników.
//!
//! Granica danych: odpowiedź okna sprawdza rdzeń (długości, rok urodzenia, identyfikator),
//! wyniki wtyczki – też (identyfikatory, przycięte teksty, do [`MAX_RESULTS`] wierszy).

use hejka_core::contact::{Availability, clean_text};
use hejka_core::room::{FieldKind, FieldOption, Form, FormField};
use hejka_xmpp::{DiscoItem, Event, Identity, Query, SearchResults};
use serde_json::{Value, json};

use super::{MAX_REASON, Session, u32_arg, valid_id};

/// Najdłuższe pole wyszukiwania (imię, miejscowość…).
pub const MAX_TEXT: usize = 64;
/// Najwięcej wierszy jednej odpowiedzi katalogu.
pub const MAX_RESULTS: usize = 100;
/// Usługa wyszukiwania (XEP-0055) – okno szuka katalogów po tej cesze.
const NS_SEARCH: &str = "jabber:iq:search";

/// Pola tekstowe formularza: (pole, etykieta).
const TEXT_FIELDS: [(&str, &str); 5] = [
    ("first", "Imię"),
    ("last", "Nazwisko"),
    ("nick", "Pseudonim"),
    ("city", "Miejscowość"),
    ("birth", "Rok urodzenia"),
];

fn field(var: &str, label: &str, kind: FieldKind) -> FormField {
    FormField {
        var: var.into(),
        label: label.into(),
        kind,
        desc: String::new(),
        required: false,
        values: Vec::new(),
        options: Vec::new(),
        media: None,
    }
}

/// Formularz katalogu; `login` – etykieta identyfikatora sieci (np. „Numer GG”).
fn form(login: &str) -> Form {
    let mut fields = vec![field("id", login, FieldKind::TextSingle)];
    fields.extend(
        TEXT_FIELDS
            .iter()
            .map(|(v, l)| field(v, l, FieldKind::TextSingle)),
    );
    if let Some(b) = fields.iter_mut().find(|f| f.var == "birth") {
        b.desc = "Rok albo przedział, np. 1980 albo 1980 1985".into();
    }
    let mut gender = field("gender", "Płeć", FieldKind::ListSingle);
    gender.options = [
        ("", "dowolna"),
        ("female", "kobieta"),
        ("male", "mężczyzna"),
    ]
    .iter()
    .map(|(v, l)| FieldOption {
        label: (*l).into(),
        value: (*v).into(),
    })
    .collect();
    gender.values = vec![String::new()];
    fields.push(gender);
    fields.push(field("active", "Tylko dostępni", FieldKind::Boolean));
    Form {
        title: String::new(),
        instructions: "Wpisz co najmniej jedno z pól.".into(),
        fields,
    }
}

/// Rok urodzenia: „1980” albo przedział „1980 1985”.
fn valid_birth(s: &str) -> bool {
    let years: Vec<&str> = s.split(' ').collect();
    (1..=2).contains(&years.len())
        && years
            .iter()
            .all(|y| y.len() == 4 && y.bytes().all(|b| b.is_ascii_digit()))
}

/// Odpowiedź okna → dane zdarzenia `directory-search` (bez `request`).
pub(super) fn search_data(answer: &[(String, Vec<String>)]) -> Result<Value, String> {
    let get = |k: &str| {
        answer
            .iter()
            .find(|(v, _)| v == k)
            .and_then(|(_, vals)| vals.first())
            .map(|s| s.trim().to_owned())
            .unwrap_or_default()
    };
    let mut data = json!({});
    let mut any = false;
    let id = get("id");
    if !id.is_empty() {
        if !valid_id(&id) {
            return Err("Nieprawidłowy identyfikator w polu wyszukiwania".into());
        }
        any = true;
    }
    data["id"] = if id.is_empty() {
        Value::Null
    } else {
        json!(id)
    };
    for (k, label) in TEXT_FIELDS {
        let v = get(k);
        if v.chars().count() > MAX_TEXT || v.chars().any(char::is_control) {
            return Err(format!("Pole „{label}”: najwyżej {MAX_TEXT} znaków"));
        }
        if k == "birth" && !v.is_empty() && !valid_birth(&v) {
            return Err("Rok urodzenia: rok albo przedział, np. 1980 albo 1980 1985".into());
        }
        any |= !v.is_empty();
        data[k] = if v.is_empty() { Value::Null } else { json!(v) };
    }
    if !any {
        return Err("Wpisz co najmniej jedno pole wyszukiwania".into());
    }
    data["gender"] = match get("gender").as_str() {
        "" => Value::Null,
        g @ ("female" | "male") => json!(g),
        _ => return Err("Nieprawidłowa płeć w polu wyszukiwania".into()),
    };
    data["active"] = json!(matches!(get("active").as_str(), "1" | "true"));
    Ok(data)
}

/// Nazwa stanu w tabeli wyników (jak w menu stanów).
fn state_name(a: Availability) -> &'static str {
    match a {
        Availability::Available => "Połączony",
        Availability::Chatty => "Wolny",
        Availability::Away => "Oddalony",
        Availability::ExtendedAway => "Nieobecny",
        Availability::Busy => "Nie przeszkadzać",
        Availability::Invisible | Availability::Unavailable => "Rozłączony",
    }
}

/// Wyniki wtyczki → tabela okna: (pole, nagłówek) i wiersze; `jid` – pełny adres w sieci.
pub(super) fn results(
    items: &[Value],
    login: &str,
    jid: impl Fn(&str) -> String,
) -> Result<SearchResults, String> {
    if items.len() > MAX_RESULTS {
        return Err(format!("najwięcej {MAX_RESULTS} wyników naraz"));
    }
    let mut columns = vec![("jid".to_owned(), login.to_owned())];
    columns.extend(
        [
            ("nick", "Pseudonim"),
            ("first", "Imię"),
            ("last", "Nazwisko"),
            ("city", "Miejscowość"),
            ("birth", "Rok urodzenia"),
            ("status", "Stan"),
        ]
        .iter()
        .map(|(v, l)| ((*v).to_owned(), (*l).to_owned())),
    );
    let mut rows = Vec::with_capacity(items.len());
    for it in items {
        let id = it
            .get("id")
            .and_then(Value::as_str)
            .filter(|i| valid_id(i))
            .ok_or("wynik bez poprawnego „id”")?;
        let mut row = vec![jid(id)];
        for k in ["nick", "first", "last", "city", "birth"] {
            row.push(
                it.get(k)
                    .and_then(Value::as_str)
                    .map(|s| clean_text(s, MAX_TEXT))
                    .unwrap_or_default(),
            );
        }
        let state = match it.get("status") {
            None | Some(Value::Null) => "",
            Some(s) => {
                state_name(serde_json::from_value(s.clone()).map_err(|_| "wynik ze złym „status”")?)
            }
        };
        row.push(state.to_owned());
        rows.push(row);
    }
    Ok(SearchResults { columns, rows })
}

impl Session {
    /// Adres usługi katalogu tej sieci (domena), gdy wtyczka ma katalog.
    pub(super) fn is_directory(&self, jid: &str) -> bool {
        self.v2() && self.cfg.directory.is_some() && jid.eq_ignore_ascii_case(&self.cfg.domain)
    }

    fn login_label(&self) -> &str {
        self.cfg.directory.as_deref().unwrap_or("Identyfikator")
    }

    /// Zapytanie okna o usługę katalogu: pozycje, opis, formularz.
    pub(super) fn directory_query(&self, query: Query) {
        let jid = self.cfg.domain.clone();
        let name = format!("Katalog sieci {}", self.cfg.name);
        self.emit(match query {
            Query::DiscoItems => Event::DiscoItems {
                jid: jid.clone(),
                node: None,
                items: vec![DiscoItem {
                    jid,
                    node: None,
                    name,
                }],
            },
            Query::DiscoInfo => Event::DiscoInfo {
                jid,
                node: None,
                identities: vec![Identity {
                    category: "directory".into(),
                    kind: "user".into(),
                    name,
                }],
                features: vec![NS_SEARCH.into()],
                extended: Vec::new(),
            },
            Query::Search => Event::SearchForm {
                service: jid,
                form: Box::new(form(self.login_label())),
                legacy: false,
            },
            query => Event::QueryFailed {
                jid,
                query,
                reason: "Ta sieć nie ma tej usługi".into(),
            },
        });
    }

    /// Pusta tabela – okno kończy „Wyszukiwanie…” (komunikat idzie osobno).
    fn no_results(&self) {
        self.emit(Event::SearchResults {
            service: self.cfg.domain.clone(),
            results: Box::new(SearchResults {
                columns: Vec::new(),
                rows: Vec::new(),
            }),
        });
    }

    /// Formularz z okna → zdarzenie `directory-search`; zły formularz – komunikat.
    pub(super) fn directory_search(&mut self, answer: &[(String, Vec<String>)]) -> Option<Value> {
        match search_data(answer) {
            Ok(mut data) => {
                self.search_seq = self.search_seq.wrapping_add(1).max(1);
                self.search = self.search_seq;
                data["request"] = json!(self.search);
                Some(self.event("directory-search", data))
            }
            Err(e) => {
                self.emit(Event::Error(e));
                self.no_results();
                None
            }
        }
    }

    /// Akcja `directory-result`: `request`, `items` albo `error`.
    pub(super) fn directory_result(&mut self, args: &Value) -> Result<(), String> {
        let req = u32_arg(args, "request").ok_or("brak „request”")?;
        if req == 0 || req != self.search {
            return Err(format!("wyszukiwanie {req} nie trwa"));
        }
        self.search = 0;
        if let Some(e) = args.get("error").and_then(Value::as_str) {
            self.emit(Event::Error(format!(
                "Katalog sieci {}: {}",
                self.cfg.name,
                clean_text(e, MAX_REASON)
            )));
            self.no_results();
            return Ok(());
        }
        let r = match args.get("items").and_then(Value::as_array) {
            Some(items) => results(items, self.login_label(), |id| self.jid(id)),
            None => Err("brak „items”".into()),
        };
        match r {
            Ok(results) => {
                self.emit(Event::SearchResults {
                    service: self.cfg.domain.clone(),
                    results: Box::new(results),
                });
                Ok(())
            }
            Err(e) => {
                self.no_results();
                Err(e)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn answer(pairs: &[(&str, &str)]) -> Vec<(String, Vec<String>)> {
        pairs
            .iter()
            .map(|(k, v)| ((*k).to_owned(), vec![(*v).to_owned()]))
            .collect()
    }

    #[test]
    fn form_has_fixed_fields() {
        let f = form("Numer GG");
        let vars: Vec<_> = f.fields.iter().map(|f| f.var.as_str()).collect();
        assert_eq!(
            vars,
            [
                "id", "first", "last", "nick", "city", "birth", "gender", "active"
            ]
        );
        assert_eq!(f.fields[0].label, "Numer GG");
    }

    #[test]
    fn search_answer_is_checked() {
        let d = search_data(&answer(&[
            ("first", " Ewa "),
            ("city", "Gdańsk"),
            ("gender", "female"),
            ("active", "1"),
            ("birth", "1980 1985"),
        ]))
        .unwrap();
        assert_eq!(d["first"], "Ewa");
        assert_eq!(d["id"], Value::Null);
        assert_eq!(d["gender"], "female");
        assert_eq!(d["active"], true);
        assert_eq!(d["birth"], "1980 1985");
        // Puste kryteria, zły rok, za długie pole, zły identyfikator, zła płeć.
        for bad in [
            answer(&[("active", "1"), ("gender", "male")]),
            answer(&[("birth", "80")]),
            answer(&[("birth", "1980-1985")]),
            answer(&[("city", &"x".repeat(MAX_TEXT + 1))]),
            answer(&[("nick", "a\u{7}b")]),
            answer(&[("id", "12 34")]),
            answer(&[("first", "Ewa"), ("gender", "inna")]),
        ] {
            assert!(search_data(&bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn results_are_checked() {
        let jid = |id: &str| format!("{id}@gg");
        let r = results(
            &[
                json!({"id": "555", "nick": "Ala\u{7}", "city": "Wzdów", "status": "available"}),
                json!({"id": "777"}),
            ],
            "Numer GG",
            jid,
        )
        .unwrap();
        assert_eq!(r.columns[0], ("jid".into(), "Numer GG".into()));
        assert_eq!(r.rows[0][0], "555@gg");
        assert!(!r.rows[0][1].contains('\u{7}'));
        assert_eq!(r.rows[0][6], "Połączony");
        assert_eq!(r.rows[1][6], "");
        assert!(results(&[json!({"id": "a@b"})], "N", jid).is_err());
        assert!(results(&[json!({"id": "1", "status": "zły"})], "N", jid).is_err());
        let many: Vec<Value> = (0..=MAX_RESULTS)
            .map(|i| json!({"id": i.to_string()}))
            .collect();
        assert!(results(&many, "N", jid).is_err());
    }
}
