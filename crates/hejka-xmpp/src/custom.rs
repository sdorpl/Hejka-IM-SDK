//! Elementy XML rozszerzeń wtyczek (API 3, punkt 8 etapu 8; wzór `SendXML`, `Interpret/XML`).
//! Wtyczka nie pisze surowego XML: element podaje jako JSON (`name`, `ns`, `attrs`, `children` –
//! elementy albo tekst), a ten moduł buduje z niego element i sprawdza go (nazwy, znaki, głębokość,
//! rozmiar, przestrzeń nazw wtyczki). W drugą stronę – element z sieci zamieniany na JSON z tymi
//! samymi limitami; za duży albo za głęboki nie dociera do wtyczki.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use tokio_xmpp::minidom::rxml::{Namespace, NcName};
use tokio_xmpp::minidom::{Element, Node};

/// Największy element (szacunek rozmiaru XML w bajtach).
pub const MAX_XML_BYTES: usize = 16 * 1024;
/// Najgłębsze zagnieżdżenie elementów.
pub const MAX_XML_DEPTH: usize = 16;
/// Najwięcej elementów i tekstów w jednym elemencie wtyczki (razem z zagnieżdżonymi).
pub const MAX_XML_NODES: usize = 512;
/// Najdłuższa nazwa elementu albo atrybutu.
const MAX_XML_NAME: usize = 64;

/// Element XML wtyczki. `ns` pominięte – przestrzeń rodzica (w elemencie głównym wymagana).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct XmlElement {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ns: Option<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub attrs: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub children: Vec<XmlNode>,
}

/// Dziecko elementu: tekst albo element.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum XmlNode {
    Text(String),
    Element(XmlElement),
}

/// Nazwa elementu albo atrybutu: litera albo `_`, potem litery, cyfry, `-`, `_`, `.`; bez `:`.
fn valid_name(n: &str) -> bool {
    let mut c = n.chars();
    c.next()
        .is_some_and(|f| f.is_ascii_alphabetic() || f == '_')
        && n.len() <= MAX_XML_NAME
        && c.all(|x| x.is_ascii_alphanumeric() || matches!(x, '-' | '_' | '.'))
}

/// Tekst: bez znaków sterujących poza tabulacją i końcem wiersza.
fn valid_text(t: &str) -> bool {
    !t.chars().any(|c| {
        (c.is_control() && !matches!(c, '\t' | '\n' | '\r')) || c == '\u{fffe}' || c == '\u{ffff}'
    })
}

/// Przestrzeń dziecka – tylko kształt (zabronione są tylko w elemencie głównym).
fn valid_child_ns(ns: &str) -> bool {
    !ns.is_empty()
        && ns.len() <= hejka_core::xmpp_ns::MAX_NAMESPACE
        && ns.bytes().all(|b| b.is_ascii_graphic())
}

struct Budget {
    bytes: usize,
    nodes: usize,
}

impl Budget {
    fn take(&mut self, bytes: usize) -> Result<(), String> {
        self.nodes += 1;
        self.bytes += bytes;
        if self.nodes > MAX_XML_NODES {
            return Err(format!(
                "element XML: najwyżej {MAX_XML_NODES} elementów i tekstów"
            ));
        }
        if self.bytes > MAX_XML_BYTES {
            return Err(format!(
                "element XML: najwyżej {} KiB",
                MAX_XML_BYTES / 1024
            ));
        }
        Ok(())
    }
}

impl XmlElement {
    /// Element do wysłania: przestrzeń elementu głównego z `allowed` (przestrzenie wtyczki)
    /// i spoza rdzenia, reszta sprawdzona jak wyżej.
    pub fn build(&self, allowed: &[String]) -> Result<Element, String> {
        let ns = self.ns.as_deref().ok_or("element XML: brak „ns”")?;
        hejka_core::xmpp_ns::check_plugin_namespace(ns)?;
        if !allowed.iter().any(|a| a == ns) {
            return Err(format!(
                "element XML: przestrzeń „{ns}” spoza xmpp.namespaces wtyczki"
            ));
        }
        let mut budget = Budget { bytes: 0, nodes: 0 };
        self.build_in(ns, 1, &mut budget)
    }

    /// Sprawdza element jak [`XmlElement::build`] (bez wyniku).
    pub fn check(&self, allowed: &[String]) -> Result<(), String> {
        self.build(allowed).map(|_| ())
    }

    fn build_in(
        &self,
        parent_ns: &str,
        depth: usize,
        budget: &mut Budget,
    ) -> Result<Element, String> {
        if depth > MAX_XML_DEPTH {
            return Err(format!(
                "element XML: najwyżej {MAX_XML_DEPTH} poziomów zagnieżdżenia"
            ));
        }
        if !valid_name(&self.name) {
            return Err("element XML: zła nazwa elementu".into());
        }
        let ns = self.ns.as_deref().unwrap_or(parent_ns);
        if !valid_child_ns(ns) {
            return Err("element XML: zła przestrzeń nazw".into());
        }
        budget.take(2 * self.name.len() + ns.len() + 16)?;
        let mut el = Element::builder(&self.name, ns).build();
        for (k, v) in &self.attrs {
            if !valid_name(k) || k.starts_with("xml") {
                return Err("element XML: zła nazwa atrybutu".into());
            }
            if !valid_text(v) {
                return Err("element XML: znaki sterujące w atrybucie".into());
            }
            budget.take(k.len() + v.len() + 4)?;
            let name =
                NcName::try_from(k.as_str()).map_err(|_| "element XML: zła nazwa atrybutu")?;
            el.set_attr(Namespace::NONE, name, v.clone());
        }
        for c in &self.children {
            match c {
                XmlNode::Text(t) => {
                    if !valid_text(t) {
                        return Err("element XML: znaki sterujące w tekście".into());
                    }
                    budget.take(t.len())?;
                    el.append_text_node(t.clone());
                }
                XmlNode::Element(e) => {
                    el.append_child(e.build_in(ns, depth + 1, budget)?);
                }
            }
        }
        Ok(el)
    }

    /// Element z sieci dla wtyczki; za duży, za głęboki albo z niedozwolonymi nazwami – `None`.
    /// Przestrzeń podana zawsze w elemencie głównym, w dzieciach – tylko inna niż rodzica.
    pub fn from_element(el: &Element) -> Option<XmlElement> {
        let mut budget = Budget { bytes: 0, nodes: 0 };
        Self::from_in(el, None, 1, &mut budget)
    }

    fn from_in(
        el: &Element,
        parent_ns: Option<&str>,
        depth: usize,
        budget: &mut Budget,
    ) -> Option<XmlElement> {
        let ns = el.ns();
        if depth > MAX_XML_DEPTH || !valid_name(el.name()) || !valid_child_ns(&ns) {
            return None;
        }
        budget.take(2 * el.name().len() + ns.len() + 16).ok()?;
        let mut attrs = BTreeMap::new();
        for ((a_ns, name), value) in el.attrs().iter() {
            // Atrybuty z przestrzenią (np. xml:lang) – pomijane.
            if *a_ns != Namespace::NONE || !valid_name(name.as_str()) {
                continue;
            }
            budget.take(name.len() + value.len() + 4).ok()?;
            attrs.insert(name.to_string(), value.clone());
        }
        let mut children = Vec::new();
        for n in el.nodes() {
            match n {
                Node::Text(t) => {
                    budget.take(t.len()).ok()?;
                    if valid_text(t) {
                        children.push(XmlNode::Text(t.clone()));
                    }
                }
                Node::Element(e) => children.push(XmlNode::Element(Self::from_in(
                    e,
                    Some(&ns),
                    depth + 1,
                    budget,
                )?)),
            }
        }
        Some(XmlElement {
            name: el.name().to_owned(),
            ns: (parent_ns != Some(ns.as_str())).then(|| ns.clone()),
            attrs,
            children,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(json: &str) -> XmlElement {
        serde_json::from_str(json).unwrap()
    }

    #[test]
    fn plugin_element_round_trip() {
        let ns = vec!["urn:example:gra:1".to_owned()];
        let e = parse(
            r#"{"name":"ruch","ns":"urn:example:gra:1","attrs":{"pole":"e4"},
                "children":["Hej <b>",{"name":"x","ns":"jabber:x:data","attrs":{"type":"result"}},
                            {"name":"czas","children":["12"]}]}"#,
        );
        let el = e.build(&ns).unwrap();
        assert_eq!(el.attr("pole"), Some("e4"));
        assert_eq!(
            el.get_child("czas", "urn:example:gra:1").unwrap().text(),
            "12"
        );
        assert!(el.get_child("x", "jabber:x:data").is_some());
        let xml = String::from(&el);
        assert!(xml.contains("Hej &lt;b&gt;"), "{xml}");
        assert_eq!(XmlElement::from_element(&el), Some(e));
    }

    #[test]
    fn plugin_elements_are_checked() {
        let ns = vec![
            "urn:example:gra:1".to_owned(),
            "jabber:iq:roster".to_owned(),
        ];
        let err = |j: &str| parse(j).build(&ns).unwrap_err();
        assert!(err(r#"{"name":"q"}"#).contains("ns"));
        assert!(err(r#"{"name":"q","ns":"urn:example:inna"}"#).contains("spoza"));
        // Przestrzeń rdzenia – nawet podana w xmpp.namespaces.
        assert!(err(r#"{"name":"query","ns":"jabber:iq:roster"}"#).contains("programu"));
        assert!(err(r#"{"name":"a:b","ns":"urn:example:gra:1"}"#).contains("nazwa"));
        assert!(
            err(r#"{"name":"q","ns":"urn:example:gra:1","attrs":{"xmlns":"x"}}"#)
                .contains("atrybutu")
        );
        assert!(
            err(r#"{"name":"q","ns":"urn:example:gra:1","attrs":{"a":"\u0007"}}"#)
                .contains("sterujące")
        );
        assert!(
            err(r#"{"name":"q","ns":"urn:example:gra:1","children":["a\u0000"]}"#)
                .contains("sterujące")
        );
        assert!(serde_json::from_str::<XmlElement>(r#"{"name":"q","id":"1"}"#).is_err());
        // Głębokość i rozmiar.
        let mut deep = XmlElement {
            name: "a".into(),
            ns: Some(ns[0].clone()),
            attrs: BTreeMap::new(),
            children: vec![],
        };
        for _ in 0..MAX_XML_DEPTH {
            deep = XmlElement {
                name: "a".into(),
                ns: Some(ns[0].clone()),
                attrs: BTreeMap::new(),
                children: vec![XmlNode::Element(deep)],
            };
        }
        assert!(deep.build(&ns).unwrap_err().contains("poziomów"));
        let big = XmlElement {
            name: "a".into(),
            ns: Some(ns[0].clone()),
            attrs: BTreeMap::new(),
            children: vec![XmlNode::Text("x".repeat(MAX_XML_BYTES))],
        };
        assert!(big.build(&ns).unwrap_err().contains("KiB"));
        assert!(
            XmlElement::from_element(
                &Element::builder("a", "urn:x")
                    .append("x".repeat(MAX_XML_BYTES))
                    .build()
            )
            .is_none()
        );
    }
}
