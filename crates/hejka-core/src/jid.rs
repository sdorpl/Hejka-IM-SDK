//! Walidacja adresów Jabber (JID) wpisywanych przez użytkownika i czytanych z plików.
//!
//! Sprawdzenie jest celowo proste (RFC 7622 bez pełnego PRECIS): długości części, znaki
//! zabronione, brak spacji i znaków sterujących. Domena jest sprowadzana do małych liter.
//! Pełną normalizację robi warstwa XMPP przy łączeniu.

use std::fmt;

/// Największa długość jednej części JID w bajtach (RFC 7622 §3).
pub const MAX_PART: usize = 1023;

/// Błąd walidacji JID – tekst do pokazania użytkownikowi.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JidError(pub &'static str);

impl fmt::Display for JidError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.0)
    }
}

impl std::error::Error for JidError {}

/// Sprawdza adres w postaci `nazwa@domena` i zwraca go znormalizowany (domena małymi literami).
pub fn normalize_bare(jid: &str) -> Result<String, JidError> {
    let jid = jid.trim();
    if jid.is_empty() {
        return Err(JidError("Podaj identyfikator w postaci nazwa@serwer"));
    }
    if jid.contains('/') {
        return Err(JidError("Identyfikator nie może zawierać zasobu („/”)"));
    }
    let (local, domain) = jid
        .split_once('@')
        .ok_or(JidError("Identyfikator musi mieć postać nazwa@serwer"))?;
    check_local(local)?;
    let domain = normalize_domain(domain)?;
    Ok(format!("{local}@{domain}"))
}

/// Sprawdza nazwę serwera (część domenową albo ręcznie podany host) i zwraca ją małymi literami.
pub fn normalize_domain(domain: &str) -> Result<String, JidError> {
    let domain = domain.strip_suffix('.').unwrap_or(domain);
    if domain.is_empty() {
        return Err(JidError("Brak nazwy serwera"));
    }
    if domain.len() > MAX_PART {
        return Err(JidError("Nazwa serwera jest za długa"));
    }
    if domain.split('.').any(str::is_empty) {
        return Err(JidError("Nieprawidłowa nazwa serwera"));
    }
    if domain
        .chars()
        .any(|c| c.is_whitespace() || c.is_control() || "@/\\\"'<>&:".contains(c))
    {
        return Err(JidError("Nazwa serwera zawiera niedozwolone znaki"));
    }
    Ok(domain.to_lowercase())
}

fn check_local(local: &str) -> Result<(), JidError> {
    if local.is_empty() {
        return Err(JidError("Brak nazwy użytkownika przed „@”"));
    }
    if local.len() > MAX_PART {
        return Err(JidError("Nazwa użytkownika jest za długa"));
    }
    // RFC 7622 §3.3.1: tych znaków nie ma w części lokalnej.
    if local
        .chars()
        .any(|c| c.is_whitespace() || c.is_control() || "\"&'/:<>@".contains(c))
    {
        return Err(JidError("Nazwa użytkownika zawiera niedozwolone znaki"));
    }
    Ok(())
}

/// Sprawdza nazwę zasobu (np. „Hejka”).
pub fn check_resource(resource: &str) -> Result<(), JidError> {
    if resource.is_empty() {
        return Err(JidError("Podaj nazwę zasobu"));
    }
    if resource.len() > MAX_PART {
        return Err(JidError("Nazwa zasobu jest za długa"));
    }
    if resource.chars().any(char::is_control) {
        return Err(JidError("Nazwa zasobu zawiera znaki sterujące"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_and_normalizes() {
        assert_eq!(
            normalize_bare(" Jan@Example.ORG ").unwrap(),
            "Jan@example.org"
        );
        assert_eq!(normalize_bare("a@b.c.").unwrap(), "a@b.c");
        assert_eq!(normalize_bare("ąę@serwer.pl").unwrap(), "ąę@serwer.pl");
    }

    #[test]
    fn rejects_bad_input() {
        for bad in [
            "",
            "jan",
            "@serwer.pl",
            "jan@",
            "jan@@x.pl",
            "ja n@x.pl",
            "jan@x..pl",
            "jan@x.pl/zasób",
            "jan<@x.pl",
            "jan@x pl",
            "jan\u{0}@x.pl",
        ] {
            assert!(normalize_bare(bad).is_err(), "{bad:?}");
        }
        let long = format!("{}@x.pl", "a".repeat(MAX_PART + 1));
        assert!(normalize_bare(&long).is_err());
    }

    #[test]
    fn resource_rules() {
        assert!(check_resource("Hejka IM").is_ok());
        assert!(check_resource("").is_err());
        assert!(check_resource("a\nb").is_err());
    }
}
