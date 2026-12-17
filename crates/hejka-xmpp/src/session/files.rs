//! Awatary (vCard-based XEP-0153, PEP XEP-0084), możliwości klienta (XEP-0115) i szczeliny
//! wysyłania plików (HTTP File Upload XEP-0363).
//!
//! Wszystko z sieci jest obce: skrót awatara – tylko 40 cyfr szesnastkowych, obrazek – rodzaj po
//! treści i limit [`hejka_core::media::MAX_AVATAR`], skrót liczony od nowa z pobranych bajtów (nie
//! wierzymy deklaracji nadawcy); adresy szczeliny – tylko `https` i nagłówki dozwolone przez XEP.

use base64::Engine;
use hejka_core::media;
use tokio_xmpp::jid::{BareJid, Jid};
use tokio_xmpp::minidom::Element;
use tokio_xmpp::minidom::rxml::xml_ncname;
use tokio_xmpp::parsers::iq::Iq;
use tokio_xmpp::parsers::message::Message;
use tokio_xmpp::parsers::stanza_error::StanzaError;

use super::{Pending, Session};
use crate::{Event, vcard};

pub(crate) const NS_PUBSUB: &str = "http://jabber.org/protocol/pubsub";
pub(crate) const NS_PUBSUB_EVENT: &str = "http://jabber.org/protocol/pubsub#event";
pub(crate) const NS_AVATAR_DATA: &str = "urn:xmpp:avatar:data";
pub(crate) const NS_AVATAR_META: &str = "urn:xmpp:avatar:metadata";
pub(crate) const NS_VCARD_UPDATE: &str = "vcard-temp:x:update";
pub(crate) const NS_CAPS: &str = "http://jabber.org/protocol/caps";
pub(crate) const NS_UPLOAD: &str = "urn:xmpp:http:upload:0";
pub(crate) const NS_OOB: &str = "jabber:x:oob";
const NS_DISCO_INFO: &str = "http://jabber.org/protocol/disco#info";
const NS_DISCO_ITEMS: &str = "http://jabber.org/protocol/disco#items";
/// Węzeł możliwości programu (XEP-0115).
pub(crate) const CAPS_NODE: &str = "https://hejka.im";
/// Najwięcej usług serwera sprawdzanych w poszukiwaniu wysyłania plików.
const MAX_UPLOAD_PROBES: usize = 20;

/// Krok publikacji własnego awatara.
pub(crate) enum Publish {
    /// Dane PEP opublikowane – teraz metadane.
    PepData(Element),
    PepMeta,
    VCard,
}

/// Usługa wysyłania plików na serwerze konta.
#[derive(Clone, Debug)]
pub(crate) struct UploadService {
    pub jid: Jid,
    pub max_size: Option<u64>,
}

/// Skrót SHA-1 (szesnastkowo) – identyfikator obrazka awatara (XEP-0084, XEP-0153).
pub fn sha1_hex(data: &[u8]) -> String {
    let d = ring::digest::digest(&ring::digest::SHA1_FOR_LEGACY_USE_ONLY, data);
    d.as_ref().iter().map(|b| format!("{b:02x}")).collect()
}

/// Ciąg weryfikacji XEP-0115 §5.1 i jego skrót (`ver`).
pub(crate) fn caps_ver<S: AsRef<str>>(
    category: &str,
    kind: &str,
    name: &str,
    features: &[S],
) -> String {
    let mut f: Vec<&str> = features.iter().map(AsRef::as_ref).collect();
    f.sort_unstable();
    f.dedup();
    let mut s = format!("{category}/{kind}//{name}<");
    for x in f {
        s.push_str(x);
        s.push('<');
    }
    let d = ring::digest::digest(&ring::digest::SHA1_FOR_LEGACY_USE_ONLY, s.as_bytes());
    base64::engine::general_purpose::STANDARD.encode(d.as_ref())
}

fn attr(name: &'static str) -> tokio_xmpp::minidom::rxml::NcName {
    // `xml_ncname!` wymaga literału – tu tylko znane nazwy atrybutów.
    match name {
        "node" => xml_ncname!("node").into(),
        "id" => xml_ncname!("id").into(),
        "bytes" => xml_ncname!("bytes").into(),
        "type" => xml_ncname!("type").into(),
        "width" => xml_ncname!("width").into(),
        "height" => xml_ncname!("height").into(),
        "filename" => xml_ncname!("filename").into(),
        "size" => xml_ncname!("size").into(),
        "content-type" => xml_ncname!("content-type").into(),
        "hash" => xml_ncname!("hash").into(),
        "ver" => xml_ncname!("ver").into(),
        "max_items" => xml_ncname!("max_items").into(),
        _ => unreachable!("nieznany atrybut {name}"),
    }
}

/// Skrót z elementu obecności `<x xmlns='vcard-temp:x:update'>`: `Some(None)` – kontakt nie ma
/// awatara (pusty `photo`), `Some(Some(skrót))` – ma, `None` – brak informacji.
pub(crate) fn presence_photo(payloads: &[Element]) -> Option<Option<String>> {
    let x = payloads.iter().find(|p| p.is("x", NS_VCARD_UPDATE))?;
    let photo = x.get_child("photo", NS_VCARD_UPDATE)?;
    let h = photo.text().trim().to_ascii_lowercase();
    if h.is_empty() {
        Some(None)
    } else if media::is_hash(&h) {
        Some(Some(h))
    } else {
        None
    }
}

/// Skrót z powiadomienia PEP o metadanych awatara (`None` – nie to powiadomienie).
fn pep_metadata(m: &Message) -> Option<Option<String>> {
    let event = m.payloads.iter().find(|p| p.is("event", NS_PUBSUB_EVENT))?;
    let items = event.get_child("items", NS_PUBSUB_EVENT)?;
    if items.attr("node") != Some(NS_AVATAR_META) {
        return None;
    }
    let item = items.get_child("item", NS_PUBSUB_EVENT)?;
    let meta = item.get_child("metadata", NS_AVATAR_META)?;
    // Pusta lista metadanych – awatar wyłączony (XEP-0084 §4.2).
    let Some(info) = meta.children().find(|c| c.is("info", NS_AVATAR_META)) else {
        return Some(None);
    };
    let id = info.attr("id").unwrap_or_default().to_ascii_lowercase();
    media::is_hash(&id).then_some(Some(id))
}

/// Dane awatara z odpowiedzi PEP (`<pubsub><items><item><data>`).
fn pep_data(payload: &Element) -> Option<Vec<u8>> {
    let items = payload.get_child("items", NS_PUBSUB)?;
    let item = items.get_child("item", NS_PUBSUB)?;
    let data = item.get_child("data", NS_AVATAR_DATA)?;
    let text = data.text();
    if text.len() > media::MAX_AVATAR * 2 {
        return None;
    }
    let clean: String = text.chars().filter(|c| !c.is_whitespace()).collect();
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(clean)
        .ok()?;
    media::check_avatar(&bytes).map(|_| bytes)
}

fn iq_get(id: String, to: Option<Jid>, payload: Element) -> Iq {
    Iq::Get {
        from: None,
        to,
        id,
        payload,
    }
}

pub(crate) fn iq_set(id: String, payload: Element) -> Iq {
    Iq::Set {
        from: None,
        to: None,
        id,
        payload,
    }
}

pub(crate) fn publish(node: &str, id: &str, payload: Element) -> Element {
    Element::builder("pubsub", NS_PUBSUB)
        .append(
            Element::builder("publish", NS_PUBSUB)
                .attr(attr("node"), node)
                .append(
                    Element::builder("item", NS_PUBSUB)
                        .attr(attr("id"), id)
                        .append(payload),
                ),
        )
        .build()
}

impl Session {
    /// Elementy obecności: możliwości (XEP-0115) i skrót własnego awatara (XEP-0153).
    pub(crate) fn presence_extras(&self) -> Vec<Element> {
        let caps = Element::builder("c", NS_CAPS)
            .attr(attr("hash"), "sha-1")
            .attr(attr("node"), CAPS_NODE)
            .attr(attr("ver"), self.caps_ver.as_str())
            .build();
        let mut x = Element::builder("x", NS_VCARD_UPDATE).build();
        // Przed pobraniem własnej wizytówki – `<x/>` bez `photo` („jeszcze nie wiem”).
        if let Some(h) = &self.own_photo {
            let mut photo = Element::builder("photo", NS_VCARD_UPDATE).build();
            if let Some(h) = h {
                photo.append_text_node(h.as_str());
            }
            x.append_child(photo);
        }
        vec![caps, x]
    }

    /// Po zalogowaniu: własna wizytówka (skrót awatara) i szukanie usługi wysyłania plików.
    pub(crate) async fn files_online(&mut self) {
        self.own_photo = None;
        self.upload = None;
        let id = self.track(Pending::OwnPhoto, None);
        self.send(Iq::from_get(id, tokio_xmpp::parsers::vcard::VCardQuery))
            .await;
        let domain = Jid::from(self.me.domain().to_owned());
        self.disco(true, domain.clone(), Pending::UploadInfo(domain.clone()))
            .await;
        self.disco(false, domain, Pending::UploadItems).await;
    }

    async fn disco(&mut self, info: bool, to: Jid, kind: Pending) {
        let ns = if info { NS_DISCO_INFO } else { NS_DISCO_ITEMS };
        let id = self.track(kind, Some(to.clone()));
        let iq = Iq::Get {
            from: None,
            to: Some(to),
            id,
            payload: Element::builder("query", ns).build(),
        };
        self.send(iq).await;
    }

    /// Wynik zapytań tego modułu; `false` – to nie nasze.
    pub(crate) async fn files_result(&mut self, kind: Pending, payload: Option<Element>) {
        match kind {
            Pending::OwnPhoto => {
                let el = payload.filter(|p| p.is("vCard", vcard::NS));
                let data = el.as_ref().and_then(vcard::photo);
                self.own_vcard = el;
                self.set_own_photo(data).await;
            }
            Pending::AvatarVCard(jid) => {
                let data = payload
                    .filter(|p| p.is("vCard", vcard::NS))
                    .and_then(|p| vcard::photo(&p));
                self.emit_avatar(jid, data);
            }
            Pending::AvatarPep(jid) => {
                let data = payload.and_then(|p| pep_data(&p));
                self.emit_avatar(jid, data);
            }
            Pending::AvatarPublish(Publish::PepData(meta)) => {
                let id = self.track(Pending::AvatarPublish(Publish::PepMeta), None);
                self.send(iq_set(id, meta)).await;
            }
            Pending::AvatarPublish(Publish::PepMeta) => {}
            Pending::AvatarPublish(Publish::VCard) => self.emit(Event::AvatarPublished),
            Pending::UploadItems => {
                let items: Vec<Jid> = payload
                    .iter()
                    .flat_map(|p| p.children())
                    .filter(|c| c.is("item", NS_DISCO_ITEMS))
                    .filter_map(|c| c.attr("jid")?.parse::<Jid>().ok())
                    .take(MAX_UPLOAD_PROBES)
                    .collect();
                for jid in items {
                    self.disco(true, jid.clone(), Pending::UploadInfo(jid))
                        .await;
                }
            }
            Pending::UploadInfo(jid) => {
                let Some(q) = payload.filter(|p| p.is("query", NS_DISCO_INFO)) else {
                    return;
                };
                let has = q
                    .children()
                    .any(|c| c.is("feature", NS_DISCO_INFO) && c.attr("var") == Some(NS_UPLOAD));
                if !has || self.upload.is_some() {
                    return;
                }
                let max_size = q
                    .children()
                    .filter(|c| c.is("x", "jabber:x:data"))
                    .flat_map(|x| x.children())
                    .find(|f| f.attr("var") == Some("max-file-size"))
                    .and_then(|f| f.children().next())
                    .and_then(|v| v.text().trim().parse::<u64>().ok());
                self.upload = Some(UploadService {
                    jid: jid.clone(),
                    max_size,
                });
                self.emit(Event::UploadService {
                    jid: jid.to_string(),
                    max_size,
                });
            }
            Pending::UploadSlot(id) => {
                let slot = payload.filter(|p| p.is("slot", NS_UPLOAD)).and_then(|s| {
                    let put = s.get_child("put", NS_UPLOAD)?;
                    let get = s.get_child("get", NS_UPLOAD)?;
                    let put_url = put.attr("url")?.to_owned();
                    let get_url = get.attr("url")?.to_owned();
                    let headers = put
                        .children()
                        .filter(|h| h.is("header", NS_UPLOAD))
                        .filter_map(|h| Some((h.attr("name")?.to_owned(), h.text())))
                        .filter(|(n, v)| crate::http::header_allowed(n, v))
                        .take(8)
                        .collect::<Vec<_>>();
                    let ok = |u: &str| {
                        crate::http::Url::parse(u).is_ok_and(|u| u.https || self.allow_local_http)
                    };
                    (ok(&put_url) && ok(&get_url)).then_some((put_url, get_url, headers))
                });
                match slot {
                    Some((put, get, headers)) => self.emit(Event::UploadSlot {
                        id,
                        put,
                        get,
                        headers,
                    }),
                    None => self.emit(Event::UploadFailed {
                        id,
                        reason: "Serwer przysłał nieprawidłową szczelinę wysyłania".into(),
                    }),
                }
            }
            _ => {}
        }
    }

    pub(crate) async fn files_error(&mut self, kind: Pending, error: &StanzaError) {
        let text = error
            .texts
            .values()
            .next()
            .map(|t| hejka_core::contact::clean_text(t, 300))
            .unwrap_or_default();
        match kind {
            // Brak wizytówki – brak awatara.
            Pending::OwnPhoto => self.set_own_photo(None).await,
            Pending::AvatarVCard(jid) | Pending::AvatarPep(jid) => self.emit_avatar(jid, None),
            // PEP niedostępny – zostaje wizytówka (wzór: „AQQ spróbuje ustawić awatar w wizytówce”).
            Pending::AvatarPublish(Publish::PepData(_) | Publish::PepMeta) => {}
            Pending::AvatarPublish(Publish::VCard) => self.emit(Event::Error(
                "Nie udało się zmienić poprawnie awatara dla tego konta. Spróbuj później.".into(),
            )),
            Pending::UploadSlot(id) => self.emit(Event::UploadFailed {
                id,
                reason: if text.is_empty() {
                    "Serwer odmówił miejsca na plik".into()
                } else {
                    format!("Serwer odmówił miejsca na plik: {text}")
                },
            }),
            _ => {}
        }
    }

    async fn set_own_photo(&mut self, data: Option<Vec<u8>>) {
        let hash = data.as_deref().map(sha1_hex);
        let changed = self.own_photo.as_ref() != Some(&hash);
        self.own_photo = Some(hash.clone());
        if let (Some(h), Some(d)) = (hash, data) {
            self.emit(Event::Avatar {
                jid: self.me.to_string(),
                hash: h,
                data: d,
            });
        } else {
            self.emit(Event::AvatarHint {
                jid: self.me.to_string(),
                hash: None,
                pep: false,
            });
        }
        if changed
            && self.online
            && self
                .presence_sent
                .load(std::sync::atomic::Ordering::Relaxed)
        {
            self.send_presence().await;
        }
    }

    fn emit_avatar(&self, jid: BareJid, data: Option<Vec<u8>>) {
        match data {
            Some(d) => self.emit(Event::Avatar {
                jid: jid.to_string(),
                hash: sha1_hex(&d),
                data: d,
            }),
            None => self.emit(Event::AvatarHint {
                jid: jid.to_string(),
                hash: None,
                pep: false,
            }),
        }
    }

    /// Pobranie awatara kontaktu: z PEP (element `data` o skrócie) albo z wizytówki.
    pub(crate) async fn fetch_avatar(&mut self, jid: &str, hash: &str, pep: bool) {
        let Ok(bare) = jid.trim().parse::<BareJid>() else {
            return;
        };
        if pep && media::is_hash(hash) {
            let id = self.track(
                Pending::AvatarPep(bare.clone()),
                Some(Jid::from(bare.clone())),
            );
            let q = Element::builder("pubsub", NS_PUBSUB)
                .append(
                    Element::builder("items", NS_PUBSUB)
                        .attr(attr("node"), NS_AVATAR_DATA)
                        .append(Element::builder("item", NS_PUBSUB).attr(attr("id"), hash)),
                )
                .build();
            self.send(iq_get(id, Some(Jid::from(bare)), q)).await;
        } else {
            let to = (bare != self.me).then(|| Jid::from(bare.clone()));
            let id = self.track(Pending::AvatarVCard(bare), to.clone());
            let mut iq = Iq::from_get(id, tokio_xmpp::parsers::vcard::VCardQuery);
            if let Some(to) = to {
                iq = iq.with_to(to);
            }
            self.send(iq).await;
        }
    }

    /// Własny awatar: PEP (dane, potem metadane) i wizytówka; `None` – usunięcie.
    pub(crate) async fn publish_avatar(&mut self, image: Option<crate::AvatarImage>) {
        let image = match image {
            Some(i) => match media::check_avatar(&i.data) {
                Some(kind) => Some((i, kind)),
                None => {
                    return self.emit(Event::Error(
                        "Wybrany plik nie jest obrazkiem lub jest uszkodzony.".into(),
                    ));
                }
            },
            None => None,
        };
        let hash = image.as_ref().map(|(i, _)| sha1_hex(&i.data));
        // PEP
        match (&image, &hash) {
            (Some((i, kind)), Some(h)) => {
                let mut info = Element::builder("info", NS_AVATAR_META)
                    .attr(attr("bytes"), i.data.len().to_string())
                    .attr(attr("id"), h.as_str())
                    .attr(attr("type"), kind.mime())
                    .build();
                if i.width > 0 && i.height > 0 {
                    info.set_attr(
                        tokio_xmpp::minidom::rxml::Namespace::NONE,
                        attr("width"),
                        i.width.to_string(),
                    );
                    info.set_attr(
                        tokio_xmpp::minidom::rxml::Namespace::NONE,
                        attr("height"),
                        i.height.to_string(),
                    );
                }
                let meta = publish(
                    NS_AVATAR_META,
                    h,
                    Element::builder("metadata", NS_AVATAR_META)
                        .append(info)
                        .build(),
                );
                let data = publish(
                    NS_AVATAR_DATA,
                    h,
                    Element::builder("data", NS_AVATAR_DATA)
                        .append(base64::engine::general_purpose::STANDARD.encode(&i.data))
                        .build(),
                );
                let id = self.track(Pending::AvatarPublish(Publish::PepData(meta)), None);
                self.send(iq_set(id, data)).await;
            }
            _ => {
                let meta = publish(
                    NS_AVATAR_META,
                    "current",
                    Element::builder("metadata", NS_AVATAR_META).build(),
                );
                let id = self.track(Pending::AvatarPublish(Publish::PepMeta), None);
                self.send(iq_set(id, meta)).await;
            }
        }
        // Wizytówka – zachowuje pozostałe pola.
        let photo = image.as_ref().map(|(i, k)| (k.mime(), i.data.as_slice()));
        let payload = vcard::with_photo(self.own_vcard.as_ref(), photo);
        self.own_vcard = Some(payload.clone());
        let id = self.track(Pending::AvatarPublish(Publish::VCard), None);
        self.send(Iq::Set {
            from: None,
            to: None,
            id,
            payload,
        })
        .await;
        self.set_own_photo(image.map(|(i, _)| i.data)).await;
    }

    /// Prośba o szczelinę na plik (XEP-0363 §4).
    pub(crate) async fn request_upload_slot(
        &mut self,
        id: String,
        name: &str,
        size: u64,
        content_type: &str,
    ) {
        let fail = |reason: &str| Event::UploadFailed {
            id: id.clone(),
            reason: reason.into(),
        };
        let Some(svc) = self.upload.clone() else {
            return self.emit(fail("Serwer konta nie udostępnia wysyłania plików"));
        };
        if svc.max_size.is_some_and(|m| size > m) {
            return self.emit(fail(&format!(
                "Plik jest za duży – serwer przyjmuje do {}",
                media::human_size(svc.max_size.unwrap_or_default())
            )));
        }
        let name = media::safe_file_name(name);
        let ct = if content_type.is_empty()
            || content_type.len() > 255
            || content_type
                .chars()
                .any(|c| c.is_control() || c.is_whitespace())
        {
            "application/octet-stream"
        } else {
            content_type
        };
        let req = Element::builder("request", NS_UPLOAD)
            .attr(attr("filename"), name.as_str())
            .attr(attr("size"), size.to_string())
            .attr(attr("content-type"), ct)
            .build();
        let iq_id = self.track(Pending::UploadSlot(id), Some(svc.jid.clone()));
        self.send(iq_get(iq_id, Some(svc.jid), req)).await;
    }

    /// Wiadomość z odnośnikiem do pliku: treść to adres, `jabber:x:oob` – ten sam adres (XEP-0066;
    /// tak robią inne programy, więc rozmówca zobaczy obrazek albo odnośnik).
    pub(crate) async fn send_attachment(&self, to: &str, url: &str, room: bool) {
        if crate::http::Url::parse(url).is_err() {
            return self.emit(Event::Error("Nieprawidłowy adres pliku".into()));
        }
        let Ok(to) = to.trim().parse::<Jid>() else {
            return self.emit(Event::Error("Nieprawidłowy adres odbiorcy".into()));
        };
        if !self.online {
            return self.emit(Event::Error(
                "Brak połączenia – wiadomość nie została wysłana".into(),
            ));
        }
        let oob = Element::builder("x", NS_OOB)
            .append(Element::builder("url", NS_OOB).append(url))
            .build();
        let mut msg = if room {
            Message::groupchat(Jid::from(to.to_bare()))
        } else {
            Message::chat(to)
        };
        msg = msg.with_body(
            tokio_xmpp::parsers::message::Lang(String::new()),
            url.to_owned(),
        );
        msg.payloads.push(oob);
        self.send(msg).await;
    }

    /// Powiadomienie PEP o awatarze kontaktu; `true` – obsłużone.
    pub(crate) fn pep_message_in(&self, m: &Message) -> bool {
        let Some(hash) = pep_metadata(m) else {
            return false;
        };
        let Some(from) = m.from.as_ref() else {
            return true;
        };
        // PEP przychodzi z adresu bez zasobu.
        if from.resource().is_some() {
            return true;
        }
        self.emit(Event::AvatarHint {
            jid: from.to_bare().to_string(),
            hash,
            pep: true,
        });
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn caps_ver_follows_the_example_of_xep_0115() {
        // XEP-0115 §5.2 – przykład prosty.
        let ver = caps_ver(
            "client",
            "pc",
            "Exodus 0.9.1",
            &[
                "http://jabber.org/protocol/caps",
                "http://jabber.org/protocol/disco#info",
                "http://jabber.org/protocol/disco#items",
                "http://jabber.org/protocol/muc",
            ],
        );
        assert_eq!(ver, "QgayPKawpkPSDYmwT/WM94uAlu0=");
    }

    #[test]
    fn sha1_matches_known_value() {
        assert_eq!(sha1_hex(b""), "da39a3ee5e6b4b0d3255bfef95601890afd80709");
    }

    #[test]
    fn presence_photo_is_validated() {
        let x = |inner: &str| -> Vec<Element> {
            vec![
                format!("<x xmlns='vcard-temp:x:update'>{inner}</x>")
                    .parse()
                    .unwrap(),
            ]
        };
        assert_eq!(presence_photo(&x("")), None);
        assert_eq!(presence_photo(&x("<photo/>")), Some(None));
        assert_eq!(
            presence_photo(&x(
                "<photo>DA39A3EE5E6B4B0D3255BFEF95601890AFD80709</photo>"
            )),
            Some(Some("da39a3ee5e6b4b0d3255bfef95601890afd80709".into()))
        );
        assert_eq!(presence_photo(&x("<photo>../../x</photo>")), None);
    }

    #[test]
    fn pep_data_rejects_non_images() {
        let el = |b64: &str| -> Element {
            format!(
                "<pubsub xmlns='{NS_PUBSUB}'><items node='{NS_AVATAR_DATA}'><item id='x'>\
                 <data xmlns='{NS_AVATAR_DATA}'>{b64}</data></item></items></pubsub>"
            )
            .parse()
            .unwrap()
        };
        let png = base64::engine::general_purpose::STANDARD.encode(b"\x89PNG\r\n\x1a\nabc");
        assert!(pep_data(&el(&png)).is_some());
        let svg = base64::engine::general_purpose::STANDARD.encode(b"<svg/>");
        assert!(pep_data(&el(&svg)).is_none());
        assert!(pep_data(&el("!!!")).is_none());
    }
}
