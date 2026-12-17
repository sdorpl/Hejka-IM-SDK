//! Import i eksport listy kontaktów (okno „Import / Eksport kontaktów”): własny plik JSON
//! (`hejka-contacts`, wersja 1) i CSV (`jid,nazwa,grupy`, grupy rozdzielone `;`). Plik przychodzi
//! z zewnątrz – limity rozmiaru i liczby kontaktów, adresy sprawdzane, nazwy i grupy oczyszczane.

use serde::{Deserialize, Serialize};

use crate::contact::{Contact, MAX_CONTACTS, MAX_GROUPS, MAX_NAME, Subscription, clean_text};
use crate::jid::normalize_bare;

/// Największy przyjmowany plik z kontaktami.
pub const MAX_FILE: usize = 4 * 1024 * 1024;
/// Nazwa formatu w pliku JSON.
pub const FORMAT: &str = "hejka-contacts";

/// Kontakt w pliku.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    pub jid: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub groups: Vec<String>,
}

#[derive(Serialize, Deserialize)]
struct File {
    format: String,
    version: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    account: Option<String>,
    contacts: Vec<Entry>,
}

/// Wynik odczytu: poprawne kontakty i liczba pominiętych (błędny adres, powtórzenie, ponad limit).
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Parsed {
    pub entries: Vec<Entry>,
    pub skipped: usize,
}

/// Błąd pliku – tekst do pokazania użytkownikowi.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileError(pub String);

impl std::fmt::Display for FileError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for FileError {}

/// Oczyszcza kontakt; `None` – błędny adres.
fn clean(e: Entry) -> Option<Entry> {
    let jid = normalize_bare(e.jid.trim()).ok()?.to_lowercase();
    if !jid.contains('@') {
        return None;
    }
    let name = e
        .name
        .map(|n| clean_text(&n, MAX_NAME))
        .filter(|n| !n.is_empty());
    let mut groups: Vec<String> = Vec::new();
    for g in e.groups {
        let g = clean_text(&g, MAX_NAME);
        if !g.is_empty() && !groups.contains(&g) && groups.len() < MAX_GROUPS {
            groups.push(g);
        }
    }
    Some(Entry { jid, name, groups })
}

fn collect(list: impl IntoIterator<Item = Entry>) -> Parsed {
    let mut out = Parsed::default();
    for e in list {
        match clean(e) {
            Some(e)
                if out.entries.len() < MAX_CONTACTS
                    && !out.entries.iter().any(|x| x.jid == e.jid) =>
            {
                out.entries.push(e)
            }
            _ => out.skipped += 1,
        }
    }
    out
}

fn check_size(bytes: &[u8]) -> Result<&str, FileError> {
    if bytes.len() > MAX_FILE {
        return Err(FileError(format!(
            "Plik jest za duży (najwięcej {} MiB)",
            MAX_FILE / 1024 / 1024
        )));
    }
    let text =
        std::str::from_utf8(bytes).map_err(|_| FileError("Plik nie jest tekstem UTF-8".into()))?;
    Ok(text.strip_prefix('\u{feff}').unwrap_or(text))
}

/// Plik JSON programu.
pub fn from_json(bytes: &[u8]) -> Result<Parsed, FileError> {
    let text = check_size(bytes)?;
    let file: File = serde_json::from_str(text)
        .map_err(|e| FileError(format!("To nie jest plik kontaktów Hejka IM: {e}")))?;
    if file.format != FORMAT {
        return Err(FileError("To nie jest plik kontaktów Hejka IM".into()));
    }
    if file.version != 1 {
        return Err(FileError(format!(
            "Nieznana wersja pliku kontaktów: {}",
            file.version
        )));
    }
    Ok(collect(file.contacts))
}

/// Plik JSON programu z listy kontaktów konta.
pub fn to_json(account: &str, entries: &[Entry]) -> String {
    let file = File {
        format: FORMAT.into(),
        version: 1,
        account: Some(account.to_owned()),
        contacts: entries.to_vec(),
    };
    serde_json::to_string_pretty(&file).unwrap_or_default()
}

/// Wiersze CSV (RFC 4180: pola w cudzysłowach, `""` w środku, nowe wiersze w polach).
fn csv_records(text: &str) -> Vec<Vec<String>> {
    let mut records = Vec::new();
    let mut record = Vec::new();
    let mut field = String::new();
    let mut quoted = false;
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match (quoted, c) {
            (true, '"') if chars.peek() == Some(&'"') => {
                field.push('"');
                chars.next();
            }
            (true, '"') => quoted = false,
            (true, c) => field.push(c),
            (false, '"') if field.is_empty() => quoted = true,
            (false, ',') => record.push(std::mem::take(&mut field)),
            (false, '\n') => {
                record.push(std::mem::take(&mut field));
                records.push(std::mem::take(&mut record));
            }
            (false, '\r') => {}
            (false, c) => field.push(c),
        }
        if records.len() > MAX_CONTACTS * 2 {
            break;
        }
    }
    if !field.is_empty() || !record.is_empty() {
        record.push(field);
        records.push(record);
    }
    records
}

/// Plik CSV: kolumny `jid,nazwa,grupy` (grupy rozdzielone `;`); pierwszy wiersz może być nagłówkiem.
pub fn from_csv(bytes: &[u8]) -> Result<Parsed, FileError> {
    let text = check_size(bytes)?;
    let mut rows = csv_records(text).into_iter().peekable();
    let header = rows.peek().is_some_and(|r| {
        r.first().is_some_and(|f| {
            ["jid", "adres", "identyfikator"].contains(&f.trim().to_lowercase().as_str())
        })
    });
    if header {
        rows.next();
    }
    let entries = rows
        .filter(|r| r.iter().any(|f| !f.trim().is_empty()))
        .map(|r| Entry {
            jid: r.first().cloned().unwrap_or_default(),
            name: r.get(1).cloned(),
            groups: r
                .get(2)
                .map(|g| g.split(';').map(str::to_owned).collect())
                .unwrap_or_default(),
        });
    Ok(collect(entries))
}

fn csv_field(s: &str) -> String {
    if s.contains([',', '"', '\n', '\r', ';']) || s.starts_with([' ', '=', '+', '-', '@']) {
        // Cudzysłów, a na początku `'` przed znakami formuł arkuszy (wstrzykiwanie formuł).
        let s = if s.starts_with(['=', '+', '-', '@']) {
            format!("'{s}")
        } else {
            s.to_owned()
        };
        format!("\"{}\"", s.replace('"', "\"\""))
    } else {
        s.to_owned()
    }
}

/// Plik CSV z nagłówkiem `jid,nazwa,grupy`.
pub fn to_csv(entries: &[Entry]) -> String {
    let mut out = String::from("jid,nazwa,grupy\r\n");
    for e in entries {
        out.push_str(&format!(
            "{},{},{}\r\n",
            csv_field(&e.jid),
            csv_field(e.name.as_deref().unwrap_or("")),
            csv_field(&e.groups.join(";"))
        ));
    }
    out
}

// ---------------------------------------------------------------- plan zadań

/// Zmiana listy kontaktów na serwerze (pozycja „Listy zadań”).
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Op {
    /// Nowy kontakt (z prośbą o autoryzację).
    Add(Entry),
    /// Znany kontakt: nazwa i grupy po uzupełnieniu.
    Update(Entry),
    Remove {
        jid: String,
    },
    /// Ponowna prośba o autoryzację.
    Subscribe {
        jid: String,
    },
}

/// Pozycja planu: opis i zmiana (`None` – pominięta, opis mówi dlaczego).
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Task {
    pub text: String,
    pub op: Option<Op>,
}

fn label(e: &Entry) -> String {
    match &e.name {
        Some(n) => format!("{n} ({})", e.jid),
        None => e.jid.clone(),
    }
}

/// Import do konta: nowi – dodać, znani – uzupełnić (dopisane grupy, nazwa, gdy jej nie było),
/// bez zmian – pominąć. `own` – adres konta (siebie nie dodajemy).
pub fn plan_import(existing: &[Contact], entries: &[Entry], own: &str) -> Vec<Task> {
    entries
        .iter()
        .map(|e| {
            if e.jid == own {
                return Task {
                    text: format!("{} – własne konto, pominięty", e.jid),
                    op: None,
                };
            }
            let Some(c) = existing.iter().find(|c| c.jid == e.jid) else {
                let groups = if e.groups.is_empty() {
                    String::new()
                } else {
                    format!(" do grup: {}", e.groups.join(", "))
                };
                return Task {
                    text: format!("Dodaj {}{groups}", label(e)),
                    op: Some(Op::Add(e.clone())),
                };
            };
            let mut groups = c.groups.clone();
            for g in &e.groups {
                if !groups.contains(g) && groups.len() < MAX_GROUPS {
                    groups.push(g.clone());
                }
            }
            let name = c.name.clone().or_else(|| e.name.clone());
            if groups == c.groups && name == c.name {
                return Task {
                    text: format!("{} – już na liście, bez zmian", label(e)),
                    op: None,
                };
            }
            let merged = Entry {
                jid: e.jid.clone(),
                name,
                groups,
            };
            Task {
                text: format!(
                    "Uzupełnij {} (grupy: {})",
                    label(&merged),
                    merged.groups.join(", ")
                ),
                op: Some(Op::Update(merged)),
            }
        })
        .collect()
}

/// Porządki („Inne”): rodzaj działania na liście konta.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Cleanup {
    /// Usuń kontakty bez autoryzacji w żadną stronę (i bez czekającej prośby).
    RemoveUnauthorized,
    /// Poproś ponownie o autoryzację kontakty, których stanu nie widzimy.
    RequestAuthorization,
}

pub fn plan_cleanup(existing: &[Contact], what: Cleanup) -> Vec<Task> {
    existing
        .iter()
        .filter_map(|c| {
            let e = Entry {
                jid: c.jid.clone(),
                name: c.name.clone(),
                groups: Vec::new(),
            };
            match what {
                Cleanup::RemoveUnauthorized
                    if c.subscription == Subscription::None && !c.pending_out =>
                {
                    Some(Task {
                        text: format!("Usuń {} – brak autoryzacji", label(&e)),
                        op: Some(Op::Remove { jid: c.jid.clone() }),
                    })
                }
                Cleanup::RequestAuthorization
                    if matches!(c.subscription, Subscription::None | Subscription::From) =>
                {
                    Some(Task {
                        text: format!("Poproś o autoryzację {}", label(&e)),
                        op: Some(Op::Subscribe { jid: c.jid.clone() }),
                    })
                }
                _ => None,
            }
        })
        .collect()
}

/// Kontakty konta do pliku.
pub fn entries_of(contacts: &[Contact]) -> Vec<Entry> {
    contacts
        .iter()
        .map(|c| Entry {
            jid: c.jid.clone(),
            name: c.name.clone(),
            groups: c.groups.clone(),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(jid: &str, name: Option<&str>, groups: &[&str]) -> Entry {
        Entry {
            jid: jid.into(),
            name: name.map(str::to_owned),
            groups: groups.iter().map(|g| (*g).to_owned()).collect(),
        }
    }

    fn contact(jid: &str, name: Option<&str>, groups: &[&str], sub: Subscription) -> Contact {
        Contact::new(
            jid.into(),
            name,
            groups.iter().map(|g| (*g).to_owned()),
            sub,
            false,
        )
    }

    #[test]
    fn import_and_cleanup_plans() {
        let existing = vec![
            contact(
                "ola@hejka.test",
                Some("Ola"),
                &["Znajomi"],
                Subscription::Both,
            ),
            contact("ewa@hejka.test", None, &[], Subscription::None),
            contact("adam@hejka.test", None, &["Praca"], Subscription::From),
        ];
        let plan = plan_import(
            &existing,
            &[
                entry("ola@hejka.test", Some("Inna"), &["Znajomi"]),
                entry("ewa@hejka.test", Some("Ewa"), &["Rodzina"]),
                entry("nowy@hejka.test", None, &["Praca"]),
                entry("ja@hejka.test", None, &[]),
            ],
            "ja@hejka.test",
        );
        assert_eq!(plan[0].op, None, "bez zmian – nazwa z listy wygrywa");
        assert_eq!(
            plan[1].op,
            Some(Op::Update(entry(
                "ewa@hejka.test",
                Some("Ewa"),
                &["Rodzina"]
            )))
        );
        assert_eq!(
            plan[2].op,
            Some(Op::Add(entry("nowy@hejka.test", None, &["Praca"])))
        );
        assert_eq!(plan[3].op, None);
        assert!(plan[2].text.contains("do grup: Praca"));

        let remove = plan_cleanup(&existing, Cleanup::RemoveUnauthorized);
        assert_eq!(remove.len(), 1);
        assert_eq!(
            remove[0].op,
            Some(Op::Remove {
                jid: "ewa@hejka.test".into()
            })
        );
        let ask = plan_cleanup(&existing, Cleanup::RequestAuthorization);
        assert_eq!(ask.len(), 2);
        assert_eq!(entries_of(&existing)[0].groups, ["Znajomi"]);
    }

    #[test]
    fn json_round_trip_and_checks() {
        let list = vec![
            entry("ola@hejka.test", Some("Ola"), &["Znajomi", "Praca"]),
            entry("jan@hejka.test", None, &[]),
        ];
        let text = to_json("ja@hejka.test", &list);
        assert_eq!(from_json(text.as_bytes()).unwrap().entries, list);
        assert!(from_json(br#"{"format":"inny","version":1,"contacts":[]}"#).is_err());
        assert!(from_json(br#"{"format":"hejka-contacts","version":2,"contacts":[]}"#).is_err());
        assert!(from_json(b"\xff").is_err());
        assert!(from_json(&vec![b' '; MAX_FILE + 1]).is_err());
        let p = from_json(
            br#"{"format":"hejka-contacts","version":1,"contacts":[
                {"jid":"Ola@Hejka.test","name":" Ola\u0007 ","groups":["A","A",""]},
                {"jid":"ola@hejka.test"},{"jid":"zly adres"},{"jid":"serwer.pl"}]}"#,
        )
        .unwrap();
        assert_eq!(
            p.entries,
            vec![entry("ola@hejka.test", Some("Ola"), &["A"])]
        );
        assert_eq!(p.skipped, 3);
    }

    #[test]
    fn csv_round_trip_quoting_and_formulas() {
        let list = vec![
            entry(
                "ola@hejka.test",
                Some("Kowalska, \"Ola\""),
                &["Znajomi", "Praca"],
            ),
            entry("jan@hejka.test", Some("=SUMA(A1)"), &[]),
        ];
        let text = to_csv(&list);
        assert!(text.contains("\"'=SUMA(A1)\""), "{text}");
        let back = from_csv(text.as_bytes()).unwrap();
        assert_eq!(back.entries[0], list[0]);
        assert_eq!(back.entries[1].name.as_deref(), Some("'=SUMA(A1)"));
        // Bez nagłówka, z pustymi wierszami i BOM.
        let p =
            from_csv("\u{feff}ola@hejka.test,Ola\n\njan@hejka.test\nzły,x\n".as_bytes()).unwrap();
        assert_eq!(p.entries.len(), 2);
        assert_eq!(p.skipped, 1);
        assert_eq!(p.entries[0].name.as_deref(), Some("Ola"));
    }
}
