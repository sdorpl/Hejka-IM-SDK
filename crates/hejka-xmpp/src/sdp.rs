//! Przekład opisu sesji WebRTC (SDP, RFC 8866) na treść Jingle RTP i z powrotem (etap 10): opis
//! mediów XEP-0167 (z XEP-0293 rtcp-fb, XEP-0294 rozszerzenia nagłówka, XEP-0339 źródła), transport
//! ICE-UDP XEP-0176, odcisk DTLS XEP-0320, grupowanie BUNDLE XEP-0338. Media obsługuje widok
//! (WebRTC w oknie rozmowy), rdzeń tylko tłumaczy sygnalizację.
//!
//! Dane z sieci są obce: liczba treści, ładunków, parametrów i kandydatów ograniczona, wartości –
//! bez znaków nowego wiersza (nie da się nimi wstrzyknąć własnych linii SDP), liczby sprawdzone.

use std::fmt::Write as _;

use tokio_xmpp::minidom::rxml::xml_ncname;
use tokio_xmpp::minidom::{Element, ElementBuilder};

pub const NS_JINGLE: &str = "urn:xmpp:jingle:1";
pub const NS_RTP: &str = "urn:xmpp:jingle:apps:rtp:1";
pub const NS_ICE: &str = "urn:xmpp:jingle:transports:ice-udp:1";
pub const NS_DTLS: &str = "urn:xmpp:jingle:apps:dtls:0";
pub const NS_FB: &str = "urn:xmpp:jingle:apps:rtp:rtcp-fb:0";
pub const NS_HDREXT: &str = "urn:xmpp:jingle:apps:rtp:rtp-hdrext:0";
pub const NS_SSMA: &str = "urn:xmpp:jingle:apps:rtp:ssma:0";
pub const NS_GROUP: &str = "urn:xmpp:jingle:apps:grouping:0";

const MAX_CONTENTS: usize = 8;
const MAX_ITEMS: usize = 64;
const MAX_VALUE: usize = 512;

/// Element XML (do budowy `jingle` poza programem, np. w testach aplikacji).
pub type JingleElement = Element;

/// Element `jingle` z akcją, sesją, grupą i treściami.
pub fn jingle_element(
    action: &str,
    sid: &str,
    group: Option<Element>,
    contents: Vec<Element>,
) -> Element {
    let mut j = attr(attr(el("jingle", NS_JINGLE), "action", action), "sid", sid);
    if let Some(g) = group {
        j = j.append(g);
    }
    for c in contents {
        j = j.append(c);
    }
    j.build()
}

/// Rola strony w sesji Jingle – od niej zależy przekład kierunku (`senders`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    Initiator,
    Responder,
}

/// Wartość z sieci do SDP: bez znaków sterujących (nowy wiersz = nowa linia SDP), do limitu.
fn clean(s: &str) -> Option<&str> {
    (!s.is_empty() && s.len() <= MAX_VALUE && !s.chars().any(char::is_control)).then_some(s)
}

/// Token SDP (bez spacji) – nazwa kodeka, typ kandydata, protokół.
fn token(s: &str) -> Option<&str> {
    clean(s).filter(|s| !s.contains(' '))
}

fn num<T: std::str::FromStr>(s: Option<&str>) -> Option<T> {
    s?.trim().parse().ok()
}

fn el(name: &str, ns: &str) -> ElementBuilder {
    Element::builder(name, ns)
}

fn attr(b: ElementBuilder, name: &'static str, v: impl Into<String>) -> ElementBuilder {
    // Nazwy atrybutów – stałe z tego pliku, więc zawsze poprawne.
    let n = tokio_xmpp::minidom::rxml::NcNameStr::from_str(name)
        .map(|n| n.to_owned())
        .unwrap_or_else(|_| xml_ncname!("x").to_owned());
    b.attr(n, v.into())
}

/// Kandydat ICE z linii SDP (`candidate:…`, z przedrostkiem `a=` albo bez) jako element XEP-0176.
pub fn candidate_to_jingle(line: &str, id: &str) -> Option<Element> {
    let line = line.trim();
    let line = line.strip_prefix("a=").unwrap_or(line);
    let rest = line.strip_prefix("candidate:")?;
    let f: Vec<&str> = rest.split_whitespace().collect();
    if f.len() < 8 || f[6] != "typ" {
        return None;
    }
    let mut b = el("candidate", NS_ICE);
    b = attr(b, "foundation", token(f[0])?);
    b = attr(b, "component", num::<u8>(Some(f[1]))?.to_string());
    b = attr(b, "protocol", token(f[2])?.to_ascii_lowercase());
    b = attr(b, "priority", num::<u32>(Some(f[3]))?.to_string());
    b = attr(b, "ip", token(f[4])?);
    b = attr(b, "port", num::<u16>(Some(f[5]))?.to_string());
    b = attr(b, "type", token(f[7])?);
    b = attr(b, "generation", "0");
    b = attr(b, "id", token(id)?);
    let mut i = 8;
    while i + 1 < f.len() {
        match f[i] {
            "raddr" => b = attr(b, "rel-addr", token(f[i + 1])?),
            "rport" => b = attr(b, "rel-port", num::<u16>(Some(f[i + 1]))?.to_string()),
            "generation" => b = attr(b, "generation", num::<u32>(Some(f[i + 1]))?.to_string()),
            "network-id" => b = attr(b, "network", num::<u32>(Some(f[i + 1]))?.to_string()),
            _ => {}
        }
        i += 2;
    }
    Some(b.build())
}

/// Element kandydata XEP-0176 jako linia SDP (bez `a=`).
pub fn candidate_to_sdp(c: &Element) -> Option<String> {
    let mut s = format!(
        "candidate:{} {} {} {} {} {} typ {}",
        token(c.attr("foundation")?)?,
        num::<u8>(c.attr("component"))?,
        token(c.attr("protocol").unwrap_or("udp"))?,
        num::<u32>(c.attr("priority"))?,
        token(c.attr("ip")?)?,
        num::<u16>(c.attr("port"))?,
        token(c.attr("type").unwrap_or("host"))?,
    );
    if let (Some(a), Some(p)) = (c.attr("rel-addr"), num::<u16>(c.attr("rel-port"))) {
        let _ = write!(s, " raddr {} rport {p}", token(a)?);
    }
    if let Some(g) = num::<u32>(c.attr("generation")) {
        let _ = write!(s, " generation {g}");
    }
    Some(s)
}

/// Jedna sekcja mediów SDP.
#[derive(Default, Debug)]
struct Media {
    kind: String,
    mid: String,
    formats: Vec<String>,
    lines: Vec<String>,
}

/// SDP (oferta albo odpowiedź) → treści Jingle (`content`) i grupa BUNDLE. `role` – rola strony,
/// która napisała SDP. `None` – SDP bez mediów albo uszkodzone.
pub fn sdp_to_jingle(sdp: &str, role: Role) -> Option<(Vec<Element>, Option<Element>)> {
    let mut session: Vec<String> = Vec::new();
    let mut medias: Vec<Media> = Vec::new();
    for raw in sdp.lines() {
        let line = raw.trim_end_matches('\r');
        if let Some(m) = line.strip_prefix("m=") {
            let f: Vec<&str> = m.split_whitespace().collect();
            if f.len() < 4 || medias.len() >= MAX_CONTENTS {
                return None;
            }
            medias.push(Media {
                kind: f[0].to_owned(),
                formats: f[3..]
                    .iter()
                    .take(MAX_ITEMS)
                    .map(|s| s.to_string())
                    .collect(),
                ..Default::default()
            });
        } else if let Some(a) = line.strip_prefix("a=") {
            match medias.last_mut() {
                Some(m) => {
                    if let Some(mid) = a.strip_prefix("mid:") {
                        m.mid = mid.to_owned();
                    }
                    m.lines.push(a.to_owned());
                }
                None => session.push(a.to_owned()),
            }
        }
    }
    if medias.is_empty() {
        return None;
    }
    // Wartości wspólne (odcisk, ICE) mogą być na poziomie sesji.
    let session_val = |key: &str| {
        session
            .iter()
            .find_map(|l| l.strip_prefix(key).map(str::to_owned))
    };
    let mut contents = Vec::new();
    for (i, m) in medias.iter().enumerate() {
        if !matches!(m.kind.as_str(), "audio" | "video") {
            continue;
        }
        let val = |key: &str| {
            m.lines
                .iter()
                .find_map(|l| l.strip_prefix(key).map(str::to_owned))
                .or_else(|| session_val(key))
        };
        let name = if m.mid.is_empty() {
            i.to_string()
        } else {
            m.mid.clone()
        };
        let senders = match (
            m.lines.iter().any(|l| l == "sendonly"),
            m.lines.iter().any(|l| l == "recvonly"),
            m.lines.iter().any(|l| l == "inactive"),
            role,
        ) {
            (_, _, true, _) => "none",
            (true, _, _, Role::Initiator) | (_, true, _, Role::Responder) => "initiator",
            (true, _, _, Role::Responder) | (_, true, _, Role::Initiator) => "responder",
            _ => "both",
        };
        let mut desc = attr(el("description", NS_RTP), "media", m.kind.as_str());
        for pt in &m.formats {
            let Some(id) = num::<u8>(Some(pt)) else {
                continue;
            };
            let map = val(&format!("rtpmap:{id} "));
            let mut p = attr(el("payload-type", NS_RTP), "id", id.to_string());
            if let Some(map) = map.as_deref() {
                let mut parts = map.split('/');
                if let Some(n) = parts.next().and_then(token) {
                    p = attr(p, "name", n);
                }
                if let Some(c) = num::<u32>(parts.next()) {
                    p = attr(p, "clockrate", c.to_string());
                }
                if let Some(ch) = num::<u8>(parts.next()) {
                    p = attr(p, "channels", ch.to_string());
                }
            }
            if let Some(fmtp) = val(&format!("fmtp:{id} ")) {
                for kv in fmtp.split(';').take(MAX_ITEMS) {
                    let kv = kv.trim();
                    let (k, v) = kv.split_once('=').unwrap_or(("", kv));
                    if let Some(v) = clean(v.trim()) {
                        p = p.append(
                            attr(attr(el("parameter", NS_RTP), "name", k.trim()), "value", v)
                                .build(),
                        );
                    }
                }
            }
            for fb in m
                .lines
                .iter()
                .filter_map(|l| l.strip_prefix(&format!("rtcp-fb:{id} ")))
                .take(MAX_ITEMS)
            {
                p = p.append(rtcp_fb(fb)?);
            }
            desc = desc.append(p.build());
        }
        for fb in m
            .lines
            .iter()
            .filter_map(|l| l.strip_prefix("rtcp-fb:* "))
            .take(MAX_ITEMS)
        {
            desc = desc.append(rtcp_fb(fb)?);
        }
        for ext in m
            .lines
            .iter()
            .filter_map(|l| l.strip_prefix("extmap:"))
            .take(MAX_ITEMS)
        {
            let (id, uri) = ext.split_once(' ')?;
            let id = id.split('/').next()?;
            let uri = uri.split_whitespace().next()?;
            desc = desc.append(
                attr(
                    attr(
                        el("rtp-hdrext", NS_HDREXT),
                        "id",
                        num::<u16>(Some(id))?.to_string(),
                    ),
                    "uri",
                    token(uri)?,
                )
                .build(),
            );
        }
        if m.lines.iter().any(|l| l == "extmap-allow-mixed") {
            desc = desc.append(el("extmap-allow-mixed", NS_HDREXT).build());
        }
        if m.lines.iter().any(|l| l == "rtcp-mux") {
            desc = desc.append(el("rtcp-mux", NS_RTP).build());
        }
        // Źródła (XEP-0339): a=ssrc:<id> <atrybut>:<wartość>.
        let mut sources: Vec<(u32, Vec<(String, String)>)> = Vec::new();
        for s in m
            .lines
            .iter()
            .filter_map(|l| l.strip_prefix("ssrc:"))
            .take(MAX_ITEMS)
        {
            let (id, rest) = s.split_once(' ').unwrap_or((s, ""));
            let Some(id) = num::<u32>(Some(id)) else {
                continue;
            };
            let (k, v) = rest.split_once(':').unwrap_or((rest, ""));
            let entry = match sources.iter_mut().find(|(i, _)| *i == id) {
                Some(e) => e,
                None => {
                    sources.push((id, Vec::new()));
                    sources.last_mut()?
                }
            };
            if let (Some(k), Some(v)) = (token(k), clean(v)) {
                entry.1.push((k.to_owned(), v.to_owned()));
            }
        }
        for (id, params) in sources {
            let mut s = attr(el("source", NS_SSMA), "ssrc", id.to_string());
            for (k, v) in params {
                s = s.append(attr(attr(el("parameter", NS_SSMA), "name", k), "value", v).build());
            }
            desc = desc.append(s.build());
        }
        for g in m
            .lines
            .iter()
            .filter_map(|l| l.strip_prefix("ssrc-group:"))
            .take(MAX_ITEMS)
        {
            let mut f = g.split_whitespace();
            let mut grp = attr(el("ssrc-group", NS_SSMA), "semantics", token(f.next()?)?);
            for id in f {
                grp = grp.append(
                    attr(
                        el("source", NS_SSMA),
                        "ssrc",
                        num::<u32>(Some(id))?.to_string(),
                    )
                    .build(),
                );
            }
            desc = desc.append(grp.build());
        }
        let mut tr = el("transport", NS_ICE);
        if let Some(u) = val("ice-ufrag:") {
            tr = attr(tr, "ufrag", token(&u)?);
        }
        if let Some(p) = val("ice-pwd:") {
            tr = attr(tr, "pwd", token(&p)?);
        }
        if let Some(fp) = val("fingerprint:") {
            let (hash, value) = fp.split_once(' ')?;
            let setup = val("setup:").unwrap_or_else(|| "actpass".into());
            tr = tr.append(
                attr(
                    attr(el("fingerprint", NS_DTLS), "hash", token(hash)?),
                    "setup",
                    token(&setup)?,
                )
                .append(token(value)?)
                .build(),
            );
        }
        for (n, c) in m
            .lines
            .iter()
            .filter(|l| l.starts_with("candidate:"))
            .take(MAX_ITEMS)
            .enumerate()
        {
            if let Some(c) = candidate_to_jingle(c, &format!("c{i}x{n}")) {
                tr = tr.append(c);
            }
        }
        let content = attr(
            attr(
                attr(el("content", NS_JINGLE), "creator", "initiator"),
                "name",
                token(&name)?,
            ),
            "senders",
            senders,
        )
        .append(desc.build())
        .append(tr.build())
        .build();
        contents.push(content);
    }
    if contents.is_empty() {
        return None;
    }
    let group = session
        .iter()
        .find_map(|l| l.strip_prefix("group:BUNDLE"))
        .map(|mids| {
            let mut g = attr(el("group", NS_GROUP), "semantics", "BUNDLE");
            for mid in mids.split_whitespace().filter_map(token).take(MAX_CONTENTS) {
                g = g.append(attr(el("content", NS_GROUP), "name", mid).build());
            }
            g.build()
        });
    Some((contents, group))
}

fn rtcp_fb(fb: &str) -> Option<Element> {
    let mut f = fb.split_whitespace();
    let mut b = attr(el("rtcp-fb", NS_FB), "type", token(f.next()?)?);
    if let Some(sub) = f.next() {
        b = attr(b, "subtype", token(sub)?);
    }
    Some(b.build())
}

fn fb_line(out: &mut String, pt: &str, fb: &Element) {
    if let Some(t) = fb.attr("type").and_then(token) {
        let _ = write!(out, "a=rtcp-fb:{pt} {t}");
        if let Some(s) = fb.attr("subtype").and_then(token) {
            let _ = write!(out, " {s}");
        }
        out.push_str("\r\n");
    }
}

/// Element `jingle` (`session-initiate` albo `session-accept`) → SDP dla WebRTC. `role` – rola
/// strony, która wysłała treść (od niej zależy kierunek). `None` – brak treści RTP.
pub fn jingle_to_sdp(j: &Element, role: Role) -> Option<String> {
    let mut out = String::from("v=0\r\no=- 1 2 IN IP4 0.0.0.0\r\ns=-\r\nt=0 0\r\n");
    if let Some(g) = j.get_child("group", NS_GROUP) {
        let mids: Vec<&str> = g
            .children()
            .filter(|c| c.is("content", NS_GROUP))
            .filter_map(|c| c.attr("name").and_then(token))
            .take(MAX_CONTENTS)
            .collect();
        if !mids.is_empty() {
            let _ = write!(out, "a=group:BUNDLE {}\r\n", mids.join(" "));
        }
    }
    out.push_str("a=msid-semantic: WMS *\r\n");
    let mut any = false;
    for content in j
        .children()
        .filter(|c| c.is("content", NS_JINGLE))
        .take(MAX_CONTENTS)
    {
        let Some(desc) = content.get_child("description", NS_RTP) else {
            continue;
        };
        let media = match desc.attr("media") {
            Some(m @ ("audio" | "video")) => m,
            _ => continue,
        };
        let name = token(content.attr("name")?)?;
        let pts: Vec<&Element> = desc
            .children()
            .filter(|c| c.is("payload-type", NS_RTP))
            .filter(|p| num::<u8>(p.attr("id")).is_some())
            .take(MAX_ITEMS)
            .collect();
        if pts.is_empty() {
            continue;
        }
        any = true;
        let ids: Vec<String> = pts
            .iter()
            .filter_map(|p| num::<u8>(p.attr("id")).map(|i| i.to_string()))
            .collect();
        let _ = write!(
            out,
            "m={media} 9 UDP/TLS/RTP/SAVPF {}\r\nc=IN IP4 0.0.0.0\r\na=rtcp:9 IN IP4 0.0.0.0\r\n",
            ids.join(" ")
        );
        if let Some(tr) = content.get_child("transport", NS_ICE) {
            if let Some(u) = tr.attr("ufrag").and_then(token) {
                let _ = write!(out, "a=ice-ufrag:{u}\r\n");
            }
            if let Some(p) = tr.attr("pwd").and_then(token) {
                let _ = write!(out, "a=ice-pwd:{p}\r\n");
            }
            if let Some(fp) = tr.get_child("fingerprint", NS_DTLS) {
                let text = fp.text();
                if let (Some(h), Some(v)) = (fp.attr("hash").and_then(token), token(text.trim())) {
                    let _ = write!(out, "a=fingerprint:{h} {v}\r\n");
                }
                let setup = fp.attr("setup").and_then(token).unwrap_or("actpass");
                let _ = write!(out, "a=setup:{setup}\r\n");
            }
            for c in tr
                .children()
                .filter(|c| c.is("candidate", NS_ICE))
                .take(MAX_ITEMS)
            {
                if let Some(line) = candidate_to_sdp(c) {
                    let _ = write!(out, "a={line}\r\n");
                }
            }
        }
        let _ = write!(out, "a=mid:{name}\r\n");
        let dir = match (content.attr("senders").unwrap_or("both"), role) {
            ("none", _) => "inactive",
            ("initiator", Role::Initiator) | ("responder", Role::Responder) => "sendonly",
            ("initiator", Role::Responder) | ("responder", Role::Initiator) => "recvonly",
            _ => "sendrecv",
        };
        let _ = write!(out, "a={dir}\r\n");
        if desc.get_child("rtcp-mux", NS_RTP).is_some() {
            out.push_str("a=rtcp-mux\r\n");
        }
        if desc.get_child("extmap-allow-mixed", NS_HDREXT).is_some() {
            out.push_str("a=extmap-allow-mixed\r\n");
        }
        for p in &pts {
            let id = num::<u8>(p.attr("id")).unwrap_or_default();
            if let Some(n) = p.attr("name").and_then(token) {
                let clock = num::<u32>(p.attr("clockrate")).unwrap_or(8000);
                let _ = write!(out, "a=rtpmap:{id} {n}/{clock}");
                if let Some(ch) = num::<u8>(p.attr("channels")).filter(|c| *c > 1) {
                    let _ = write!(out, "/{ch}");
                }
                out.push_str("\r\n");
            }
            let params: Vec<String> = p
                .children()
                .filter(|c| c.is("parameter", NS_RTP))
                .take(MAX_ITEMS)
                .filter_map(|c| {
                    let v = clean(c.attr("value")?)?;
                    match c.attr("name").unwrap_or_default() {
                        "" => Some(v.to_owned()),
                        k => Some(format!("{}={v}", token(k)?)),
                    }
                })
                .collect();
            if !params.is_empty() {
                let _ = write!(out, "a=fmtp:{id} {}\r\n", params.join(";"));
            }
            for fb in p
                .children()
                .filter(|c| c.is("rtcp-fb", NS_FB))
                .take(MAX_ITEMS)
            {
                fb_line(&mut out, &id.to_string(), fb);
            }
        }
        for fb in desc
            .children()
            .filter(|c| c.is("rtcp-fb", NS_FB))
            .take(MAX_ITEMS)
        {
            fb_line(&mut out, "*", fb);
        }
        for ext in desc
            .children()
            .filter(|c| c.is("rtp-hdrext", NS_HDREXT))
            .take(MAX_ITEMS)
        {
            if let (Some(id), Some(uri)) =
                (num::<u16>(ext.attr("id")), ext.attr("uri").and_then(token))
            {
                let _ = write!(out, "a=extmap:{id} {uri}\r\n");
            }
        }
        for s in desc
            .children()
            .filter(|c| c.is("source", NS_SSMA))
            .take(MAX_ITEMS)
        {
            let Some(ssrc) = num::<u32>(s.attr("ssrc")) else {
                continue;
            };
            for p in s
                .children()
                .filter(|c| c.is("parameter", NS_SSMA))
                .take(MAX_ITEMS)
            {
                if let (Some(k), Some(v)) = (
                    p.attr("name").and_then(token),
                    p.attr("value").and_then(clean),
                ) {
                    let _ = write!(out, "a=ssrc:{ssrc} {k}:{v}\r\n");
                }
            }
        }
        for g in desc
            .children()
            .filter(|c| c.is("ssrc-group", NS_SSMA))
            .take(MAX_ITEMS)
        {
            let ids: Vec<String> = g
                .children()
                .filter(|c| c.is("source", NS_SSMA))
                .filter_map(|c| num::<u32>(c.attr("ssrc")).map(|n| n.to_string()))
                .collect();
            if let Some(sem) = g.attr("semantics").and_then(token)
                && !ids.is_empty()
            {
                let _ = write!(out, "a=ssrc-group:{sem} {}\r\n", ids.join(" "));
            }
        }
    }
    any.then_some(out)
}

/// Media w opisie Jingle: (dźwięk, obraz).
pub fn media_of(parent: &Element) -> (bool, bool) {
    let mut audio = false;
    let mut video = false;
    let check = |d: &Element, audio: &mut bool, video: &mut bool| match d.attr("media") {
        Some("audio") => *audio = true,
        Some("video") => *video = true,
        _ => {}
    };
    for c in parent.children() {
        if c.is("description", NS_RTP) {
            check(c, &mut audio, &mut video);
        }
        if let Some(d) = c.get_child("description", NS_RTP) {
            check(d, &mut audio, &mut video);
        }
    }
    (audio, video)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Oferta podobna do tej z przeglądarki (Chromium/WebKit): BUNDLE, dźwięk i obraz.
    const OFFER: &str = "v=0\r\n\
o=- 4611731400430051336 2 IN IP4 127.0.0.1\r\n\
s=-\r\n\
t=0 0\r\n\
a=group:BUNDLE 0 1\r\n\
a=extmap-allow-mixed\r\n\
a=msid-semantic: WMS stream\r\n\
m=audio 9 UDP/TLS/RTP/SAVPF 111 0\r\n\
c=IN IP4 0.0.0.0\r\n\
a=rtcp:9 IN IP4 0.0.0.0\r\n\
a=candidate:842163049 1 udp 1677729535 192.0.2.5 51472 typ srflx raddr 10.0.0.2 rport 51472 generation 0 network-id 1\r\n\
a=ice-ufrag:EsAw\r\n\
a=ice-pwd:P2uYro0UCOQ4zxjKXaWCBui1\r\n\
a=fingerprint:sha-256 D2:FA:0E:C3:22:59:5E:14:95:69:92:3D:13:B4:84:24:2C:C2:A2:C0:3E:FD:34:8E:5E:EA:6F:AF:52:CE:E6:0F\r\n\
a=setup:actpass\r\n\
a=mid:0\r\n\
a=extmap:1 urn:ietf:params:rtp-hdrext:ssrc-audio-level\r\n\
a=sendrecv\r\n\
a=msid:stream track-a\r\n\
a=rtcp-mux\r\n\
a=rtpmap:111 opus/48000/2\r\n\
a=rtcp-fb:111 transport-cc\r\n\
a=fmtp:111 minptime=10;useinbandfec=1\r\n\
a=rtpmap:0 PCMU/8000\r\n\
a=ssrc:3570614608 cname:4TOk42mSjXCkVIa6\r\n\
a=ssrc:3570614608 msid:stream track-a\r\n\
m=video 9 UDP/TLS/RTP/SAVPF 96 97\r\n\
c=IN IP4 0.0.0.0\r\n\
a=ice-ufrag:EsAw\r\n\
a=ice-pwd:P2uYro0UCOQ4zxjKXaWCBui1\r\n\
a=fingerprint:sha-256 D2:FA:0E:C3:22:59:5E:14:95:69:92:3D:13:B4:84:24:2C:C2:A2:C0:3E:FD:34:8E:5E:EA:6F:AF:52:CE:E6:0F\r\n\
a=setup:actpass\r\n\
a=mid:1\r\n\
a=recvonly\r\n\
a=rtcp-mux\r\n\
a=rtpmap:96 VP8/90000\r\n\
a=rtcp-fb:96 nack pli\r\n\
a=rtpmap:97 rtx/90000\r\n\
a=fmtp:97 apt=96\r\n\
a=ssrc-group:FID 1 2\r\n\
a=ssrc:1 cname:x\r\n\
a=ssrc:2 cname:x\r\n";

    fn jingle_of(contents: Vec<Element>, group: Option<Element>) -> Element {
        let mut j = attr(el("jingle", NS_JINGLE), "action", "session-initiate");
        if let Some(g) = group {
            j = j.append(g);
        }
        for c in contents {
            j = j.append(c);
        }
        j.build()
    }

    #[test]
    fn offer_round_trip_keeps_media() {
        let (contents, group) = sdp_to_jingle(OFFER, Role::Initiator).unwrap();
        assert_eq!(contents.len(), 2);
        let audio = &contents[0];
        assert_eq!(audio.attr("name"), Some("0"));
        assert_eq!(audio.attr("senders"), Some("both"));
        assert_eq!(
            contents[1].attr("senders"),
            Some("responder"),
            "recvonly u inicjatora"
        );
        let desc = audio.get_child("description", NS_RTP).unwrap();
        let opus = desc
            .children()
            .find(|c| c.attr("name") == Some("opus"))
            .unwrap();
        assert_eq!(opus.attr("clockrate"), Some("48000"));
        assert_eq!(opus.attr("channels"), Some("2"));
        assert_eq!(
            opus.children()
                .filter(|c| c.is("parameter", NS_RTP))
                .count(),
            2
        );
        let tr = audio.get_child("transport", NS_ICE).unwrap();
        assert_eq!(tr.attr("ufrag"), Some("EsAw"));
        let cand = tr.get_child("candidate", NS_ICE).unwrap();
        assert_eq!(cand.attr("type"), Some("srflx"));
        assert_eq!(cand.attr("rel-port"), Some("51472"));
        let j = jingle_of(contents, group);
        // SDP z treści inicjatora opisuje inicjatora: jego „recvonly” wraca jako recvonly.
        let sdp = jingle_to_sdp(&j, Role::Initiator).unwrap();
        for want in [
            "a=group:BUNDLE 0 1",
            "m=audio 9 UDP/TLS/RTP/SAVPF 111 0",
            "a=rtpmap:111 opus/48000/2",
            "a=fmtp:111 minptime=10;useinbandfec=1",
            "a=rtcp-fb:111 transport-cc",
            "a=rtcp-fb:96 nack pli",
            "a=fmtp:97 apt=96",
            "a=ice-ufrag:EsAw",
            "a=setup:actpass",
            "a=fingerprint:sha-256 D2:FA:0E",
            "a=candidate:842163049 1 udp 1677729535 192.0.2.5 51472 typ srflx raddr 10.0.0.2 rport 51472",
            "a=ssrc:3570614608 cname:4TOk42mSjXCkVIa6",
            "a=ssrc-group:FID 1 2",
            "a=extmap:1 urn:ietf:params:rtp-hdrext:ssrc-audio-level",
            "a=mid:1\r\na=recvonly",
            "a=rtcp-mux",
        ] {
            assert!(sdp.contains(want), "brak „{want}” w:\n{sdp}");
        }
    }

    #[test]
    fn hostile_values_cannot_inject_sdp_lines() {
        let j: Element = "<jingle xmlns='urn:xmpp:jingle:1' action='session-initiate' sid='s'>
          <content creator='initiator' name='a'>
            <description xmlns='urn:xmpp:jingle:apps:rtp:1' media='audio'>
              <payload-type id='111' name='opus&#10;a=evil' clockrate='48000'/>
              <payload-type id='0' name='PCMU' clockrate='8000'>
                <parameter name='x' value='1&#13;&#10;m=video 1 RTP 1'/>
              </payload-type>
              <payload-type id='999' name='zly'/>
            </description>
            <transport xmlns='urn:xmpp:jingle:transports:ice-udp:1' ufrag='u&#10;a=x' pwd='p'/>
          </content></jingle>"
            .parse()
            .unwrap();
        let sdp = jingle_to_sdp(&j, Role::Initiator).unwrap();
        assert!(!sdp.contains("evil") && !sdp.contains("m=video") && !sdp.contains("a=x"));
        assert!(
            sdp.contains("m=audio 9 UDP/TLS/RTP/SAVPF 111 0\r\n"),
            "{sdp}"
        );
        assert!(!sdp.contains("999"));
    }

    #[test]
    fn candidate_lines_round_trip() {
        let line = "candidate:1 1 UDP 2122260223 10.0.0.2 40000 typ host generation 0";
        let el = candidate_to_jingle(line, "c1").unwrap();
        assert_eq!(el.attr("protocol"), Some("udp"));
        assert_eq!(
            candidate_to_sdp(&el).unwrap(),
            "candidate:1 1 udp 2122260223 10.0.0.2 40000 typ host generation 0"
        );
        assert!(candidate_to_jingle("candidate:1 1 udp x 10.0.0.2 1 typ host", "c").is_none());
        assert!(candidate_to_jingle("nonsense", "c").is_none());
    }

    #[test]
    fn media_detection() {
        let (c, _) = sdp_to_jingle(OFFER, Role::Initiator).unwrap();
        assert_eq!(media_of(&jingle_of(c, None)), (true, true));
    }
}
