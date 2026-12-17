//! Podsłuch bajtów strumienia XMPP pod warstwą `tokio-xmpp` – dla dwóch rzeczy, których
//! `StanzaStream` nie daje:
//!
//! - **Client State Indication (XEP-0352):** `StanzaStream` wysyła tylko strofy, a `<active/>`
//!   i `<inactive/>` to nonzy. Podsłuch wstawia je między elementy najwyższego poziomu
//!   (głębokość 1, poza znacznikiem), więc nigdy w środek strofy.
//! - **Konflikt zasobów:** błąd strumienia `conflict` (inne połączenie z tym samym zasobem)
//!   `tokio-xmpp` zapisuje tylko w logu i łączy się od nowa – oba programy wyrzucałyby się
//!   nawzajem bez końca. Podsłuch rozpoznaje błąd strumienia i zgłasza go łącznikowi, który
//!   kończy próby (jak AQQ-RS, `crates/aqq-xmpp/src/lib.rs`, MIT).
//!
//! Śledzenie głębokości jest proste, bo XML strumienia nie ma DTD: tekst nie zawiera `<`
//! (zawsze `&lt;`), a wartości atrybutów są w cudzysłowach. Nagłówek strumienia
//! (`<stream:stream>`) zawsze ustawia głębokość 1 – po restarcie strumienia (TLS, SASL) nowy
//! nagłówek przychodzi bez zamknięcia starego.

use std::io;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::task::{Context, Poll};

use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};

/// Najdłuższy przechwytywany błąd strumienia (dłuższy – ucinany; szukamy tylko warunku).
const MAX_CAPTURE: usize = 4096;

/// Stan wspólny podsłuchów jednego konta (kolejne połączenia) i sesji.
#[derive(Debug, Default)]
pub(crate) struct TapShared {
    /// Program „w tle” (CSI `inactive`).
    inactive: AtomicBool,
    /// Numer połączenia, w którym wolno wysyłać nonzy CSI (po związaniu zasobu, gdy serwer ogłasza
    /// CSI); 0 – w żadnym.
    armed: AtomicU64,
    /// Numer ostatnio otwartego połączenia.
    latest: AtomicU64,
    /// Serwer zakończył strumień błędem `conflict`.
    conflict: AtomicBool,
    /// Tekst serwera z tego błędu (`<text>`, może być pusty).
    conflict_text: Mutex<String>,
}

impl TapShared {
    /// Stan „w tle”; podsłuch wyśle nonzę przy najbliższej granicy elementów.
    pub fn set_inactive(&self, inactive: bool) {
        self.inactive.store(inactive, Ordering::Relaxed);
    }

    /// Zezwala na CSI w bieżącym połączeniu (`false` – wstrzymuje).
    pub fn arm(&self, on: bool) {
        let v = if on {
            self.latest.load(Ordering::Relaxed)
        } else {
            0
        };
        self.armed.store(v, Ordering::Relaxed);
    }

    /// Serwer zakończył strumień, bo inne połączenie użyło tego samego zasobu; zwraca tekst
    /// serwera z błędu (pusty, gdy go nie podał).
    pub fn take_conflict(&self) -> Option<String> {
        let text = std::mem::take(
            &mut *self
                .conflict_text
                .lock()
                .unwrap_or_else(PoisonError::into_inner),
        );
        self.conflict.swap(false, Ordering::Relaxed).then_some(text)
    }
}

/// Stan analizatora jednego kierunku.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
enum Lex {
    /// Tekst między znacznikami.
    #[default]
    Text,
    /// Po `<`, przed nazwą.
    Open,
    /// Nazwa znacznika otwierającego.
    Name,
    /// Znacznik zamykający `</…>`.
    Close,
    /// W znaczniku, poza atrybutem; `slash` – ostatni znak to `/`.
    Tag { slash: bool },
    /// Wartość atrybutu w cudzysłowie.
    Attr(u8),
    /// `<?…?>`, `<!--…-->`, `<![CDATA[…]]>` – do znaku `>` po podanym znaku (`?`, `-`, `]`).
    Skip(u8, bool),
}

/// Analizator jednego kierunku: głębokość elementów i (dla odbioru) błąd strumienia.
#[derive(Debug, Default)]
struct Scanner {
    lex: Lex,
    depth: u32,
    name: Vec<u8>,
    /// Przechwytywany element najwyższego poziomu (błąd strumienia).
    capture: Option<Vec<u8>>,
    /// Liczba nagłówków strumienia.
    headers: u32,
}

impl Scanner {
    /// Granica elementów najwyższego poziomu – można wstawić nonzę.
    fn at_boundary(&self) -> bool {
        self.lex == Lex::Text && self.depth == 1
    }

    /// Przetwarza bajty; zwraca przechwycone błędy strumienia.
    fn feed(&mut self, data: &[u8], mut on_error: impl FnMut(&[u8])) {
        for &b in data {
            if let Some(c) = &mut self.capture
                && c.len() < MAX_CAPTURE
            {
                c.push(b);
            }
            self.lex = match self.lex {
                Lex::Text if b == b'<' => Lex::Open,
                Lex::Text => Lex::Text,
                Lex::Open => match b {
                    b'/' => Lex::Close,
                    b'?' => Lex::Skip(b'?', false),
                    b'!' => Lex::Skip(b'-', false),
                    _ => {
                        self.name.clear();
                        self.name.push(b);
                        Lex::Name
                    }
                },
                Lex::Name => match b {
                    b'>' => {
                        self.start_tag(false, &mut on_error);
                        Lex::Text
                    }
                    b'/' => Lex::Tag { slash: true },
                    b if b.is_ascii_whitespace() => Lex::Tag { slash: false },
                    _ => {
                        if self.name.len() < 64 {
                            self.name.push(b);
                        }
                        Lex::Name
                    }
                },
                Lex::Tag { slash } => match b {
                    b'"' | b'\'' => Lex::Attr(b),
                    b'>' => {
                        self.start_tag(slash, &mut on_error);
                        Lex::Text
                    }
                    b'/' => Lex::Tag { slash: true },
                    _ => Lex::Tag { slash: false },
                },
                Lex::Attr(q) if b == q => Lex::Tag { slash: false },
                Lex::Attr(q) => Lex::Attr(q),
                Lex::Close if b == b'>' => {
                    self.depth = self.depth.saturating_sub(1);
                    if self.depth == 1 {
                        self.finish_capture(&mut on_error);
                    }
                    Lex::Text
                }
                Lex::Close => Lex::Close,
                // `<!` zaczyna komentarz albo CDATA – oba kończą się dwoma znakami i `>`;
                // wystarczy znak przed `>` (`-` albo `]`).
                Lex::Skip(end, seen) => match b {
                    b'>' if seen => Lex::Text,
                    b'[' if end == b'-' => Lex::Skip(b']', false),
                    _ => Lex::Skip(end, b == end),
                },
            };
        }
    }

    fn start_tag(&mut self, empty: bool, on_error: &mut impl FnMut(&[u8])) {
        let local = self
            .name
            .rsplit(|&c| c == b':')
            .next()
            .unwrap_or_default()
            .to_vec();
        if local == b"stream" {
            // Nagłówek strumienia (także po restarcie TLS/SASL) – zawsze poziom 1.
            self.depth = 1;
            self.headers += 1;
            self.capture = None;
            return;
        }
        if self.depth == 1 && local == b"error" {
            let mut c = Vec::with_capacity(256);
            c.push(b'<');
            c.extend_from_slice(&self.name);
            c.push(b' ');
            self.capture = Some(c);
        }
        if empty {
            if self.depth == 1 {
                self.finish_capture(on_error);
            }
        } else {
            self.depth += 1;
        }
    }

    fn finish_capture(&mut self, on_error: &mut impl FnMut(&[u8])) {
        if let Some(c) = self.capture.take() {
            on_error(&c);
        }
    }
}

/// Czy przechwycony błąd strumienia to konflikt zasobów (RFC 6120 §4.9.3.3).
fn is_conflict(error: &[u8]) -> bool {
    let text = String::from_utf8_lossy(error);
    text.contains("urn:ietf:params:xml:ns:xmpp-streams") && text.contains("<conflict")
}

/// Najdłuższy tekst serwera z błędu strumienia (znaki).
const MAX_ERROR_TEXT: usize = 256;

/// Tekst serwera (`<text>`) z przechwyconego błędu strumienia – obcy: bez znaków sterujących,
/// do [`MAX_ERROR_TEXT`] znaków; pusty, gdy go nie ma albo błąd nie jest poprawnym XML-em.
fn error_text(error: &[u8]) -> String {
    const NS: &str = "urn:ietf:params:xml:ns:xmpp-streams";
    let Ok(error) = std::str::from_utf8(error) else {
        return String::new();
    };
    // Przechwycenie zaczyna się od `<nazwa ` – bez atrybutów i `>` znacznika otwierającego
    // (zob. `start_tag`); dalej treść i znacznik zamykający. Sam znacznik składamy od nowa.
    let Some((name, rest)) = error.split_once(' ') else {
        return String::new();
    };
    let wrapped = format!(
        "<w xmlns='jabber:client' xmlns:stream='http://etherx.jabber.org/streams'>{name}>{rest}</w>"
    );
    let Ok(root) = wrapped.parse::<tokio_xmpp::minidom::Element>() else {
        return String::new();
    };
    root.children()
        .flat_map(|e| e.children())
        .find(|c| c.is("text", NS))
        .map(|t| {
            t.text()
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ")
                .chars()
                .filter(|c| !c.is_control())
                .take(MAX_ERROR_TEXT)
                .collect()
        })
        .unwrap_or_default()
}

/// Strumień z podsłuchem.
pub(crate) struct Tap<S> {
    inner: S,
    shared: Arc<TapShared>,
    /// Numer tego połączenia.
    epoch: u64,
    read: Scanner,
    write: Scanner,
    /// Stan CSI ostatnio wysłany w tym połączeniu (na początku – aktywny).
    sent_inactive: bool,
    /// Nonza w trakcie wysyłania.
    pending: Vec<u8>,
    /// Odebrane bajty gotowe dla warstwy wyżej.
    ready: std::collections::VecDeque<u8>,
    /// Wstrzymany znacznik najwyższego poziomu (do poprawki `<failed/>`).
    hold: Option<Vec<u8>>,
}

impl<S> Tap<S> {
    pub fn new(inner: S, shared: Arc<TapShared>) -> Self {
        let epoch = shared.latest.fetch_add(1, Ordering::Relaxed) + 1;
        Self {
            inner,
            shared,
            epoch,
            read: Scanner::default(),
            write: Scanner::default(),
            sent_inactive: false,
            pending: Vec::new(),
            ready: Default::default(),
            hold: None,
        }
    }

    /// Nonza CSI do wysłania teraz (granica elementów, zgoda sesji, zmiana stanu).
    fn queue_csi(&mut self) {
        if !self.pending.is_empty()
            || !self.write.at_boundary()
            || self.shared.armed.load(Ordering::Relaxed) != self.epoch
        {
            return;
        }
        let want = self.shared.inactive.load(Ordering::Relaxed);
        if want != self.sent_inactive {
            self.sent_inactive = want;
            self.pending = if want {
                b"<inactive xmlns='urn:xmpp:csi:0'/>".to_vec()
            } else {
                b"<active xmlns='urn:xmpp:csi:0'/>".to_vec()
            };
        }
    }
}

impl<S: AsyncWrite + Unpin> Tap<S> {
    /// Dopisuje zaległą nonzę; `Ready(Ok)` – nic nie zalega.
    fn poll_pending(&mut self, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        while !self.pending.is_empty() {
            match Pin::new(&mut self.inner).poll_write(cx, &self.pending) {
                Poll::Ready(Ok(0)) => return Poll::Ready(Err(io::ErrorKind::WriteZero.into())),
                Poll::Ready(Ok(n)) => {
                    self.pending.drain(..n);
                }
                Poll::Ready(Err(e)) => return Poll::Ready(Err(e)),
                Poll::Pending => return Poll::Pending,
            }
        }
        Poll::Ready(Ok(()))
    }
}

impl<S> Tap<S> {
    /// Analizuje odebrane bajty: błąd strumienia, poprawka `<failed/>`.
    fn take_in(&mut self, data: &[u8]) {
        let shared = self.shared.clone();
        for &b in data {
            let top_tag_start = self.read.lex == Lex::Text && self.read.depth == 1 && b == b'<';
            self.read.feed(&[b], |err| {
                if is_conflict(err) {
                    *shared
                        .conflict_text
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner) = error_text(err);
                    shared.conflict.store(true, Ordering::Relaxed);
                }
            });
            if top_tag_start {
                self.hold = Some(Vec::with_capacity(64));
            }
            let Some(hold) = &mut self.hold else {
                self.ready.push_back(b);
                continue;
            };
            hold.push(b);
            let in_tag = matches!(
                self.read.lex,
                Lex::Open | Lex::Name | Lex::Tag { .. } | Lex::Attr(_)
            );
            let failed = self.read.name.rsplit(|&c| c == b':').next() == Some(b"failed".as_slice());
            if in_tag
                && (self.read.lex == Lex::Open || self.read.lex == Lex::Name || failed)
                && hold.len() < MAX_CAPTURE
            {
                continue; // znacznik jeszcze niepełny albo to `<failed>` – czekamy
            }
            let mut hold = self.hold.take().unwrap_or_default();
            if failed && !in_tag {
                fix_failed(&mut hold);
            }
            self.ready.extend(hold);
        }
    }
}

/// `tokio-xmpp` 6.0 odrzuca `<failed/>` Stream Management bez atrybutu `h` (w XEP-0198 jest
/// opcjonalny; serwery go pomijają, gdy sesja wygasła) i zrywa połączenie – a potem w kółko
/// próbuje wznowić nieistniejącą sesję. Dopisujemy `h='0'`; biblioteka używa go tylko jako
/// wskazówki („only an optimization”).
fn fix_failed(tag: &mut Vec<u8>) {
    let text = String::from_utf8_lossy(tag);
    if !text.contains("urn:xmpp:sm:3") {
        return;
    }
    let has_h = text
        .split(|c: char| c.is_ascii_whitespace())
        .any(|part| part.starts_with("h=") || part.starts_with("h ="));
    if has_h {
        return;
    }
    // Za nazwą znacznika (`<failed` albo `<prefiks:failed`).
    let name_end = tag
        .iter()
        .position(|&c| c.is_ascii_whitespace() || c == b'/' || c == b'>')
        .unwrap_or(tag.len());
    tag.splice(name_end..name_end, b" h='0'".iter().copied());
}

impl<S: AsyncRead + Unpin> AsyncRead for Tap<S> {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        let this = &mut *self;
        while this.ready.is_empty() {
            let mut chunk = [0u8; 4096];
            let mut rb = ReadBuf::new(&mut chunk);
            match Pin::new(&mut this.inner).poll_read(cx, &mut rb) {
                Poll::Ready(Ok(())) if rb.filled().is_empty() => {
                    // Koniec strumienia – wstrzymany kawałek idzie dalej bez zmian.
                    if let Some(hold) = this.hold.take() {
                        this.ready.extend(hold);
                    }
                    if this.ready.is_empty() {
                        return Poll::Ready(Ok(()));
                    }
                }
                Poll::Ready(Ok(())) => {
                    let data = rb.filled().to_vec();
                    this.take_in(&data);
                }
                other => return other,
            }
        }
        let n = this.ready.len().min(buf.remaining());
        let (a, b) = this.ready.as_slices();
        let first = a.len().min(n);
        buf.put_slice(&a[..first]);
        buf.put_slice(&b[..n - first]);
        this.ready.drain(..n);
        Poll::Ready(Ok(()))
    }
}

impl<S: AsyncWrite + Unpin> AsyncWrite for Tap<S> {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        self.queue_csi();
        match self.poll_pending(cx) {
            Poll::Ready(Ok(())) => {}
            Poll::Ready(Err(e)) => return Poll::Ready(Err(e)),
            Poll::Pending => return Poll::Pending,
        }
        let r = Pin::new(&mut self.inner).poll_write(cx, buf);
        if let Poll::Ready(Ok(n)) = r {
            self.write.feed(&buf[..n], |_| {});
        }
        r
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        self.queue_csi();
        match self.poll_pending(cx) {
            Poll::Ready(Ok(())) => Pin::new(&mut self.inner).poll_flush(cx),
            other => other,
        }
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.inner).poll_shutdown(cx)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    fn scan(data: &str) -> (Scanner, Vec<String>) {
        let mut s = Scanner::default();
        let mut errors = Vec::new();
        // Po jednym bajcie – granice odczytu w dowolnym miejscu.
        for b in data.as_bytes() {
            s.feed(&[*b], |e| {
                errors.push(String::from_utf8_lossy(e).into_owned())
            });
        }
        (s, errors)
    }

    #[test]
    fn depth_follows_elements_and_stream_restarts() {
        let (s, _) = scan("<?xml version='1.0'?><stream:stream xmlns='jabber:client' to='a'>");
        assert!(s.at_boundary());
        let (s, _) = scan("<stream:stream><message to='x>y' a=\"/>\"><body>a > b &lt; c</body>");
        assert!(!s.at_boundary());
        assert_eq!(s.depth, 2);
        let (s, _) = scan("<stream:stream><message><body>x</body></message><presence/>");
        assert!(s.at_boundary());
        // Restart po SASL: nowy nagłówek bez zamknięcia starego.
        let (s, _) = scan("<stream:stream><a/><stream:stream xmlns:stream='s'><b>");
        assert_eq!((s.depth, s.headers), (2, 2));
        let (s, _) = scan("<stream:stream><m><!-- <x> --><![CDATA[ <y> ]]></m>");
        assert!(s.at_boundary());
    }

    #[test]
    fn stream_conflict_is_recognised_only_at_top_level() {
        let conflict = "<stream:stream><stream:error><conflict \
            xmlns='urn:ietf:params:xml:ns:xmpp-streams'/></stream:error>";
        let (_, errors) = scan(conflict);
        assert_eq!(errors.len(), 1);
        assert!(is_conflict(errors[0].as_bytes()), "{errors:?}");
        // Ten sam element wewnątrz wiadomości (obca treść) – nie jest błędem strumienia.
        let nested = "<stream:stream><message><error><conflict \
            xmlns='urn:ietf:params:xml:ns:xmpp-streams'/></error></message>";
        assert!(scan(nested).1.is_empty());
        // Inny błąd strumienia – przechwycony, ale to nie konflikt.
        let other = "<stream:stream><stream:error><system-shutdown \
            xmlns='urn:ietf:params:xml:ns:xmpp-streams'/></stream:error>";
        let (_, errors) = scan(other);
        assert!(!is_conflict(errors[0].as_bytes()));
    }

    #[test]
    fn conflict_text_is_taken_from_the_server_and_cleaned() {
        let with_text = "<stream:stream><stream:error><conflict \
            xmlns='urn:ietf:params:xml:ns:xmpp-streams'/><text \
            xmlns='urn:ietf:params:xml:ns:xmpp-streams' xml:lang='en'>Replaced by\n new \
            connection &amp; more</text></stream:error>";
        let (_, errors) = scan(with_text);
        assert_eq!(
            error_text(errors[0].as_bytes()),
            "Replaced by new connection & more"
        );
        // Bez tekstu, z obcym elementem `text` i ucięty (niepoprawny XML) – pusty.
        let (_, errors) = scan(
            "<stream:stream><stream:error><conflict \
             xmlns='urn:ietf:params:xml:ns:xmpp-streams'/><text>obcy</text></stream:error>",
        );
        assert_eq!(error_text(errors[0].as_bytes()), "");
        assert_eq!(error_text(b"<stream:error><text"), "");
        // Za długi – przycięty.
        let long = format!(
            "<stream:stream><stream:error><text xmlns='urn:ietf:params:xml:ns:xmpp-streams'>\
             {}</text></stream:error>",
            "x".repeat(1000)
        );
        let (_, errors) = scan(&long);
        assert_eq!(
            error_text(errors[0].as_bytes()).chars().count(),
            MAX_ERROR_TEXT
        );
    }

    #[tokio::test]
    async fn csi_is_inserted_between_top_level_elements_only_when_armed() {
        let (a, mut b) = tokio::io::duplex(4096);
        let shared = Arc::new(TapShared::default());
        let mut tap = Tap::new(a, shared.clone());
        tap.write_all(b"<stream:stream>").await.unwrap();
        shared.set_inactive(true);
        // Bez zgody sesji (przed związaniem zasobu) – nic.
        tap.write_all(b"<iq/>").await.unwrap();
        shared.arm(true);
        // Najbliższa granica – przed kolejną strofą.
        tap.write_all(b"<message><body>").await.unwrap();
        // W środku strofy – czeka na jej koniec.
        shared.set_inactive(false);
        tap.write_all(b"x</body></message>").await.unwrap();
        tap.write_all(b"<presence/>").await.unwrap();
        tap.flush().await.unwrap();
        drop(tap);
        let mut out = String::new();
        b.read_to_string(&mut out).await.unwrap();
        assert_eq!(
            out,
            "<stream:stream><iq/><inactive xmlns='urn:xmpp:csi:0'/><message><body>x</body>\
             </message><active xmlns='urn:xmpp:csi:0'/><presence/>"
        );
    }

    #[tokio::test]
    async fn read_side_reports_conflict() {
        let (a, mut b) = tokio::io::duplex(4096);
        let shared = Arc::new(TapShared::default());
        let mut tap = Tap::new(a, shared.clone());
        b.write_all(
            b"<stream:stream><stream:error><conflict xmlns='urn:ietf:params:xml:ns:xmpp-streams'/>\
              </stream:error></stream:stream>",
        )
        .await
        .unwrap();
        drop(b);
        let mut sink = Vec::new();
        tap.read_to_end(&mut sink).await.unwrap();
        assert_eq!(shared.take_conflict().as_deref(), Some(""));
        assert_eq!(shared.take_conflict(), None);
    }

    #[tokio::test]
    async fn failed_without_h_gets_h_and_other_bytes_pass_unchanged() {
        let input = "<stream:stream><message a='>'><body>failed &lt;failed&gt;</body></message>\
            <failed xmlns='urn:xmpp:sm:3'><item-not-found \
            xmlns='urn:ietf:params:xml:ns:xmpp-stanzas'/></failed>\
            <failed xmlns='urn:xmpp:sm:3' h='7'/><a xmlns='urn:xmpp:sm:3' h='1'/>";
        let (a, mut b) = tokio::io::duplex(64);
        let mut tap = Tap::new(a, Arc::new(TapShared::default()));
        let writer = tokio::spawn(async move {
            // Po kilka bajtów – znacznik `<failed>` rozcięty między odczytami.
            for chunk in input.as_bytes().chunks(5) {
                b.write_all(chunk).await.unwrap();
            }
        });
        let mut out = String::new();
        tap.read_to_string(&mut out).await.unwrap();
        writer.await.unwrap();
        assert_eq!(
            out,
            "<stream:stream><message a='>'><body>failed &lt;failed&gt;</body></message>\
             <failed h='0' xmlns='urn:xmpp:sm:3'><item-not-found \
             xmlns='urn:ietf:params:xml:ns:xmpp-stanzas'/></failed>\
             <failed xmlns='urn:xmpp:sm:3' h='7'/><a xmlns='urn:xmpp:sm:3' h='1'/>"
        );
    }
}
