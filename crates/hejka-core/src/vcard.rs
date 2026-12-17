//! Wizytówka kontaktu albo własna (vCard). Pola jak w oknie wizytówki wzoru; wszystkie są
//! tekstem z sieci, więc [`VCard::clean`] przycina je i usuwa znaki sterujące. Awatar – osobno
//! (etap 6).

use serde::{Deserialize, Serialize};

use crate::contact::clean_text;

/// Najdłuższe pole wizytówki.
pub const MAX_FIELD: usize = 1024;
/// Najdłuższy opis (pole wielowierszowe).
pub const MAX_DESCRIPTION: usize = 8192;
/// Najwięcej adresów e-mail.
pub const MAX_EMAILS: usize = 8;

/// Adres (dom albo praca).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Address {
    pub street: String,
    pub extra: String,
    pub locality: String,
    pub region: String,
    pub postcode: String,
    pub country: String,
    pub phone: String,
    pub fax: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct VCard {
    pub full_name: String,
    pub nickname: String,
    pub given: String,
    pub middle: String,
    pub family: String,
    pub cell_phone: String,
    pub url: String,
    /// Zawód.
    pub role: String,
    /// Data urodzenia `RRRR-MM-DD` (albo tekst, jaki przysłał serwer).
    pub birthday: String,
    pub emails: Vec<String>,
    pub description: String,
    pub home: Address,
    pub work: Address,
    pub org_name: String,
    pub org_unit: String,
    pub title: String,
}

fn field(s: &mut String) {
    *s = clean_text(s, MAX_FIELD);
}

impl Address {
    fn clean(&mut self) {
        for f in [
            &mut self.street,
            &mut self.extra,
            &mut self.locality,
            &mut self.region,
            &mut self.postcode,
            &mut self.country,
            &mut self.phone,
            &mut self.fax,
        ] {
            field(f);
        }
    }

    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }
}

impl VCard {
    /// Przycina pola do limitów i usuwa znaki sterujące (opis zachowuje nowe wiersze).
    pub fn clean(&mut self) {
        for f in [
            &mut self.full_name,
            &mut self.nickname,
            &mut self.given,
            &mut self.middle,
            &mut self.family,
            &mut self.cell_phone,
            &mut self.url,
            &mut self.role,
            &mut self.birthday,
            &mut self.org_name,
            &mut self.org_unit,
            &mut self.title,
        ] {
            field(f);
        }
        self.description = self
            .description
            .chars()
            .filter(|c| *c == '\n' || !c.is_control())
            .take(MAX_DESCRIPTION)
            .collect::<String>()
            .trim()
            .to_owned();
        let mut emails = Vec::new();
        for e in self.emails.drain(..) {
            let e = clean_text(&e, MAX_FIELD);
            if !e.is_empty() && !emails.contains(&e) && emails.len() < MAX_EMAILS {
                emails.push(e);
            }
        }
        self.emails = emails;
        self.home.clean();
        self.work.clean();
    }

    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clean_limits_fields() {
        let mut v = VCard {
            nickname: format!("Ola\u{7}{}", "x".repeat(2000)),
            description: "linia 1\nlinia 2\u{0}".into(),
            emails: vec![" a@x.pl ".into(), "a@x.pl".into(), String::new()],
            ..Default::default()
        };
        v.emails.extend((0..20).map(|i| format!("{i}@x.pl")));
        v.home.locality = "Kraków\r".into();
        v.clean();
        assert!(v.nickname.starts_with("Ola "));
        assert_eq!(v.nickname.chars().count(), MAX_FIELD);
        assert_eq!(v.description, "linia 1\nlinia 2");
        assert_eq!(v.emails[0], "a@x.pl");
        assert_eq!(v.emails.len(), MAX_EMAILS);
        assert_eq!(v.home.locality, "Kraków");
        assert!(VCard::default().is_empty());
    }

    #[test]
    fn unknown_fields_from_window_are_rejected() {
        assert!(serde_json::from_str::<VCard>(r#"{"nickname":"a","photo":"x"}"#).is_err());
        assert!(serde_json::from_str::<VCard>(r#"{"nickname":"a"}"#).is_ok());
    }
}
