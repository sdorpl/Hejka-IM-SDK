//! Lista zablokowanych (XEP-0191): pobranie, blokowanie i odblokowanie, zmiany przysłane
//! przez serwer (także z innych zasobów konta).

use tokio_xmpp::jid::Jid;
use tokio_xmpp::minidom::Element;
use tokio_xmpp::parsers::blocking::{Block, BlocklistRequest, BlocklistResult, Unblock};
use tokio_xmpp::parsers::iq::Iq;
use tokio_xmpp::parsers::ns;

use super::{Pending, Session};
use crate::Event;

/// Najwięcej pozycji listy zablokowanych przyjmowanych od serwera i wysyłanych naraz.
pub(crate) const MAX_BLOCKED: usize = 10_000;

/// Adresy z listy: poprawne, bez powtórzeń, najwyżej [`MAX_BLOCKED`].
fn names(items: Vec<Jid>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for j in items.into_iter().take(MAX_BLOCKED) {
        let s = j.to_string();
        if !out.contains(&s) {
            out.push(s);
        }
    }
    out
}

impl Session {
    pub(super) async fn request_blocklist(&mut self, silent: bool) {
        let id = self.track(Pending::Blocklist(silent), None);
        self.send(Iq::from_get(id, BlocklistRequest)).await;
    }

    /// Blokuje (`block`) albo odblokowuje adresy. Adresy z okna – sprawdzane tutaj.
    pub(super) async fn set_blocked(&mut self, jids: &[String], block: bool) {
        let mut items = Vec::new();
        for j in jids.iter().take(MAX_BLOCKED) {
            match j.trim().parse::<Jid>() {
                Ok(jid) => items.push(jid),
                Err(_) => {
                    return self.emit(Event::Error(format!("Nieprawidłowy identyfikator: {j}")));
                }
            }
        }
        // Puste „unblock” odblokowałoby wszystkich – tego nie wysyłamy.
        if items.is_empty() {
            return;
        }
        let id = self.track(Pending::BlockSet, None);
        let iq = if block {
            Iq::from_set(id, Block { items })
        } else {
            Iq::from_set(id, Unblock { items })
        };
        self.send(iq).await;
    }

    pub(super) fn blocklist_result(&self, payload: Option<Element>) {
        match payload.map(BlocklistResult::try_from) {
            Some(Ok(list)) => self.emit(Event::Blocklist(names(list.items))),
            None => self.emit(Event::Blocklist(Vec::new())),
            Some(Err(_)) => self.emit(Event::Error(
                "Serwer przysłał błędną listę zablokowanych".into(),
            )),
        }
    }

    /// Zmiana listy od własnego serwera; `true` – rozpoznana (trzeba odpowiedzieć „result”).
    pub(super) fn blocklist_push(&self, payload: &Element) -> Option<bool> {
        if payload.is("block", ns::BLOCKING) {
            let b = Block::try_from(payload.clone()).ok()?;
            self.emit(Event::BlocklistChanged {
                blocked: names(b.items),
                unblocked: Vec::new(),
                all: false,
            });
            return Some(true);
        }
        if payload.is("unblock", ns::BLOCKING) {
            let u = Unblock::try_from(payload.clone()).ok()?;
            let all = u.items.is_empty();
            self.emit(Event::BlocklistChanged {
                blocked: Vec::new(),
                unblocked: names(u.items),
                all,
            });
            return Some(true);
        }
        None
    }
}
