//! Archiwum wiadomości na serwerze (MAM, XEP-0313) i stałe identyfikatory wiadomości
//! (XEP-0359). Po zalogowaniu aplikacja prosi o wiadomości od ostatniego punktu synchronizacji;
//! sesja pobiera je stronami (RSM, XEP-0059) i oddaje jako [`Event::ArchivedMessage`] – aplikacja
//! dopisuje do archiwum lokalnego tylko te, których jeszcze nie ma (po identyfikatorach).
//!
//! Wyniki to obce dane: przyjmujemy je tylko od własnego konta (albo bez nadawcy), tylko dla
//! bieżącego zapytania (`queryid`), z limitem stron.

use tokio_xmpp::jid::BareJid;
use tokio_xmpp::minidom::Element;
use tokio_xmpp::parsers::data_forms::{DataForm, DataFormType, Field};
use tokio_xmpp::parsers::iq::Iq;
use tokio_xmpp::parsers::mam::{Fin, Query, QueryId, Result_};
use tokio_xmpp::parsers::message::{Message, MessageType};
use tokio_xmpp::parsers::rsm::SetQuery;
use tokio_xmpp::parsers::stanza_error::{DefinedCondition, StanzaError};
use tokio_xmpp::parsers::stanza_id::{OriginId, StanzaId};

use super::{Pending, Session, message_body};
use crate::{Event, MessageIds};

/// Przestrzeń nazw MAM.
pub(crate) const NS_MAM: &str = "urn:xmpp:mam:2";
/// Przestrzeń nazw stałych identyfikatorów (XEP-0359).
pub(crate) const NS_SID: &str = "urn:xmpp:sid:0";
/// Wiadomości na stronę.
pub(crate) const PAGE: usize = 100;
/// Najwięcej stron jednej synchronizacji (reszta – przy następnym połączeniu).
pub(crate) const MAX_PAGES: u32 = 20;
/// Pierwsza synchronizacja (bez zapamiętanego punktu) – wiadomości z tylu ostatnich dni.
pub(crate) const FIRST_SYNC_DAYS: i64 = 14;
/// Najdłuższy przyjmowany identyfikator.
const MAX_ID: usize = 128;

/// Trwająca synchronizacja.
pub(super) struct Sync {
    queryid: String,
    pages: u32,
    /// Ostatni identyfikator archiwum (punkt, od którego zacznie następna synchronizacja).
    last: Option<String>,
    /// Zapytanie od punktu – przy nieznanym punkcie zaczynamy od daty.
    after: Option<String>,
}

/// Stały identyfikator z sieci: 1–128 znaków drukowalnych ASCII bez spacji.
pub(crate) fn valid_stable_id(id: &str) -> bool {
    (1..=MAX_ID).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_graphic())
}

/// Identyfikatory wiadomości: `sid` – nadany przez serwer konta `me` (tylko `by` = nasze konto,
/// XEP-0359 §5: inaczej nadawca podsunąłby cudzy identyfikator), `mid` – nadawcy.
pub(super) fn ids_of(m: &Message, me: &BareJid) -> MessageIds {
    let sid = m
        .payloads
        .iter()
        .filter(|p| p.is("stanza-id", NS_SID))
        .filter_map(|p| StanzaId::try_from(p.clone()).ok())
        .find(|s| s.by == *me)
        .map(|s| s.id)
        .filter(|id| valid_stable_id(id))
        .unwrap_or_default();
    let mid = m
        .payloads
        .iter()
        .find(|p| p.is("origin-id", NS_SID))
        .and_then(|p| OriginId::try_from(p.clone()).ok())
        .map(|o| o.id)
        .or_else(|| m.id.as_ref().map(|i| i.0.clone()))
        .filter(|id| valid_stable_id(id))
        .unwrap_or_default();
    MessageIds { sid, mid }
}

impl Session {
    /// Zaczyna synchronizację od punktu `after` (identyfikator archiwum serwera); bez punktu –
    /// od [`FIRST_SYNC_DAYS`] dni wstecz. Trwająca synchronizacja – nic.
    pub(super) async fn sync_archive(&mut self, after: Option<String>) {
        if self.mam.is_some() || !self.online {
            return;
        }
        let after = after.filter(|a| valid_stable_id(a));
        let queryid = self.new_id();
        self.mam = Some(Sync {
            queryid,
            pages: 0,
            last: after.clone(),
            after,
        });
        self.mam_page().await;
    }

    async fn mam_page(&mut self) {
        let Some(sync) = self.mam.as_mut() else {
            return;
        };
        sync.pages += 1;
        let mut fields = Vec::new();
        if sync.last.is_none() {
            let start = chrono::Utc::now() - chrono::Duration::days(FIRST_SYNC_DAYS);
            fields.push(Field::text_single(
                "start",
                &start.to_rfc3339_opts(chrono::SecondsFormat::Secs, true),
            ));
        }
        let query = Query {
            queryid: Some(QueryId(sync.queryid.clone())),
            node: None,
            form: Some(DataForm::new(DataFormType::Submit, NS_MAM, fields)),
            set: Some(SetQuery {
                max: Some(PAGE),
                after: sync.last.clone(),
                before: None,
                index: None,
            }),
            flip_page: false,
        };
        let id = self.track(Pending::Mam, None);
        self.send(Iq::from_set(id, query)).await;
    }

    /// Wynik z archiwum (`<result>` w wiadomości od serwera). `true` – wiadomość obsłużona.
    pub(super) fn mam_message_in(&mut self, m: &Message) -> bool {
        let Some(el) = m.payloads.iter().find(|p| p.is("result", NS_MAM)) else {
            return false;
        };
        // Tylko od własnego konta – inaczej ktoś podsunąłby „historię”.
        let trusted = m
            .from
            .as_ref()
            .is_none_or(|f| f.resource().is_none() && f.to_bare() == self.me);
        let Some(sync) = self.mam.as_ref() else {
            return true;
        };
        if !trusted {
            return true;
        }
        let Ok(result) = Result_::try_from(el.clone()) else {
            return true;
        };
        if result.queryid.as_ref().map(|q| q.0.as_str()) != Some(sync.queryid.as_str())
            || !valid_stable_id(&result.id)
        {
            return true;
        }
        if let Some(sync) = self.mam.as_mut() {
            sync.last = Some(result.id.clone());
        }
        let time = result
            .forwarded
            .delay
            .as_ref()
            .map(|d| d.stamp.0.timestamp());
        let inner = result.forwarded.message;
        self.archived(inner, result.id, time);
        true
    }

    fn archived(&self, m: Message, archive_id: String, time: Option<i64>) {
        if !matches!(m.type_, MessageType::Chat | MessageType::Normal) {
            return; // pokoje mają własne archiwum; nagłówki i błędy – pomijamy
        }
        let (Some(from), Some(to)) = (m.from.as_ref(), m.to.as_ref()) else {
            return;
        };
        let outgoing = from.to_bare() == self.me;
        let peer = if outgoing { to } else { from };
        if peer.to_bare() == self.me {
            return; // między własnymi połączeniami
        }
        let Some((body, _)) = message_body(&m) else {
            return;
        };
        let now = chrono::Utc::now().timestamp();
        let Some(time) = time.filter(|t| *t <= now + super::MAX_CLOCK_SKEW) else {
            return;
        };
        let resource = if outgoing {
            String::new()
        } else {
            peer.resource()
                .map(|r| hejka_core::contact::clean_text(r.as_str(), 256))
                .unwrap_or_default()
        };
        let mut ids = ids_of(&m, &self.me);
        ids.sid = archive_id;
        self.emit(Event::ArchivedMessage {
            peer: self.peer_of(peer),
            incoming: !outgoing,
            resource,
            body,
            time: time.min(now),
            ids,
        });
    }

    /// Koniec strony: kolejna strona albo koniec synchronizacji.
    pub(super) async fn mam_result(&mut self, payload: Option<Element>) {
        let fin = payload.and_then(|p| Fin::try_from(p).ok());
        let complete = fin.as_ref().is_none_or(|f| f.complete);
        if let (Some(sync), Some(last)) = (
            self.mam.as_mut(),
            fin.and_then(|f| f.set.last).filter(|l| valid_stable_id(l)),
        ) {
            sync.last = Some(last);
        }
        let more = self.mam.as_ref().is_some_and(|s| s.pages < MAX_PAGES);
        if !complete && more {
            return self.mam_page().await;
        }
        if let Some(sync) = self.mam.take() {
            self.emit(Event::ArchiveSynced {
                last: sync.last,
                ok: true,
            });
        }
    }

    /// Błąd zapytania: nieznany punkt (archiwum wyczyszczone) – od daty; inny – koniec bez punktu
    /// (serwer bez MAM).
    pub(super) async fn mam_error(&mut self, error: &StanzaError) {
        let Some(sync) = self.mam.take() else {
            return;
        };
        if sync.after.is_some() && error.defined_condition == DefinedCondition::ItemNotFound {
            return self.sync_archive(None).await;
        }
        self.emit(Event::ArchiveSynced {
            last: sync.after,
            ok: false,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stable_ids_are_checked() {
        assert!(valid_stable_id("2f3a-77_x.y=+/"));
        for bad in ["", "a b", "zł", &"x".repeat(129)] {
            assert!(!valid_stable_id(bad), "{bad}");
        }
    }

    #[test]
    fn stanza_id_only_from_own_account() {
        let me: BareJid = "jan@x.pl".parse().unwrap();
        let parse = |xml: &str| -> Message { xml.parse::<Element>().unwrap().try_into().unwrap() };
        let m = parse(
            "<message xmlns='jabber:client' id='m1'>\
             <stanza-id xmlns='urn:xmpp:sid:0' id='obcy' by='ola@x.pl'/>\
             <stanza-id xmlns='urn:xmpp:sid:0' id='nasz' by='jan@x.pl'/></message>",
        );
        let ids = ids_of(&m, &me);
        assert_eq!((ids.sid.as_str(), ids.mid.as_str()), ("nasz", "m1"));
        // `origin-id` ma pierwszeństwo przed `id` strofy; sam obcy `stanza-id` – bez `sid`.
        let m = parse(
            "<message xmlns='jabber:client' id='m1'>\
             <origin-id xmlns='urn:xmpp:sid:0' id='o1'/>\
             <stanza-id xmlns='urn:xmpp:sid:0' id='obcy' by='ola@x.pl'/></message>",
        );
        let ids = ids_of(&m, &me);
        assert_eq!((ids.sid.as_str(), ids.mid.as_str()), ("", "o1"));
    }
}
