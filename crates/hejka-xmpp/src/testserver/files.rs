//! Serwer testowy: PEP dla awatarów (XEP-0084 – ostatnia pozycja węzła, powiadomienia do kontaktów)
//! i wysyłanie plików (XEP-0363 – usługa `upload.<domena>` z małym serwerem HTTP na 127.0.0.1,
//! pliki w pamięci).

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpListener;
use tokio_xmpp::jid::{BareJid, FullJid, Jid};
use tokio_xmpp::minidom::Element;
use tokio_xmpp::minidom::rxml::xml_ncname;
use tokio_xmpp::parsers::iq::Iq;
use tokio_xmpp::parsers::stanza_error::DefinedCondition;

use super::Shared;
use super::services::{error_from, feature, identity, result};

const NS_PUBSUB: &str = "http://jabber.org/protocol/pubsub";
const NS_EVENT: &str = "http://jabber.org/protocol/pubsub#event";
const NS_UPLOAD: &str = "urn:xmpp:http:upload:0";
const NS_INFO: &str = "http://jabber.org/protocol/disco#info";
/// Największy plik przyjmowany przez usługę wysyłania serwera testowego.
pub const UPLOAD_MAX: u64 = 10 * 1024 * 1024;
/// Nagłówek, którego serwer HTTP wymaga przy `PUT` (sprawdza, że klient go przekazuje).
const AUTH: &str = "Bearer hejka-test";

/// Pliki przyjęte przez serwer HTTP (ścieżka → treść).
pub(super) type Uploads = Arc<Mutex<HashMap<String, Vec<u8>>>>;

/// Węzły PEP: (właściciel, węzeł) → (identyfikator pozycji, treść pozycji).
pub(super) type Pep = HashMap<(BareJid, String), (String, Element)>;

/// Uruchamia serwer HTTP plików; zwraca adres bazowy `http://127.0.0.1:port`.
pub(super) async fn start_http(
    uploads: Uploads,
) -> std::io::Result<(String, tokio::task::AbortHandle)> {
    let l = TcpListener::bind("127.0.0.1:0").await?;
    let base = format!("http://{}", l.local_addr()?);
    let task = tokio::spawn(async move {
        while let Ok((s, _)) = l.accept().await {
            let uploads = uploads.clone();
            tokio::spawn(async move {
                let _ = serve_http(s, uploads).await;
            });
        }
    });
    Ok((base, task.abort_handle()))
}

async fn serve_http(s: tokio::net::TcpStream, uploads: Uploads) -> std::io::Result<()> {
    let mut r = BufReader::new(s);
    let mut line = String::new();
    r.read_line(&mut line).await?;
    let mut parts = line.split_whitespace();
    let (method, path) = (
        parts.next().unwrap_or("").to_owned(),
        parts.next().unwrap_or("").to_owned(),
    );
    let (mut length, mut auth) = (0u64, false);
    loop {
        let mut h = String::new();
        if r.read_line(&mut h).await? == 0 || h.trim().is_empty() {
            break;
        }
        let (n, v) = h.split_once(':').unwrap_or((&h, ""));
        match n.trim().to_ascii_lowercase().as_str() {
            "content-length" => length = v.trim().parse().unwrap_or(0),
            "authorization" => auth = v.trim() == AUTH,
            _ => {}
        }
    }
    let reply = match method.as_str() {
        "PUT" if !auth => "HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\n\r\n"
            .as_bytes()
            .to_vec(),
        "PUT" if length > UPLOAD_MAX => "HTTP/1.1 413 Too Large\r\nContent-Length: 0\r\n\r\n"
            .as_bytes()
            .to_vec(),
        "PUT" => {
            let mut body = vec![0u8; length as usize];
            r.read_exact(&mut body).await?;
            uploads
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .insert(path, body);
            "HTTP/1.1 201 Created\r\nContent-Length: 0\r\n\r\n"
                .as_bytes()
                .to_vec()
        }
        // Adres UnifiedPush bramki serwera testowego (XEP-0357, `testserver/push.rs`): zapis treści.
        "POST" if length <= 4096 => {
            let mut body = vec![0u8; length as usize];
            r.read_exact(&mut body).await?;
            uploads
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .insert(format!("POST {path}"), body);
            "HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n"
                .as_bytes()
                .to_vec()
        }
        "GET" => match uploads.lock().unwrap_or_else(|e| e.into_inner()).get(&path) {
            Some(body) => {
                let mut v = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\nContent-Length: {}\r\n\r\n",
                    body.len()
                )
                .into_bytes();
                v.extend_from_slice(body);
                v
            }
            None => "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n"
                .as_bytes()
                .to_vec(),
        },
        _ => "HTTP/1.1 405 Method Not Allowed\r\nContent-Length: 0\r\n\r\n"
            .as_bytes()
            .to_vec(),
    };
    let mut s = r.into_inner();
    s.write_all(&reply).await?;
    s.shutdown().await
}

fn attr(el: Element, name: &str, value: &str) -> Element {
    let mut el = el;
    let n = match name {
        "url" => xml_ncname!("url"),
        "name" => xml_ncname!("name"),
        "node" => xml_ncname!("node"),
        "id" => xml_ncname!("id"),
        "type" => xml_ncname!("type"),
        "var" => xml_ncname!("var"),
        _ => unreachable!(),
    };
    el.set_attr(
        tokio_xmpp::minidom::rxml::Namespace::NONE,
        n.into(),
        value.to_owned(),
    );
    el
}

/// Zapytania PEP i usługi wysyłania; `None` – nie do tego modułu.
pub(super) fn iq(st: &mut Shared, me: &FullJid, iq: &Iq) -> Option<Option<Element>> {
    let (to, id, payload, set) = match iq {
        Iq::Get {
            to, id, payload, ..
        } => (to, id.clone(), payload, false),
        Iq::Set {
            to, id, payload, ..
        } => (to, id.clone(), payload, true),
        _ => return None,
    };
    let upload = format!("upload.{}", st.domain);
    if to.as_ref().is_some_and(|t| t.as_str() == upload) {
        let target = upload.as_str();
        if !set && payload.is("query", NS_INFO) {
            let form = Element::builder("x", "jabber:x:data")
                .attr(xml_ncname!("type").into(), "result")
                .append(
                    attr(
                        Element::builder("field", "jabber:x:data").build(),
                        "var",
                        "FORM_TYPE",
                    )
                    .with_value("jabber:x:data", NS_UPLOAD),
                )
                .append(
                    attr(
                        Element::builder("field", "jabber:x:data").build(),
                        "var",
                        "max-file-size",
                    )
                    .with_value("jabber:x:data", &UPLOAD_MAX.to_string()),
                )
                .build();
            let q = Element::builder("query", NS_INFO)
                .append(identity("store", "file", "Wysyłanie plików"))
                .append(feature(NS_UPLOAD))
                .append(form)
                .build();
            return Some(Some(result(id, me, target, Some(q))));
        }
        if !set && payload.is("request", NS_UPLOAD) {
            let size: u64 = payload
                .attr("size")
                .and_then(|s| s.parse().ok())
                .unwrap_or(0);
            let name = payload.attr("filename").unwrap_or("plik");
            if size == 0 || size > UPLOAD_MAX {
                return Some(Some(error_from(
                    id,
                    me,
                    to.as_ref()?,
                    DefinedCondition::NotAcceptable,
                )));
            }
            st.upload_seq += 1;
            let name: String = name
                .chars()
                .map(|c| {
                    if c.is_ascii_alphanumeric() || c == '.' || c == '-' {
                        c
                    } else {
                        '_'
                    }
                })
                .collect();
            let url = format!("{}/{}/{name}", st.http_base, st.upload_seq);
            let slot = Element::builder("slot", NS_UPLOAD)
                .append(
                    attr(Element::builder("put", NS_UPLOAD).build(), "url", &url).with_child(
                        attr(
                            Element::builder("header", NS_UPLOAD).build(),
                            "name",
                            "Authorization",
                        )
                        .with_text(AUTH),
                    ),
                )
                .append(attr(
                    Element::builder("get", NS_UPLOAD).build(),
                    "url",
                    &url,
                ))
                .build();
            return Some(Some(result(id, me, target, Some(slot))));
        }
        return Some(Some(error_from(
            id,
            me,
            to.as_ref()?,
            DefinedCondition::ServiceUnavailable,
        )));
    }
    if !payload.is("pubsub", NS_PUBSUB) {
        return None;
    }
    let owner = to
        .as_ref()
        .map(|t| t.to_bare())
        .unwrap_or_else(|| me.to_bare());
    if set {
        if owner != me.to_bare() {
            return Some(Some(error_from(
                id,
                me,
                to.as_ref()?,
                DefinedCondition::Forbidden,
            )));
        }
        let publish = payload.get_child("publish", NS_PUBSUB)?;
        let node = publish.attr("node")?.to_owned();
        let item = publish.get_child("item", NS_PUBSUB)?;
        let item_id = item.attr("id").unwrap_or("current").to_owned();
        let content = item.children().next().cloned()?;
        st.pep.insert(
            (owner.clone(), node.clone()),
            (item_id.clone(), content.clone()),
        );
        notify(st, &owner, &node, &item_id, content);
        return Some(Some(result(id, me, owner.as_str(), None)));
    }
    let items = payload.get_child("items", NS_PUBSUB)?;
    let node = items.attr("node")?.to_owned();
    let want = items
        .get_child("item", NS_PUBSUB)
        .and_then(|i| i.attr("id"));
    let hit = st
        .pep
        .get(&(owner.clone(), node.clone()))
        .filter(|(iid, _)| want.is_none_or(|w| w == iid));
    let from = owner.to_string();
    Some(Some(match hit {
        Some((iid, content)) => {
            let q = Element::builder("pubsub", NS_PUBSUB)
                .append(
                    attr(Element::builder("items", NS_PUBSUB).build(), "node", &node).with_child(
                        attr(Element::builder("item", NS_PUBSUB).build(), "id", iid)
                            .with_child(content.clone()),
                    ),
                )
                .build();
            result(id, me, &from, Some(q))
        }
        None => error_from(id, me, &Jid::from(owner), DefinedCondition::ItemNotFound),
    }))
}

/// Powiadomienie o nowej pozycji – do sesji właściciela i kontaktów z jego listy.
fn notify(st: &Shared, owner: &BareJid, node: &str, item_id: &str, content: Element) {
    let local = owner.node().map(|n| n.as_str()).unwrap_or_default();
    let contacts: Vec<BareJid> = st
        .rosters
        .get(local)
        .map(|r| r.iter().map(|i| i.jid.clone()).collect())
        .unwrap_or_default();
    let event = Element::builder("event", NS_EVENT)
        .append(
            attr(Element::builder("items", NS_EVENT).build(), "node", node).with_child(
                attr(Element::builder("item", NS_EVENT).build(), "id", item_id).with_child(content),
            ),
        )
        .build();
    for (jid, s) in &st.sessions {
        let bare = jid.to_bare();
        if bare == *owner || contacts.contains(&bare) {
            let m = Element::builder("message", "jabber:client")
                .attr(xml_ncname!("from").into(), owner.to_string())
                .attr(xml_ncname!("to").into(), jid.to_string())
                .attr(xml_ncname!("type").into(), "headline")
                .append(event.clone())
                .build();
            let _ = s.tx.send(m);
        }
    }
}

/// Drobne pomocniki budowania elementów.
trait With {
    fn with_child(self, child: Element) -> Element;
    fn with_text(self, text: &str) -> Element;
    fn with_value(self, ns: &str, text: &str) -> Element;
}

impl With for Element {
    fn with_child(mut self, child: Element) -> Element {
        self.append_child(child);
        self
    }
    fn with_text(mut self, text: &str) -> Element {
        self.append_text_node(text);
        self
    }
    fn with_value(mut self, ns: &str, text: &str) -> Element {
        self.append_child(Element::builder("value", ns).append(text).build());
        self
    }
}
