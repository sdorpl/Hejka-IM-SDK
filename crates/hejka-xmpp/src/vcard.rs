//! Wizytówka `vcard-temp` (XEP-0054) ↔ [`VCard`]. Odczyt bierze tylko znane pola i oczyszcza
//! je; zapis własnej wizytówki zachowuje elementy, których program nie zna (np. zdjęcie).

use hejka_core::vcard::{Address, VCard};
use tokio_xmpp::minidom::Element;

pub(crate) const NS: &str = "vcard-temp";

fn text(el: &Element, name: &str) -> String {
    el.get_child(name, NS)
        .map(Element::text)
        .unwrap_or_default()
}

fn has(el: &Element, name: &str) -> bool {
    el.get_child(name, NS).is_some()
}

/// Wizytówka z elementu `<vCard xmlns='vcard-temp'>`.
pub(crate) fn from_element(el: &Element) -> VCard {
    let mut v = VCard {
        full_name: text(el, "FN"),
        nickname: text(el, "NICKNAME"),
        url: text(el, "URL"),
        role: text(el, "ROLE"),
        birthday: text(el, "BDAY"),
        title: text(el, "TITLE"),
        description: text(el, "DESC"),
        ..Default::default()
    };
    if let Some(n) = el.get_child("N", NS) {
        v.given = text(n, "GIVEN");
        v.middle = text(n, "MIDDLE");
        v.family = text(n, "FAMILY");
    }
    if let Some(org) = el.get_child("ORG", NS) {
        v.org_name = text(org, "ORGNAME");
        v.org_unit = text(org, "ORGUNIT");
    }
    for child in el.children().filter(|c| c.ns() == NS) {
        match child.name() {
            "EMAIL" => {
                let addr = text(child, "USERID");
                if !addr.is_empty() {
                    v.emails.push(addr);
                }
            }
            "TEL" => {
                let number = text(child, "NUMBER");
                let target = if has(child, "CELL") {
                    &mut v.cell_phone
                } else {
                    let addr = if has(child, "WORK") {
                        &mut v.work
                    } else {
                        &mut v.home
                    };
                    if has(child, "FAX") {
                        &mut addr.fax
                    } else {
                        &mut addr.phone
                    }
                };
                if target.is_empty() {
                    *target = number;
                }
            }
            "ADR" => {
                let addr = if has(child, "WORK") {
                    &mut v.work
                } else {
                    &mut v.home
                };
                if addr.street.is_empty() && addr.locality.is_empty() {
                    addr.street = text(child, "STREET");
                    addr.extra = text(child, "EXTADD");
                    addr.locality = text(child, "LOCALITY");
                    addr.region = text(child, "REGION");
                    addr.postcode = text(child, "PCODE");
                    addr.country = text(child, "CTRY");
                }
            }
            _ => {}
        }
    }
    v.clean();
    v
}

fn leaf(name: &str, value: &str) -> Element {
    Element::builder(name, NS).append(value).build()
}

fn push(el: &mut Element, name: &str, value: &str) {
    if !value.is_empty() {
        el.append_child(leaf(name, value));
    }
}

fn tel(kind: &[&str], number: &str) -> Element {
    let mut t = Element::builder("TEL", NS).build();
    for k in kind {
        t.append_child(Element::builder(*k, NS).build());
    }
    t.append_child(leaf("NUMBER", number));
    t
}

fn address(el: &mut Element, kind: &str, a: &Address) {
    let parts = [
        ("STREET", &a.street),
        ("EXTADD", &a.extra),
        ("LOCALITY", &a.locality),
        ("REGION", &a.region),
        ("PCODE", &a.postcode),
        ("CTRY", &a.country),
    ];
    if parts.iter().any(|(_, v)| !v.is_empty()) {
        let mut adr = Element::builder("ADR", NS).build();
        adr.append_child(Element::builder(kind, NS).build());
        for (name, value) in parts {
            push(&mut adr, name, value);
        }
        el.append_child(adr);
    }
    if !a.phone.is_empty() {
        el.append_child(tel(&[kind, "VOICE"], &a.phone));
    }
    if !a.fax.is_empty() {
        el.append_child(tel(&[kind, "FAX"], &a.fax));
    }
}

/// Elementy, które zapis zastępuje własnymi (pozostałe z poprzedniej wizytówki zostają).
const KNOWN: &[&str] = &[
    "FN", "NICKNAME", "N", "URL", "ROLE", "BDAY", "TITLE", "DESC", "ORG", "EMAIL", "TEL", "ADR",
];

/// Element do wysłania: pola z `v`, a z `previous` – elementy, których program nie zna.
pub(crate) fn to_element(v: &VCard, previous: Option<&Element>) -> Element {
    let mut el = Element::builder("vCard", NS).build();
    push(&mut el, "FN", &v.full_name);
    push(&mut el, "NICKNAME", &v.nickname);
    if !(v.given.is_empty() && v.middle.is_empty() && v.family.is_empty()) {
        let mut n = Element::builder("N", NS).build();
        push(&mut n, "FAMILY", &v.family);
        push(&mut n, "GIVEN", &v.given);
        push(&mut n, "MIDDLE", &v.middle);
        el.append_child(n);
    }
    push(&mut el, "URL", &v.url);
    push(&mut el, "BDAY", &v.birthday);
    push(&mut el, "ROLE", &v.role);
    push(&mut el, "TITLE", &v.title);
    if !(v.org_name.is_empty() && v.org_unit.is_empty()) {
        let mut org = Element::builder("ORG", NS).build();
        push(&mut org, "ORGNAME", &v.org_name);
        push(&mut org, "ORGUNIT", &v.org_unit);
        el.append_child(org);
    }
    if !v.cell_phone.is_empty() {
        el.append_child(tel(&["CELL", "VOICE"], &v.cell_phone));
    }
    for e in &v.emails {
        let mut m = Element::builder("EMAIL", NS).build();
        m.append_child(Element::builder("INTERNET", NS).build());
        m.append_child(leaf("USERID", e));
        el.append_child(m);
    }
    address(&mut el, "HOME", &v.home);
    address(&mut el, "WORK", &v.work);
    push(&mut el, "DESC", &v.description);
    if let Some(prev) = previous {
        for child in prev.children() {
            if !(child.ns() == NS && KNOWN.contains(&child.name())) {
                el.append_child(child.clone());
            }
        }
    }
    el
}

/// Zdjęcie z wizytówki (`PHOTO/BINVAL`, Base64) – surowe bajty, jeśli to obrazek w limicie
/// awatara (rodzaj po treści, nie po `TYPE`); `PHOTO/EXTVAL` (adres) pomijamy.
pub(crate) fn photo(el: &Element) -> Option<Vec<u8>> {
    use base64::Engine;
    let bin = el.get_child("PHOTO", NS)?.get_child("BINVAL", NS)?;
    let text = bin.text();
    if text.len() > hejka_core::media::MAX_AVATAR * 2 {
        return None;
    }
    let clean: String = text.chars().filter(|c| !c.is_whitespace()).collect();
    let data = base64::engine::general_purpose::STANDARD
        .decode(clean)
        .ok()?;
    hejka_core::media::check_avatar(&data).map(|_| data)
}

/// Własna wizytówka z nowym zdjęciem (`None` – bez zdjęcia); pozostałe elementy bez zmian.
pub(crate) fn with_photo(previous: Option<&Element>, photo: Option<(&str, &[u8])>) -> Element {
    use base64::Engine;
    let mut el = Element::builder("vCard", NS).build();
    if let Some(prev) = previous {
        for child in prev.children() {
            if !(child.ns() == NS && child.name() == "PHOTO") {
                el.append_child(child.clone());
            }
        }
    }
    if let Some((mime, data)) = photo {
        let mut p = Element::builder("PHOTO", NS).build();
        p.append_child(leaf("TYPE", mime));
        p.append_child(leaf(
            "BINVAL",
            &base64::engine::general_purpose::STANDARD.encode(data),
        ));
        el.append_child(p);
    }
    el
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip_keeps_fields_and_unknown_elements() {
        let mut v = VCard {
            full_name: "Ola Nowak".into(),
            nickname: "Ola".into(),
            given: "Aleksandra".into(),
            family: "Nowak".into(),
            cell_phone: "+48 600 000 000".into(),
            emails: vec!["ola@x.pl".into(), "praca@y.pl".into()],
            birthday: "1990-01-02".into(),
            description: "linia 1\nlinia 2".into(),
            org_name: "Firma".into(),
            title: "Szefowa".into(),
            ..Default::default()
        };
        v.home.locality = "Kraków".into();
        v.home.phone = "12 000".into();
        v.work.fax = "22 111".into();
        let prev: Element =
            "<vCard xmlns='vcard-temp'><PHOTO><TYPE>image/png</TYPE><BINVAL>AA==</BINVAL></PHOTO>\
            <FN>stare</FN></vCard>"
                .parse()
                .unwrap();
        let el = to_element(&v, Some(&prev));
        assert!(el.get_child("PHOTO", NS).is_some());
        assert_eq!(el.children().filter(|c| c.name() == "FN").count(), 1);
        assert_eq!(from_element(&el), v);
    }

    #[test]
    fn foreign_vcard_is_cleaned() {
        let el: Element = format!(
            "<vCard xmlns='vcard-temp'><NICKNAME>a&#x9;b{}</NICKNAME><EMAIL><USERID>x@y</USERID></EMAIL>\
             <TEL><WORK/><NUMBER>1</NUMBER></TEL><TEL><WORK/><NUMBER>2</NUMBER></TEL><FOO>?</FOO></vCard>",
            "z".repeat(5000)
        )
        .parse()
        .unwrap();
        let v = from_element(&el);
        assert!(v.nickname.starts_with("a b"));
        assert_eq!(v.nickname.chars().count(), hejka_core::vcard::MAX_FIELD);
        assert_eq!(v.emails, ["x@y"]);
        assert_eq!(v.work.phone, "1");
    }
}
