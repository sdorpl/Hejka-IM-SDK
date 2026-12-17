//! Kontakty i obecność – model niezależny od protokołu. Dane pochodzą z sieci, więc
//! konstruktory przycinają długości i usuwają znaki sterujące.

use serde::{Deserialize, Serialize};

/// Najdłuższy opis (status) w znakach.
pub const MAX_STATUS: usize = 1024;
/// Najdłuższa nazwa kontaktu albo grupy w znakach.
pub const MAX_NAME: usize = 256;
/// Najwięcej grup jednego kontaktu.
pub const MAX_GROUPS: usize = 32;
/// Najwięcej kontaktów na liście jednego konta.
pub const MAX_CONTACTS: usize = 10_000;
/// Najdłuższa treść wiadomości w bajtach (dłuższa jest przycinana).
pub const MAX_MESSAGE: usize = 64 * 1024;

/// Dostępność (stan) – własna lub kontaktu.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Availability {
    Available,
    Chatty,
    Away,
    ExtendedAway,
    Busy,
    /// Niewidoczny – połączony, ale kontakty widzą nas jako rozłączonych. Tylko własny stan i tylko
    /// w sieciach z wtyczek, które go mają (`protocol.invisible`, API 2); XMPP nie ma go bez list
    /// prywatności (zob. `docs/PLAN.md`, etap 1).
    Invisible,
    #[default]
    Unavailable,
}

/// Stan rozmowy rozmówcy (XEP-0085): pisze, przerwał pisanie…
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChatState {
    Active,
    Composing,
    Paused,
    Inactive,
    Gone,
}

/// Subskrypcja obecności między kontem a kontaktem.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Subscription {
    #[default]
    None,
    /// Widzimy stan kontaktu.
    To,
    /// Kontakt widzi nasz stan.
    From,
    Both,
}

/// Wpis listy kontaktów.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Contact {
    /// Adres bez zasobu, sprawdzony przez warstwę protokołu.
    pub jid: String,
    pub name: Option<String>,
    pub groups: Vec<String>,
    pub subscription: Subscription,
    /// Wysłaliśmy prośbę o autoryzację, czeka na odpowiedź.
    pub pending_out: bool,
}

impl Contact {
    /// Tworzy wpis, porządkując nazwę i grupy z sieci (przycięcie, bez znaków sterujących,
    /// bez pustych i powtórzonych grup, najwyżej [`MAX_GROUPS`]).
    pub fn new(
        jid: String,
        name: Option<&str>,
        groups: impl IntoIterator<Item = String>,
        subscription: Subscription,
        pending_out: bool,
    ) -> Self {
        let mut clean_groups: Vec<String> = Vec::new();
        for g in groups {
            let g = clean_text(&g, MAX_NAME);
            if !g.is_empty() && !clean_groups.contains(&g) && clean_groups.len() < MAX_GROUPS {
                clean_groups.push(g);
            }
        }
        Self {
            jid,
            name: name
                .map(|n| clean_text(n, MAX_NAME))
                .filter(|n| !n.is_empty()),
            groups: clean_groups,
            subscription,
            pending_out,
        }
    }
}

/// Jednowierszowy tekst z sieci: bez znaków sterujących, przycięty do `max` znaków.
pub fn clean_text(s: &str, max: usize) -> String {
    s.chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .take(max)
        .collect::<String>()
        .trim()
        .to_owned()
}

/// Opis (status) z sieci: zostawia znaki nowego wiersza, usuwa pozostałe sterujące.
pub fn clean_status(s: &str) -> String {
    s.chars()
        .filter(|c| *c == '\n' || !c.is_control())
        .take(MAX_STATUS)
        .collect::<String>()
        .trim()
        .to_owned()
}

/// Treść wiadomości: usuwa znaki sterujące poza `\n` i `\t`, przycina do [`MAX_MESSAGE`] bajtów
/// na granicy znaku. Zwraca też, czy przycięto.
pub fn clean_message(s: &str) -> (String, bool) {
    let mut out = String::with_capacity(s.len().min(MAX_MESSAGE));
    for c in s.chars() {
        if c.is_control() && c != '\n' && c != '\t' {
            continue;
        }
        if out.len() + c.len_utf8() > MAX_MESSAGE {
            return (out, true);
        }
        out.push(c);
    }
    (out, false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn contact_is_cleaned() {
        let c = Contact::new(
            "jan@example.org".into(),
            Some("  Jan\u{7}  "),
            [
                "Praca".to_string(),
                "".into(),
                "Praca".into(),
                "x".repeat(MAX_NAME + 5),
            ],
            Subscription::Both,
            false,
        );
        assert_eq!(c.name.as_deref(), Some("Jan"));
        assert_eq!(c.groups.len(), 2);
        assert_eq!(c.groups[1].chars().count(), MAX_NAME);
        let many = (0..100).map(|i| format!("g{i}"));
        let c = Contact::new("a@b.c".into(), Some(" "), many, Subscription::None, true);
        assert_eq!(c.groups.len(), MAX_GROUPS);
        assert_eq!(c.name, None);
    }

    #[test]
    fn text_cleaning() {
        assert_eq!(clean_status("Na\nkawie\u{1b}[31m"), "Na\nkawie[31m");
        assert_eq!(
            clean_status(&"ą".repeat(MAX_STATUS + 10)).chars().count(),
            MAX_STATUS
        );
        let (m, cut) = clean_message("a\u{0}b\tc\nd");
        assert_eq!((m.as_str(), cut), ("ab\tc\nd", false));
        let (m, cut) = clean_message(&"ż".repeat(MAX_MESSAGE));
        assert!(cut && m.len() <= MAX_MESSAGE && m.is_char_boundary(m.len()));
    }

    #[test]
    fn availability_names() {
        assert_eq!(
            serde_json::to_string(&Availability::ExtendedAway).unwrap(),
            "\"extended_away\""
        );
    }
}
