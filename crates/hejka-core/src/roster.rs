//! Wspólna lista kontaktów wszystkich kont: wpisy z serwerów, stany zasobów i widok listy
//! (grupy, liczniki, sortowanie, filtr szukajki) – według listy kontaktów wzoru.

use std::cmp::Ordering;
use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::account::AccountId;
use crate::contact::{Availability, Contact, Subscription};

/// Grupa kontaktów bez grupy na serwerze.
pub const DEFAULT_GROUP: &str = "Kontakty";
/// Najwięcej zasobów jednego kontaktu (ochrona przed zalewem obecności).
pub const MAX_RESOURCES: usize = 32;

/// Klucz sortowania kontaktów (okno sortowania).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SortKey {
    /// Najpierw dostępni (według stanu).
    Status,
    /// Alfabetycznie według nazwy.
    Name,
}

/// Kolejność stanów na liście: dostępni na górze, niedostępni na dole.
pub fn availability_rank(a: Availability) -> u8 {
    match a {
        Availability::Chatty => 0,
        Availability::Available => 1,
        Availability::Away => 2,
        Availability::Busy => 3,
        Availability::ExtendedAway => 4,
        Availability::Invisible | Availability::Unavailable => 5,
    }
}

/// Utwór, którego słucha kontakt (XEP-0118) – do listy („słucha …”) i dymka.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct NowPlaying {
    /// „Wykonawca – tytuł” (albo jedno z nich).
    pub title: String,
    /// Album albo inne źródło; puste – brak.
    pub source: String,
    /// Czas trwania w sekundach.
    pub length: Option<u16>,
}

impl NowPlaying {
    pub fn new(artist: &str, title: &str, source: &str, length: Option<u16>) -> Self {
        let title = match (artist.is_empty(), title.is_empty()) {
            (false, false) => format!("{artist} – {title}"),
            (false, true) => artist.to_owned(),
            _ => title.to_owned(),
        };
        Self {
            title,
            source: source.to_owned(),
            length,
        }
    }
}

#[derive(Clone, Debug)]
struct Entry {
    account: AccountId,
    contact: Contact,
    /// Zasób → (stan, opis, priorytet obecności).
    resources: BTreeMap<String, (Availability, String, i8)>,
    /// Pseudonim opublikowany przez kontakt (XEP-0172) – nazwa, gdy lista jej nie podaje.
    nick: Option<String>,
    /// Słuchany utwór; znika, gdy kontakt się rozłącza.
    tune: Option<NowPlaying>,
}

impl Entry {
    /// Stan kontaktu: najlepszy spośród zasobów.
    fn presence(&self) -> (Availability, &str) {
        self.resources
            .values()
            .min_by_key(|(a, _, _)| availability_rank(*a))
            .map(|(a, s, _)| (*a, s.as_str()))
            .unwrap_or((Availability::Unavailable, ""))
    }

    fn display_name(&self) -> &str {
        self.contact
            .name
            .as_deref()
            .or(self.nick.as_deref())
            .unwrap_or(&self.contact.jid)
    }

    fn groups(&self) -> Vec<&str> {
        if self.contact.groups.is_empty() {
            vec![DEFAULT_GROUP]
        } else {
            self.contact.groups.iter().map(String::as_str).collect()
        }
    }
}

/// Lista kontaktów wszystkich kont.
#[derive(Clone, Debug, Default)]
pub struct RosterModel {
    entries: Vec<Entry>,
}

/// Kontakt w widoku listy.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ContactView {
    pub account: u32,
    pub jid: String,
    pub name: String,
    pub availability: Availability,
    pub status: String,
    pub groups: Vec<String>,
    pub subscription: Subscription,
    pub pending_out: bool,
    /// Oznaczenia: VIP, zawsze widoczny, „Daj mi znać”.
    pub vip: bool,
    pub always_visible: bool,
    pub notify_online: bool,
    /// Słuchany utwór (XEP-0118).
    pub tune: Option<NowPlaying>,
    /// Nieprzeczytane wiadomości od kontaktu (etap 11).
    pub unread: u32,
}

/// Grupa w widoku listy: „Nazwa (dostępni/wszyscy)”.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct GroupView {
    pub name: String,
    pub online: usize,
    pub total: usize,
    pub collapsed: bool,
    /// Tylko dostępne kontakty (przełącznik w nagłówku grupy); licznik się nie zmienia.
    pub online_only: bool,
    pub contacts: Vec<ContactView>,
    /// Suma nieprzeczytanych kontaktów grupy (nagłówek).
    pub unread: u32,
}

/// Ustawienia widoku listy.
#[derive(Clone, Debug, Default)]
pub struct ViewOptions<'a> {
    pub show_offline: bool,
    pub sort: &'a [SortKey],
    /// Grupy na szczycie listy, w tej kolejności.
    pub group_order: &'a [String],
    pub collapsed: &'a [String],
    /// Grupy, w których widać tylko dostępne kontakty (i „zawsze widocznych”).
    pub online_groups: &'a [String],
    /// Grupy bez kontaktów dodane przez użytkownika (serwer XMPP ich nie przechowuje).
    pub extra_groups: &'a [String],
    /// Tekst szukajki: pokazuje pasujących (także niedostępnych), ukrywa puste grupy.
    pub filter: Option<&'a str>,
    /// Oznaczone kontakty (adresy małymi literami): VIP – na górze grupy, zawsze widoczni –
    /// także przy ukrywaniu niedostępnych, „Daj mi znać”.
    pub vip: &'a [String],
    pub always_visible: &'a [String],
    pub notify_online: &'a [String],
    /// Nieprzeczytane według (konto, adres) – znak na liście, suma w nagłówku grupy.
    pub unread: Option<&'a BTreeMap<(u32, String), u32>>,
    /// Konta, których kontakty idą do jednej grupy (etap 12a – sieci z dodatków): konto → nazwa grupy.
    pub account_groups: Option<&'a BTreeMap<u32, String>>,
}

impl RosterModel {
    fn find(&self, account: AccountId, jid: &str) -> Option<usize> {
        self.entries
            .iter()
            .position(|e| e.account == account && e.contact.jid == jid)
    }

    /// Kontakt danego konta.
    pub fn get(&self, account: AccountId, jid: &str) -> Option<&Contact> {
        self.find(account, jid).map(|i| &self.entries[i].contact)
    }

    /// Kontakty jednego konta (w kolejności listy).
    pub fn contacts(&self, account: AccountId) -> Vec<Contact> {
        self.entries
            .iter()
            .filter(|e| e.account == account)
            .map(|e| e.contact.clone())
            .collect()
    }

    /// Konto, do którego należy kontakt (pierwsze, gdy jest na kilku).
    pub fn account_of(&self, jid: &str) -> Option<AccountId> {
        self.entries
            .iter()
            .find(|e| e.contact.jid == jid)
            .map(|e| e.account)
    }

    /// Stan i opis kontaktu.
    pub fn presence(&self, account: AccountId, jid: &str) -> (Availability, String) {
        self.find(account, jid)
            .map(|i| {
                let (a, s) = self.entries[i].presence();
                (a, s.to_owned())
            })
            .unwrap_or((Availability::Unavailable, String::new()))
    }

    /// Dostępne zasoby kontaktu (zasób, stan, opis, priorytet): najwyższy priorytet pierwszy
    /// (domyślny zasób – jak menu zasobów wzoru), przy równym – lepszy stan, potem nazwa.
    pub fn resources(
        &self,
        account: AccountId,
        jid: &str,
    ) -> Vec<(String, Availability, String, i8)> {
        let Some(i) = self.find(account, jid) else {
            return Vec::new();
        };
        let mut v: Vec<(String, Availability, String, i8)> = self.entries[i]
            .resources
            .iter()
            .filter(|(_, (a, _, _))| *a != Availability::Unavailable)
            .map(|(r, (a, s, p))| (r.clone(), *a, s.clone(), *p))
            .collect();
        v.sort_by(|x, y| {
            y.3.cmp(&x.3)
                .then(availability_rank(x.1).cmp(&availability_rank(y.1)))
                .then(x.0.cmp(&y.0))
        });
        v
    }

    /// Nazwa do wyświetlenia (nazwa z listy albo adres).
    pub fn display_name(&self, account: AccountId, jid: &str) -> String {
        self.find(account, jid)
            .map(|i| self.entries[i].display_name().to_owned())
            .unwrap_or_else(|| jid.to_owned())
    }

    /// Wszystkie nazwy grup (z kontaktów), bez powtórzeń, alfabetycznie.
    pub fn groups(&self) -> Vec<String> {
        let mut all: Vec<String> = self
            .entries
            .iter()
            .flat_map(|e| {
                e.groups()
                    .into_iter()
                    .map(str::to_owned)
                    .collect::<Vec<_>>()
            })
            .collect();
        all.sort_by_key(|g| g.to_lowercase());
        all.dedup();
        all
    }

    /// Kontakty danej grupy (dla wiadomości do grupy i zmiany nazwy grupy).
    pub fn members(&self, group: &str) -> Vec<(AccountId, Contact)> {
        self.entries
            .iter()
            .filter(|e| e.groups().contains(&group))
            .map(|e| (e.account, e.contact.clone()))
            .collect()
    }

    /// Pełna lista konta po zalogowaniu. Stany zasobów kontaktów, które zostają, są zachowane.
    pub fn replace(&mut self, account: AccountId, contacts: Vec<Contact>) {
        let mut old: Vec<Entry> = Vec::new();
        self.entries.retain(|e| {
            if e.account == account {
                old.push(e.clone());
                false
            } else {
                true
            }
        });
        for c in contacts.into_iter().take(crate::contact::MAX_CONTACTS) {
            if self.find(account, &c.jid).is_some() {
                continue;
            }
            let prev = old.iter().find(|o| o.contact.jid == c.jid);
            let resources = prev.map(|o| o.resources.clone()).unwrap_or_default();
            self.entries.push(Entry {
                account,
                contact: c,
                resources,
                nick: prev.and_then(|o| o.nick.clone()),
                tune: prev.and_then(|o| o.tune.clone()),
            });
        }
    }

    /// Zmiana jednego wpisu (dodanie albo aktualizacja).
    pub fn upsert(&mut self, account: AccountId, contact: Contact) {
        match self.find(account, &contact.jid) {
            Some(i) => self.entries[i].contact = contact,
            None => {
                let count = self.entries.iter().filter(|e| e.account == account).count();
                if count < crate::contact::MAX_CONTACTS {
                    let resources = BTreeMap::new();
                    self.entries.push(Entry {
                        account,
                        contact,
                        resources,
                        nick: None,
                        tune: None,
                    });
                }
            }
        }
    }

    pub fn remove(&mut self, account: AccountId, jid: &str) -> bool {
        let before = self.entries.len();
        self.entries
            .retain(|e| !(e.account == account && e.contact.jid == jid));
        before != self.entries.len()
    }

    /// Stan jednego zasobu (z priorytetem obecności). Obecność kontaktów spoza listy jest
    /// pomijana. Zwraca `true`, gdy coś się zmieniło.
    pub fn set_presence(
        &mut self,
        account: AccountId,
        jid: &str,
        resource: &str,
        availability: Availability,
        status: &str,
        priority: i8,
    ) -> bool {
        let Some(i) = self.find(account, jid) else {
            return false;
        };
        let entry = &mut self.entries[i];
        let res = &mut entry.resources;
        if availability == Availability::Unavailable {
            // Ostatni zasób zostawia opis wyjścia („niedostępny” z opisem).
            if res.len() <= 1 {
                res.clear();
                entry.tune = None;
                if !status.is_empty() {
                    res.insert(resource.to_owned(), (availability, status.to_owned(), 0));
                }
                return true;
            }
            return res.remove(resource).is_some();
        }
        // Pozostałość po wyjściu z opisem znika, gdy kontakt wraca.
        res.retain(|_, (a, _, _)| *a != Availability::Unavailable);
        if !res.contains_key(resource) && res.len() >= MAX_RESOURCES {
            return false;
        }
        let new = (availability, status.to_owned(), priority);
        res.insert(resource.to_owned(), new.clone()) != Some(new)
    }

    /// Konto rozłączone: wszyscy jego kontakty są niedostępni.
    pub fn account_offline(&mut self, account: AccountId) {
        for e in self.entries.iter_mut().filter(|e| e.account == account) {
            e.resources.clear();
            e.tune = None;
        }
    }

    /// Pseudonim kontaktu z listy (XEP-0172); `true` – zmienił się. Kontakty spoza listy –
    /// pomijane.
    pub fn set_nick(&mut self, account: AccountId, jid: &str, nick: Option<String>) -> bool {
        let Some(i) = self.find(account, jid) else {
            return false;
        };
        std::mem::replace(&mut self.entries[i].nick, nick) != self.entries[i].nick
    }

    /// Pseudonim kontaktu (bez nazwy z listy).
    pub fn nick(&self, account: AccountId, jid: &str) -> Option<&str> {
        self.find(account, jid)
            .and_then(|i| self.entries[i].nick.as_deref())
    }

    /// Słuchany utwór kontaktu z listy (XEP-0118); `true` – zmienił się.
    pub fn set_tune(&mut self, account: AccountId, jid: &str, tune: Option<NowPlaying>) -> bool {
        let Some(i) = self.find(account, jid) else {
            return false;
        };
        std::mem::replace(&mut self.entries[i].tune, tune) != self.entries[i].tune
    }

    /// Słuchany utwór kontaktu.
    pub fn tune(&self, account: AccountId, jid: &str) -> Option<&NowPlaying> {
        self.find(account, jid)
            .and_then(|i| self.entries[i].tune.as_ref())
    }

    /// Konto usunięte: znikają jego kontakty.
    pub fn remove_account(&mut self, account: AccountId) {
        self.entries.retain(|e| e.account != account);
    }

    /// Widok listy: grupy z kontaktami, posortowane.
    pub fn view(&self, opts: &ViewOptions) -> Vec<GroupView> {
        let filter = opts
            .filter
            .map(str::trim)
            .filter(|f| !f.is_empty())
            .map(fold);
        let mut groups: BTreeMap<String, GroupView> = BTreeMap::new();
        let ensure = |name: &str, groups: &mut BTreeMap<String, GroupView>| {
            groups.entry(name.to_owned()).or_insert_with(|| GroupView {
                name: name.to_owned(),
                online: 0,
                total: 0,
                // Wynik szukajki w zwiniętej grupie byłby niewidoczny – przy szukaniu grupy są rozwinięte.
                collapsed: filter.is_none() && opts.collapsed.iter().any(|c| c == name),
                online_only: opts.online_groups.iter().any(|c| c == name),
                contacts: Vec::new(),
                unread: 0,
            });
        };
        for g in opts.extra_groups {
            ensure(g, &mut groups);
        }
        for e in &self.entries {
            let (availability, status) = e.presence();
            let online = availability != Availability::Unavailable;
            let matches = filter.as_ref().is_none_or(|f| {
                fold(e.display_name()).contains(f)
                    || fold(&e.contact.jid).contains(f)
                    || e.nick.as_deref().is_some_and(|n| fold(n).contains(f))
                    || fold(status).contains(f)
            });
            let key = e.contact.jid.to_lowercase();
            let vip = opts.vip.contains(&key);
            let always = opts.always_visible.contains(&key);
            let notify_online = opts.notify_online.contains(&key);
            let own_group = opts
                .account_groups
                .and_then(|m| m.get(&e.account.0))
                .map(String::as_str);
            let in_groups = own_group.map_or_else(|| e.groups(), |g| vec![g]);
            for g in in_groups {
                ensure(g, &mut groups);
                let Some(group) = groups.get_mut(g) else {
                    continue;
                };
                group.total += 1;
                group.online += usize::from(online);
                let unread = opts
                    .unread
                    .and_then(|u| u.get(&(e.account.0, e.contact.jid.clone())))
                    .copied()
                    .unwrap_or(0);
                group.unread = group.unread.saturating_add(unread);
                // Kontakt z nieprzeczytanymi jest widoczny także rozłączony.
                let visible = if filter.is_some() {
                    matches
                } else {
                    online || always || unread > 0 || (opts.show_offline && !group.online_only)
                };
                if visible {
                    group.contacts.push(ContactView {
                        account: e.account.0,
                        jid: e.contact.jid.clone(),
                        name: e.display_name().to_owned(),
                        availability,
                        status: status.to_owned(),
                        groups: e.contact.groups.clone(),
                        subscription: e.contact.subscription,
                        pending_out: e.contact.pending_out,
                        vip,
                        always_visible: always,
                        notify_online,
                        tune: e.tune.clone(),
                        unread,
                    });
                }
            }
        }
        let mut list: Vec<GroupView> = groups.into_values().collect();
        if filter.is_some() {
            list.retain(|g| !g.contacts.is_empty());
        }
        for g in &mut list {
            g.contacts
                .sort_by(|a, b| b.vip.cmp(&a.vip).then_with(|| compare(a, b, opts.sort)));
        }
        let pos = |name: &str| opts.group_order.iter().position(|o| o == name);
        list.sort_by(|a, b| match (pos(&a.name), pos(&b.name)) {
            (Some(x), Some(y)) => x.cmp(&y),
            (Some(_), None) => Ordering::Less,
            (None, Some(_)) => Ordering::Greater,
            (None, None) => a.name.to_lowercase().cmp(&b.name.to_lowercase()),
        });
        list
    }
}

/// Tekst do porównań szukajki: małe litery, bez polskich znaków diakrytycznych („Żółć” → „zolc”).
pub fn fold(text: &str) -> String {
    text.chars()
        .flat_map(char::to_lowercase)
        .map(|c| match c {
            'ą' => 'a',
            'ć' => 'c',
            'ę' => 'e',
            'ł' => 'l',
            'ń' => 'n',
            'ó' => 'o',
            'ś' => 's',
            'ź' | 'ż' => 'z',
            c => c,
        })
        .collect()
}

fn compare(a: &ContactView, b: &ContactView, keys: &[SortKey]) -> Ordering {
    for key in keys {
        let o = match key {
            SortKey::Status => {
                availability_rank(a.availability).cmp(&availability_rank(b.availability))
            }
            SortKey::Name => a.name.to_lowercase().cmp(&b.name.to_lowercase()),
        };
        if o != Ordering::Equal {
            return o;
        }
    }
    a.jid.cmp(&b.jid)
}

#[cfg(test)]
mod tests {
    use super::*;

    const A: AccountId = AccountId(1);
    const B: AccountId = AccountId(2);

    fn c(jid: &str, name: Option<&str>, groups: &[&str]) -> Contact {
        let groups = groups.iter().map(|g| (*g).to_owned());
        Contact::new(jid.into(), name, groups, Subscription::Both, false)
    }

    fn opts<'a>(sort: &'a [SortKey]) -> ViewOptions<'a> {
        ViewOptions {
            show_offline: true,
            sort,
            ..Default::default()
        }
    }

    #[test]
    fn unread_marks_contacts_and_sums_groups() {
        let mut r = RosterModel::default();
        r.replace(
            A,
            vec![c("ola@x", None, &["Praca"]), c("jan@x", None, &["Praca"])],
        );
        let mut unread = BTreeMap::new();
        unread.insert((A.0, "ola@x".to_owned()), 3);
        // Rozłączona „ola” z nieprzeczytanymi jest widoczna mimo ukrywania rozłączonych.
        let v = r.view(&ViewOptions {
            show_offline: false,
            unread: Some(&unread),
            ..Default::default()
        });
        assert_eq!(v[0].unread, 3);
        assert_eq!(v[0].contacts.len(), 1);
        assert_eq!(
            (v[0].contacts[0].jid.as_str(), v[0].contacts[0].unread),
            ("ola@x", 3)
        );
    }

    #[test]
    fn groups_counts_and_default_group() {
        let mut r = RosterModel::default();
        r.replace(
            A,
            vec![
                c("ola@x", Some("Ola"), &["Znajomi", "Praca"]),
                c("bez@x", None, &[]),
            ],
        );
        r.set_presence(A, "ola@x", "Dom", Availability::Away, "kawa", 0);
        let v = r.view(&opts(&[SortKey::Status, SortKey::Name]));
        let names: Vec<_> = v
            .iter()
            .map(|g| (g.name.as_str(), g.online, g.total))
            .collect();
        assert_eq!(
            names,
            [("Kontakty", 0, 1), ("Praca", 1, 1), ("Znajomi", 1, 1)]
        );
        assert_eq!(v[2].contacts[0].status, "kawa");
        assert_eq!(v[0].contacts[0].name, "bez@x");
    }

    #[test]
    fn marks_vip_first_and_always_visible() {
        let mut r = RosterModel::default();
        r.replace(
            A,
            vec![
                c("ala@x", None, &[]),
                c("Zenon@x", None, &[]),
                c("off@x", None, &[]),
            ],
        );
        r.set_presence(A, "ala@x", "r", Availability::Available, "", 0);
        r.set_presence(A, "Zenon@x", "r", Availability::Available, "", 0);
        let vip = vec!["zenon@x".to_owned()];
        let always = vec!["off@x".to_owned()];
        let v = r.view(&ViewOptions {
            show_offline: false,
            sort: &[SortKey::Name],
            vip: &vip,
            always_visible: &always,
            ..Default::default()
        });
        let jids: Vec<&str> = v[0].contacts.iter().map(|c| c.jid.as_str()).collect();
        assert_eq!(jids, ["Zenon@x", "ala@x", "off@x"]);
        assert!(v[0].contacts[2].always_visible);
    }

    #[test]
    fn best_resource_and_offline_status() {
        let mut r = RosterModel::default();
        r.replace(A, vec![c("ola@x", None, &[])]);
        r.set_presence(A, "ola@x", "Dom", Availability::Away, "dom", 0);
        r.set_presence(A, "ola@x", "Praca", Availability::Available, "praca", 0);
        assert_eq!(
            r.presence(A, "ola@x"),
            (Availability::Available, "praca".into())
        );
        let marked = vec!["ola@x".to_owned()];
        let v = r.view(&ViewOptions {
            show_offline: false,
            sort: &[SortKey::Name],
            vip: &marked,
            ..Default::default()
        });
        assert!(v[0].contacts[0].vip);
        let res: Vec<String> = r.resources(A, "ola@x").into_iter().map(|x| x.0).collect();
        assert_eq!(res, ["Praca", "Dom"]);
        r.set_presence(A, "ola@x", "Praca", Availability::Unavailable, "", 0);
        assert_eq!(r.presence(A, "ola@x"), (Availability::Away, "dom".into()));
        r.set_presence(A, "ola@x", "Dom", Availability::Unavailable, "Pa", 0);
        assert_eq!(
            r.presence(A, "ola@x"),
            (Availability::Unavailable, "Pa".into())
        );
        r.set_presence(A, "ola@x", "Dom", Availability::Available, "", 0);
        assert_eq!(
            r.presence(A, "ola@x"),
            (Availability::Available, String::new())
        );
        // Obcy (spoza listy) – pomijany.
        assert!(!r.set_presence(A, "obcy@x", "r", Availability::Available, "", 0));
        r.account_offline(A);
        assert_eq!(r.presence(A, "ola@x").0, Availability::Unavailable);
    }

    #[test]
    fn resources_sorted_by_priority() {
        let mut r = RosterModel::default();
        r.replace(A, vec![c("ola@x", None, &[])]);
        r.set_presence(A, "ola@x", "Dom", Availability::Available, "", -5);
        r.set_presence(A, "ola@x", "Praca", Availability::Away, "", 10);
        r.set_presence(A, "ola@x", "Telefon", Availability::Busy, "", 10);
        let res: Vec<(String, i8)> = r
            .resources(A, "ola@x")
            .into_iter()
            .map(|x| (x.0, x.3))
            .collect();
        assert_eq!(
            res,
            [
                ("Praca".into(), 10),
                ("Telefon".into(), 10),
                ("Dom".into(), -5)
            ]
        );
        // Zmiana samego priorytetu to zmiana stanu zasobu.
        assert!(r.set_presence(A, "ola@x", "Dom", Availability::Available, "", 20));
        assert_eq!(r.resources(A, "ola@x")[0].0, "Dom");
    }

    #[test]
    fn resources_are_limited() {
        let mut r = RosterModel::default();
        r.replace(A, vec![c("ola@x", None, &[])]);
        for i in 0..100 {
            r.set_presence(A, "ola@x", &format!("r{i}"), Availability::Available, "", 0);
        }
        assert_eq!(r.entries[0].resources.len(), MAX_RESOURCES);
    }

    #[test]
    fn sorting_hiding_order_and_filter() {
        let mut r = RosterModel::default();
        r.replace(
            A,
            vec![
                c("b@x", Some("Bartek"), &["G"]),
                c("a@x", Some("anna"), &["G"]),
                c("z@x", Some("Zosia"), &["G"]),
            ],
        );
        r.replace(B, vec![c("k@y", Some("Kasia"), &["Inne"])]);
        r.set_presence(A, "z@x", "r", Availability::Available, "", 0);
        let by_status = r.view(&opts(&[SortKey::Status, SortKey::Name]));
        let g = by_status.iter().find(|g| g.name == "G").unwrap();
        let order: Vec<_> = g.contacts.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(order, ["Zosia", "anna", "Bartek"]);

        let order_pref = ["Inne".to_string()];
        let collapsed = ["G".to_string()];
        let mut o = opts(&[SortKey::Name]);
        o.show_offline = false;
        o.group_order = &order_pref;
        o.collapsed = &collapsed;
        let v = r.view(&o);
        assert_eq!(v[0].name, "Inne");
        assert!(v[0].contacts.is_empty() && v[0].total == 1);
        assert!(v[1].collapsed && v[1].contacts.len() == 1);

        o.filter = Some(" KAS ");
        let v = r.view(&o);
        assert_eq!(v.len(), 1);
        assert_eq!(v[0].contacts[0].jid, "k@y");
    }

    #[test]
    fn group_shows_only_available() {
        let mut r = RosterModel::default();
        r.replace(
            A,
            vec![
                c("on@x", None, &["G", "H"]),
                c("off@x", None, &["G", "H"]),
                c("pin@x", None, &["G"]),
            ],
        );
        r.set_presence(A, "on@x", "r", Availability::Away, "", 0);
        let online = ["G".to_string()];
        let pinned = ["pin@x".to_string()];
        let mut o = opts(&[SortKey::Name]);
        o.online_groups = &online;
        o.always_visible = &pinned;
        let v = r.view(&o);
        let jids = |g: &GroupView| g.contacts.iter().map(|c| c.jid.clone()).collect::<Vec<_>>();
        // G – tylko dostępni i „zawsze widoczni”; licznik bez zmian. H – wszyscy.
        assert!(v[0].online_only && !v[1].online_only);
        assert_eq!(jids(&v[0]), ["on@x", "pin@x"]);
        assert_eq!((v[0].online, v[0].total), (1, 3));
        assert_eq!(jids(&v[1]), ["off@x", "on@x"]);
        // Szukajka pokazuje każdego pasującego, także w grupie „tylko dostępni”.
        o.filter = Some("off");
        let v = r.view(&o);
        assert_eq!(v.len(), 2);
        assert_eq!(jids(&v[0]), ["off@x"]);
    }

    #[test]
    fn filter_folds_case_diacritics_and_finds_status_nick_in_collapsed() {
        let mut r = RosterModel::default();
        r.replace(
            A,
            vec![
                c("zolw@x", Some("Żółw Łukasz"), &["G"]),
                c("n@x", None, &["G"]),
                c("s@x", Some("Ola"), &["G"]),
            ],
        );
        r.set_nick(A, "n@x", Some("Gęś".into()));
        r.set_presence(A, "s@x", "r", Availability::Away, "Na ŚNIADANIU", 0);
        let collapsed = ["G".to_string()];
        let mut o = opts(&[SortKey::Name]);
        o.collapsed = &collapsed;
        let find = |o: &ViewOptions, q: &'static str| {
            let o2 = ViewOptions {
                filter: Some(q),
                ..o.clone()
            };
            let v = r.view(&o2);
            assert!(
                v.iter().all(|g| !g.collapsed),
                "grupy rozwinięte przy szukaniu"
            );
            v.iter()
                .flat_map(|g| g.contacts.iter().map(|c| c.jid.clone()))
                .collect::<Vec<_>>()
        };
        assert_eq!(find(&o, "zolw"), ["zolw@x"]);
        assert_eq!(find(&o, "ŁUK"), ["zolw@x"]);
        assert_eq!(find(&o, "ges"), ["n@x"]);
        assert_eq!(find(&o, "sniadan"), ["s@x"]);
        assert!(find(&o, "brak").is_empty());
        // Bez szukania zwinięta grupa zostaje zwinięta.
        assert!(r.view(&o).iter().all(|g| g.collapsed));
    }

    #[test]
    fn extra_groups_members_and_accounts() {
        let mut r = RosterModel::default();
        r.replace(A, vec![c("ola@x", None, &["Praca"])]);
        let extra = ["Pusta".to_string()];
        let mut o = opts(&[]);
        o.extra_groups = &extra;
        assert!(r.view(&o).iter().any(|g| g.name == "Pusta" && g.total == 0));
        assert_eq!(r.members("Praca").len(), 1);
        assert_eq!(r.groups(), ["Praca"]);
        r.upsert(A, c("ola@x", Some("Ola"), &["Dom"]));
        assert_eq!(r.display_name(A, "ola@x"), "Ola");
        assert_eq!(r.account_of("ola@x"), Some(A));
        assert!(r.remove(A, "ola@x"));
        r.replace(B, vec![c("k@y", None, &[])]);
        r.remove_account(B);
        assert!(r.view(&opts(&[])).is_empty());
    }

    #[test]
    fn nick_names_unnamed_contacts_and_tune_ends_with_presence() {
        let mut r = RosterModel::default();
        r.replace(A, vec![c("ola@x", None, &[]), c("ewa@x", Some("Ewa"), &[])]);
        assert!(r.set_nick(A, "ola@x", Some("Olka".into())));
        assert!(!r.set_nick(A, "ola@x", Some("Olka".into())));
        assert!(r.set_nick(A, "ewa@x", Some("Ewunia".into())));
        // Spoza listy – pomijany.
        assert!(!r.set_nick(A, "obcy@x", Some("X".into())));
        assert_eq!(r.display_name(A, "ola@x"), "Olka");
        // Nazwa z listy ma pierwszeństwo przed pseudonimem.
        assert_eq!(r.display_name(A, "ewa@x"), "Ewa");
        // Pseudonim przetrwa nową listę z serwera.
        r.replace(A, vec![c("ola@x", None, &[])]);
        assert_eq!(r.nick(A, "ola@x"), Some("Olka"));

        r.set_presence(A, "ola@x", "Dom", Availability::Available, "", 0);
        let tune = NowPlaying::new("Yes", "Roundabout", "", Some(510));
        assert_eq!(tune.title, "Yes – Roundabout");
        assert_eq!(NowPlaying::new("", "Cisza", "", None).title, "Cisza");
        assert!(r.set_tune(A, "ola@x", Some(tune.clone())));
        assert_eq!(r.view(&opts(&[]))[0].contacts[0].tune, Some(tune));
        r.set_presence(A, "ola@x", "Dom", Availability::Unavailable, "", 0);
        assert_eq!(r.tune(A, "ola@x"), None);
        r.set_tune(A, "ola@x", Some(NowPlaying::new("A", "B", "", None)));
        r.account_offline(A);
        assert_eq!(r.tune(A, "ola@x"), None);
    }
}
