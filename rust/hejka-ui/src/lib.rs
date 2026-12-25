//! Budowniczowie widoków wtyczek Hejka IM (API 3, program od 0.9.20) – zamiast ręcznego `json!`.
//!
//! Widok składa się z bloków ([`Block`]); [`View::open`] daje gotową akcję `view-open`, [`patch`] –
//! `view-patch`, a [`Event::parse`] czyta `view-event`. Budowniczy pilnuje liczby bloków, pól i elementów
//! oraz niepowtarzalnych identyfikatorów; treść (długości, kolory, obrazki) sprawdza program – ten sam
//! walidator to `hejka-view-check`.
//!
//! ```
//! use hejka_ui::{Block, Button, Event, Field, View};
//! let view = View::new("opcje", "Opcje")
//!     .form()
//!     .block(Block::fields([Field::text("nick", "Pseudonim", "Ola").required()]).save_bar())
//!     .open()?;
//! assert_eq!(view["name"], "view-open");
//! # Ok::<(), hejka_ui::Error>(())
//! ```

mod texts;

pub use texts::Texts;

use std::collections::HashSet;

use serde_json::{Map, Value, json};

/// Limity programu (`crates/hejka-wasm/src/session/views.rs`).
/// Od programu 0.9.21; program 0.9.15–0.9.20 przyjmuje do 64 bloków – większy widok tylko po sprawdzeniu
/// `host.version`.
pub const MAX_BLOCKS: usize = 128;
pub const MAX_FIELDS: usize = 32;
pub const MAX_ITEMS: usize = 200;
pub const MAX_ROWS: usize = 500;
pub const MAX_OPTIONS: usize = 50;
pub const MAX_BUTTONS: usize = 8;
pub const MAX_PERMS: usize = 100;

/// Widok przekracza limit albo ma zły identyfikator.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Error(pub String);

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Error {}

/// Setery wpisujące pole JSON.
macro_rules! set {
    ($($(#[$doc:meta])* $name:ident($($arg:ident: $ty:ty)?) => $key:literal: $value:expr;)*) => {
        $($(#[$doc])*
        #[must_use]
        pub fn $name(mut self $(, $arg: $ty)?) -> Self {
            self.0.insert($key.into(), json!($value));
            self
        })*
    };
}

fn object(v: Value) -> Map<String, Value> {
    match v {
        Value::Object(m) => m,
        _ => Map::new(),
    }
}

fn values<T: Into<Value>>(l: impl IntoIterator<Item = T>) -> Value {
    Value::Array(l.into_iter().map(Into::into).collect())
}

macro_rules! into_value {
    ($($t:ty),*) => { $(impl From<$t> for Value {
        fn from(x: $t) -> Value { Value::Object(x.0) }
    })* };
}
into_value!(Block, Field, Item, Button);

/// Wygląd z kontraktu okien (`ui-contract.json`, sekcja `ui` opisu dodatku) – nazwy sprawdza [`Contract::check`].
macro_rules! look {
    ($($t:ty),*) => { $(impl $t {
        /// Część z kontraktu, np. `"row"`.
        #[must_use]
        pub fn part(mut self, name: &str) -> Self {
            self.0.insert("part".into(), json!(name));
            self
        }

        /// Stany z kontraktu rozdzielone odstępem; pusty – bez stanu.
        #[must_use]
        pub fn state(mut self, names: &str) -> Self {
            if !names.is_empty() {
                self.0.insert("state".into(), json!(names));
            }
            self
        }

        /// Wartość zmiennej z `runtime: true`.
        #[must_use]
        pub fn var(mut self, name: &str, value: &str) -> Self {
            if let Value::Object(m) = self.0.entry("vars").or_insert_with(|| json!({})) {
                m.insert(name.into(), json!(value));
            }
            self
        }
    })* };
}
look!(Block, Item, Button);

/// Hook z kontraktu okien: szablon ze skórki albo wtyczki i jego znaczniki.
macro_rules! hook {
    ($($t:ty),*) => { $(impl $t {
        /// Hook z kontraktu i wartości znaczników (zawsze tekst); blok musi mieć `id`.
        #[must_use]
        pub fn hook(mut self, name: &str, markers: &[(&str, &str)]) -> Self {
            self.0.insert("hook".into(), json!(name));
            self.0.insert("markers".into(), pairs(markers));
            self
        }
    })* };
}
hook!(Block, Item);

fn pairs(l: &[(&str, &str)]) -> Value {
    Value::Object(l.iter().map(|(k, v)| ((*k).into(), json!(v))).collect())
}

/// Przycisk.
#[derive(Debug, Clone, PartialEq)]
pub struct Button(Map<String, Value>);

impl Button {
    #[must_use]
    pub fn new(id: &str, label: &str) -> Self {
        Self(object(json!({ "id": id, "label": label })))
    }

    set! {
        /// Przycisk główny (kolor akcentu).
        primary() => "primary": true;
        /// Przycisk ostrzegawczy, np. „Usuń”.
        danger() => "danger": true;
        /// Po kliknięciu czeka zablokowany do następnej treści widoku.
        waits() => "busy": "wait";
        /// Najpierw wybór pliku: `"image"` albo `"audio"`.
        file(kind: &str) => "file": kind;
        max_bytes(max: usize) => "max_bytes": max;
    }
}

/// Element listy.
#[derive(Debug, Clone, PartialEq)]
pub struct Item(Map<String, Value>);

impl Item {
    #[must_use]
    pub fn new(id: &str, label: &str) -> Self {
        Self(object(json!({ "id": id, "label": label })))
    }

    set! {
        description(text: &str) => "description": text;
        /// Obrazek w base64.
        image(base64: &str) => "image": base64;
        /// Kropka w kolorze `#rrggbb`.
        color(color: &str) => "color": color;
        icon(icon: &str) => "icon": icon;
        badge(badge: &str) => "badge": badge;
        indent(level: u8) => "indent": level;
        /// Nagłówek kategorii – bez wyboru.
        header() => "header": true;
        /// Przełącznik w wierszu.
        toggle(on: bool) => "toggle": if on { "1" } else { "" };
        selected(on: bool) => "selected": on;
        /// Strzałka „›” – element otwiera szczegóły.
        opens() => "open": true;
        /// Menu „⋮”; zdarzenie podaje numer pozycji ([`Action::Menu`]).
        menu(labels: &[&str]) => "menu": labels;
    }
}

/// Pole.
#[derive(Debug, Clone, PartialEq)]
pub struct Field(Map<String, Value>);

impl Field {
    #[must_use]
    pub fn text(name: &str, label: &str, value: &str) -> Self {
        Self(object(
            json!({ "name": name, "label": label, "value": value }),
        ))
    }

    /// Hasło (od programu 0.9.30): zamaskowane, zawsze puste na początku.
    #[must_use]
    pub fn password(name: &str, label: &str) -> Self {
        Self(object(
            json!({ "name": name, "label": label, "password": true }),
        ))
    }

    /// Przełącznik; wartość `"1"` albo `""`.
    #[must_use]
    pub fn check(name: &str, label: &str, on: bool) -> Self {
        let mut f = Self::text(name, label, if on { "1" } else { "" });
        f.0.insert("check".into(), json!(true));
        f
    }

    /// Wybór z listy (wartość, napis); `value` musi być jedną z wartości.
    #[must_use]
    pub fn select(name: &str, label: &str, value: &str, options: &[(&str, &str)]) -> Self {
        let mut f = Self::text(name, label, value);
        let o = options
            .iter()
            .map(|(v, l)| json!({ "value": v, "label": l }));
        f.0.insert("options".into(), values(o));
        f
    }

    /// Kolor `#rrggbb`.
    #[must_use]
    pub fn color(name: &str, label: &str, value: &str) -> Self {
        let mut f = Self::text(name, label, value);
        f.0.insert("color".into(), json!(true));
        f
    }

    /// Liczba całkowita w granicach.
    #[must_use]
    pub fn number(name: &str, label: &str, value: i64, min: i64, max: i64, step: i64) -> Self {
        let mut f = Self::text(name, label, &value.to_string());
        f.0.insert(
            "number".into(),
            json!({ "min": min, "max": max, "step": step }),
        );
        f
    }

    /// Przedział – dwa suwaki; wartość `"od,do"`.
    #[must_use]
    pub fn range(name: &str, label: &str, value: (i64, i64), min: i64, max: i64) -> Self {
        let mut f = Self::text(name, label, &format!("{},{}", value.0, value.1));
        f.0.extend(object(json!({ "range": true, "min": min, "max": max })));
        f
    }

    set! {
        description(text: &str) => "description": text;
        placeholder(text: &str) => "placeholder": text;
        multiline() => "multiline": true;
        max(chars: usize) => "max": chars;
        /// Zmiana od razu wysyła `view-event` ([`Action::Field`]).
        send() => "send": true;
        required() => "required": true;
        /// Szerokość: `"s"`, `"m"`, `"l"`.
        width(width: &str) => "width": width;
    }
}

/// Grupa uprawnień: tytuł i pozycje (identyfikator, napis, wartość).
pub type PermGroup<'a> = (&'a str, Vec<(&'a str, &'a str, &'a str)>);

/// Blok widoku.
#[derive(Debug, Clone, PartialEq)]
pub struct Block(Map<String, Value>);

impl Block {
    fn of(v: Value) -> Self {
        Self(object(v))
    }

    #[must_use]
    pub fn text(text: &str) -> Self {
        Self::of(json!({ "kind": "text", "text": text }))
    }

    #[must_use]
    pub fn heading(text: &str) -> Self {
        Self::of(json!({ "kind": "text", "style": "heading", "text": text }))
    }

    #[must_use]
    pub fn dim(text: &str) -> Self {
        Self::of(json!({ "kind": "text", "style": "dim", "text": text }))
    }

    /// Początek działu – następne bloki należą do niego.
    #[must_use]
    pub fn section(title: &str) -> Self {
        Self::of(json!({ "kind": "section", "title": title }))
    }

    #[must_use]
    pub fn list(id: &str, items: impl IntoIterator<Item = Item>) -> Self {
        Self::of(json!({ "kind": "list", "id": id, "items": values(items) }))
    }

    /// Tabela: kolumny i wiersze (identyfikator, komórki).
    #[must_use]
    pub fn table(id: &str, columns: &[&str], rows: &[(&str, Vec<String>)]) -> Self {
        let rows: Vec<Value> = rows
            .iter()
            .map(|(id, cells)| json!({ "id": id, "cells": cells }))
            .collect();
        Self::of(json!({ "kind": "table", "id": id, "columns": columns, "rows": rows }))
    }

    #[must_use]
    pub fn fields(fields: impl IntoIterator<Item = Field>) -> Self {
        Self::of(json!({ "kind": "fields", "fields": values(fields) }))
    }

    #[must_use]
    pub fn buttons(buttons: impl IntoIterator<Item = Button>) -> Self {
        Self::of(json!({ "kind": "buttons", "buttons": values(buttons) }))
    }

    /// Ostrzeżenie: `tone` – `"info"`, `"warn"`, `"error"`.
    #[must_use]
    pub fn notice(tone: &str, text: &str, buttons: impl IntoIterator<Item = Button>) -> Self {
        Self::of(
            json!({ "kind": "notice", "tone": tone, "text": text, "buttons": values(buttons) }),
        )
    }

    #[must_use]
    pub fn person(name: &str, details: &[(&str, &str)]) -> Self {
        Self::of(json!({ "kind": "person", "name": name, "details": details }))
    }

    /// Uprawnienia w grupach; `tri` – trzy stany.
    #[must_use]
    pub fn perms(id: &str, tri: bool, groups: &[PermGroup<'_>]) -> Self {
        let groups: Vec<Value> = groups
            .iter()
            .map(|(title, items)| {
                let items: Vec<Value> = items
                    .iter()
                    .map(|(id, label, value)| json!({ "id": id, "label": label, "value": value }))
                    .collect();
                json!({ "title": title, "items": items })
            })
            .collect();
        let mode = if tri { "tri" } else { "toggle" };
        Self::of(json!({ "kind": "perms", "id": id, "mode": mode, "groups": groups }))
    }

    /// 2–3 bloki obok siebie (na telefonie pod sobą).
    #[must_use]
    pub fn row(blocks: impl IntoIterator<Item = Block>) -> Self {
        Self::of(json!({ "kind": "row", "blocks": values(blocks) }))
    }

    #[must_use]
    pub fn card(title: &str, blocks: impl IntoIterator<Item = Block>) -> Self {
        Self::of(json!({ "kind": "card", "title": title, "blocks": values(blocks) }))
    }

    #[must_use]
    pub fn collapse(title: &str, open: bool, blocks: impl IntoIterator<Item = Block>) -> Self {
        Self::of(
            json!({ "kind": "collapse", "title": title, "open": open, "blocks": values(blocks) }),
        )
    }

    #[must_use]
    pub fn divider() -> Self {
        Self::of(json!({ "kind": "divider" }))
    }

    set! {
        /// Identyfikator – potrzebny do [`patch`].
        id(id: &str) => "id": id;
        /// Koło czekania zamiast treści.
        busy() => "busy": "wait";
        /// Pola: pasek „Masz niezapisane zmiany” zamiast wysyłania od razu.
        save_bar() => "commit": "bar";
        /// Pola obok siebie.
        inline() => "inline": true;
        /// Lista, uprawnienia: pole szukania z podpowiedzią.
        filter(hint: &str) => "filter": hint;
        /// Lista: przeciąganie ([`Action::Order`]).
        reorder() => "reorder": true;
        /// Lista: tekst pustej listy.
        empty(text: &str) => "empty": text;
        /// Tabela: wspólne menu wierszy.
        row_menu(labels: &[&str]) => "rowMenu": labels;
        /// Dział: nagłówek grupy, ikona, licznik, ostrzeżenie.
        group(group: &str) => "group": group;
        icon(icon: &str) => "icon": icon;
        badge(badge: &str) => "badge": badge;
        danger() => "danger": true;
        /// Osoba: obrazek w base64.
        image(base64: &str) => "image": base64;
    }

    /// Czekanie rysowane przez hook z kontraktu okien – tylko w nim działają animacje bez końca; blok musi mieć `id`.
    #[must_use]
    pub fn busy_hook(mut self, name: &str, markers: &[(&str, &str)]) -> Self {
        self.0.insert("busy".into(), json!(name));
        self.0.insert("markers".into(), pairs(markers));
        self
    }

    /// Karta: przycisk w nagłówku.
    #[must_use]
    pub fn button(mut self, button: Button) -> Self {
        self.0.insert("button".into(), button.into());
        self
    }
}

/// Widok do otwarcia albo podmiany treści.
#[derive(Debug, Clone, PartialEq)]
pub struct View(Map<String, Value>);

impl View {
    #[must_use]
    pub fn new(view: &str, title: &str) -> Self {
        Self(object(
            json!({ "view": view, "title": title, "blocks": [] }),
        ))
    }

    set! {
        /// Jedna kolumna z polami.
        form() => "layout": "form";
        /// Działy z nagłówkiem, podstrony i pasek zapisu.
        settings() => "layout": "settings";
        /// Lista (bloki) i szczegóły ([`View::detail`]).
        master_detail() => "layout": "master-detail";
        /// Podstrona z powrotem („‹ …” → [`Action::Back`]).
        back(label: &str) => "back": label;
        /// Odświeżanie: pociągnięcie w dół, przycisk, F5 (program od 0.9.25) – zdarzenie [`Action::Button`]
        /// `refresh`, więc własny przycisk o tym identyfikatorze ma tę samą obsługę.
        refresh() => "refresh": true;
    }

    #[must_use]
    pub fn block(mut self, block: Block) -> Self {
        if let Some(Value::Array(l)) = self.0.get_mut("blocks") {
            l.push(block.into());
        }
        self
    }

    #[must_use]
    pub fn blocks(self, blocks: impl IntoIterator<Item = Block>) -> Self {
        blocks.into_iter().fold(self, Self::block)
    }

    #[must_use]
    pub fn header(mut self, title: &str, subtitle: &str) -> Self {
        self.0.insert(
            "header".into(),
            json!({ "title": title, "subtitle": subtitle }),
        );
        self
    }

    /// Szczegóły wybranego elementu (`master-detail`).
    #[must_use]
    pub fn detail(mut self, title: &str, blocks: impl IntoIterator<Item = Block>) -> Self {
        self.0.insert(
            "detail".into(),
            json!({ "title": title, "blocks": values(blocks) }),
        );
        self
    }

    /// Zakładka podstrony.
    #[must_use]
    pub fn tab(mut self, title: &str, blocks: impl IntoIterator<Item = Block>) -> Self {
        let tab = json!({ "title": title, "blocks": values(blocks) });
        if let Value::Array(l) = self.0.entry("tabs").or_insert_with(|| json!([])) {
            l.push(tab);
        }
        self
    }

    /// Kreator: tytuły kroków i obecny (od 0). Zdarzenia: [`Action::Button`] `next`, `finish`
    /// i [`Action::Back`].
    #[must_use]
    pub fn wizard(mut self, steps: &[&str], step: usize) -> Self {
        self.0.extend(object(
            json!({ "layout": "wizard", "steps": steps, "step": step }),
        ));
        self
    }

    /// Osobne okno na komputerze (rozmiar – podpowiedź).
    #[must_use]
    pub fn own_window(mut self, width: u32, height: u32) -> Self {
        let w = json!({ "mode": "own", "width": width, "height": height });
        self.0.insert("window".into(), w);
        self
    }

    /// Argumenty `view-open` po sprawdzeniu limitów.
    pub fn args(self) -> Result<Value, Error> {
        let v = Value::Object(self.0);
        check(&v)?;
        Ok(v)
    }

    /// Gotowa akcja `view-open` dla programu.
    pub fn open(self) -> Result<Value, Error> {
        Ok(action("view-open", self.args()?))
    }
}

fn action(name: &str, args: Value) -> Value {
    json!({ "api": 3, "type": "action", "name": name, "args": args })
}

/// Akcja `view-patch`: podmienia bloki o tych samych `id`.
pub fn patch(view: &str, blocks: impl IntoIterator<Item = Block>) -> Result<Value, Error> {
    let args = json!({ "view": view, "blocks": values(blocks) });
    if args["blocks"]
        .as_array()
        .is_some_and(|l| l.iter().any(|b| b["id"].is_null()))
    {
        return Err(Error("view-patch: każdy blok musi mieć „id”".into()));
    }
    check(&args)?;
    Ok(action("view-patch", args))
}

/// Akcja `view-close`.
#[must_use]
pub fn close(view: &str) -> Value {
    action("view-close", json!({ "view": view }))
}

/// Identyfikator widoku, który jest oknem konta (sekcja `account` opisu, od programu 0.9.30).
pub const ACCOUNT_VIEW: &str = "account";

/// Dane konta do zapisania z okna konta; pole `None` – bez zmian.
#[derive(Clone, Default)]
pub struct AccountSave<'a> {
    /// Wymagany dla nowego konta.
    pub login: Option<&'a str>,
    pub password: Option<&'a str>,
    /// `Some(None)` – domyślny serwer sieci.
    pub server: Option<Option<(&'a str, u16)>>,
    pub auto_connect: Option<bool>,
    /// Połączyć (`true`) albo rozłączyć (`false`) po zamknięciu okna.
    pub connect: Option<bool>,
}

/// Akcja `account-save` – tylko w odpowiedzi na przycisk w oknie konta; wynik w zdarzeniu `account-saved`.
#[must_use]
pub fn account_save(save: &AccountSave<'_>) -> Value {
    let mut args = Map::new();
    if let Some(v) = save.login {
        args.insert("login".into(), json!(v));
    }
    if let Some(v) = save.password {
        args.insert("password".into(), json!(v));
    }
    if let Some(v) = save.server {
        let v = v.map(|(host, port)| json!({ "host": host, "port": port }));
        args.insert("server".into(), json!(v));
    }
    if let Some(v) = save.auto_connect {
        args.insert("auto_connect".into(), json!(v));
    }
    if let Some(v) = save.connect {
        args.insert("connect".into(), json!(v));
    }
    action("account-save", Value::Object(args))
}

/// Akcja `account-delete` – o usunięcie pyta jeszcze program; wynik w zdarzeniu `account-deleted`.
#[must_use]
pub fn account_delete() -> Value {
    action("account-delete", json!({}))
}

#[derive(Default)]
struct Count {
    blocks: usize,
    fields: usize,
    perms: usize,
    ids: HashSet<String>,
}

fn valid_id(id: &str) -> bool {
    (1..=32).contains(&id.len())
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

fn at_most(n: usize, max: usize, what: &str) -> Result<(), Error> {
    if n > max {
        return Err(Error(format!("{what}: {n}, najwyżej {max}")));
    }
    Ok(())
}

fn len(v: &Value) -> usize {
    v.as_array().map_or(0, Vec::len)
}

/// Liczby i identyfikatory widoku – to, co najłatwiej przekroczyć.
fn check(args: &Value) -> Result<(), Error> {
    if !args["view"].as_str().is_some_and(valid_id) {
        return Err(Error("widok: zły identyfikator".into()));
    }
    let mut c = Count::default();
    count(&args["blocks"], &mut c)?;
    count(&args["detail"]["blocks"], &mut c)?;
    for t in args["tabs"].as_array().into_iter().flatten() {
        count(&t["blocks"], &mut c)?;
    }
    at_most(c.blocks, MAX_BLOCKS, "bloki widoku")?;
    at_most(c.fields, MAX_FIELDS, "pola widoku")?;
    at_most(c.perms, MAX_PERMS, "uprawnienia widoku")
}

fn count(blocks: &Value, c: &mut Count) -> Result<(), Error> {
    for b in blocks.as_array().into_iter().flatten() {
        c.blocks += 1;
        if let Some(id) = b["id"].as_str() {
            if !valid_id(id) {
                return Err(Error(format!("blok „{id}”: zły identyfikator")));
            }
            if !c.ids.insert(id.to_owned()) {
                return Err(Error(format!("blok „{id}” powtórzony")));
            }
        }
        at_most(len(&b["items"]), MAX_ITEMS, "elementy listy")?;
        at_most(len(&b["rows"]), MAX_ROWS, "wiersze tabeli")?;
        at_most(len(&b["buttons"]), MAX_BUTTONS, "przyciski bloku")?;
        c.fields += len(&b["fields"]);
        for f in b["fields"].as_array().into_iter().flatten() {
            at_most(len(&f["options"]), MAX_OPTIONS, "możliwości pola")?;
        }
        for g in b["groups"].as_array().into_iter().flatten() {
            c.perms += len(&g["items"]);
        }
        count(&b["blocks"], c)?;
    }
    Ok(())
}

/// Kontrakt okien wtyczki – do testów: czy widoki używają tylko nazw z `ui-contract.json`.
///
/// ```
/// use hejka_ui::{Block, Contract, View};
/// let c = Contract::parse(r#"{"version":1,"parts":{"head":"Nagłówek"}}"#)?;
/// let v = View::new("v", "").block(Block::text("x").part("head")).args()?;
/// assert!(c.check(&v).is_ok());
/// # Ok::<(), hejka_ui::Error>(())
/// ```
#[derive(Debug, Clone, PartialEq)]
pub struct Contract(Value);

impl Contract {
    /// Treść pliku, zwykle `include_str!("../addon/ui-contract.json")`. Pełną walidację robi `hejka-view-check --ui`.
    pub fn parse(json: &str) -> Result<Self, Error> {
        match serde_json::from_str::<Value>(json) {
            Ok(v) if v["version"].as_u64().is_some_and(|n| n > 0) => Ok(Self(v)),
            Ok(_) => Err(Error("kontrakt okien: „version” – od 1".into())),
            Err(e) => Err(Error(format!("kontrakt okien: {e}"))),
        }
    }

    fn known(&self, group: &str, name: &str) -> Result<&Value, Error> {
        self.0[group]
            .get(name)
            .ok_or_else(|| Error(format!("„{name}” spoza kontraktu ({group})")))
    }

    /// Nazwy w argumentach albo gotowej akcji `view-open` i `view-patch`.
    pub fn check(&self, v: &Value) -> Result<(), Error> {
        match v {
            Value::Array(l) => l.iter().try_for_each(|x| self.check(x)),
            Value::Object(m) => {
                let text = |k: &str| m.get(k).and_then(Value::as_str);
                if let Some(p) = text("part") {
                    self.known("parts", p)?;
                }
                for st in text("state").unwrap_or_default().split_whitespace() {
                    self.known("states", st)?;
                }
                for n in m
                    .get("vars")
                    .and_then(Value::as_object)
                    .into_iter()
                    .flat_map(Map::keys)
                {
                    if self.known("variables", n)?["runtime"] != true {
                        return Err(Error(format!("zmienna „{n}” bez „runtime”")));
                    }
                }
                let hook = text("hook").or_else(|| text("busy").filter(|b| *b != "wait"));
                if let Some(h) = hook {
                    let h = self.known("hooks", h)?;
                    for n in m
                        .get("markers")
                        .and_then(Value::as_object)
                        .into_iter()
                        .flat_map(Map::keys)
                    {
                        if h["markers"].get(n).is_none() {
                            return Err(Error(format!("znacznik „{n}” spoza hooka")));
                        }
                    }
                }
                m.iter()
                    .filter(|(k, _)| !matches!(k.as_str(), "vars" | "markers"))
                    .try_for_each(|(_, x)| self.check(x))
            }
            _ => Ok(()),
        }
    }
}

/// Co zrobił użytkownik w widoku.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    /// Przycisk (także `next` i `finish` kreatora).
    Button(String),
    /// Pasek zapisu – w [`Event::values`] są tylko zmienione pola.
    Save,
    /// „‹” podstrony albo „Wstecz” kreatora.
    Back,
    /// Wybrany element listy albo wiersz tabeli.
    Item { block: String, item: String },
    /// Przełącznik w wierszu albo uprawnienie.
    Value {
        block: String,
        item: String,
        value: String,
    },
    /// Pozycja menu „⋮” (od 0).
    Menu {
        block: String,
        item: String,
        index: usize,
    },
    /// Nowa kolejność wszystkich elementów bloku.
    Order { block: String, order: Vec<String> },
    /// Pole z `send`; wartość w [`Event::values`].
    Field(String),
    /// Zakładka podstrony (od 0).
    Tab(usize),
    /// Otwarty dział strony głównej (od 0, po blokach `section`).
    Section(usize),
}

/// Zdarzenie `view-event`.
#[derive(Debug, Clone, PartialEq)]
pub struct Event {
    pub view: String,
    pub action: Action,
    /// Wartości pól.
    pub values: Map<String, Value>,
    /// Plik wybrany przez użytkownika (`name`, `type`, `data`) albo `null`.
    pub file: Value,
    /// Pole obrazka: „Usuń”.
    pub remove: bool,
}

impl Event {
    /// Dane zdarzenia `view-event`; `None` – nieznana postać (nowszy program).
    #[must_use]
    pub fn parse(data: &Value) -> Option<Self> {
        let text = |k: &str| data[k].as_str().map(str::to_owned);
        let action = if let Some(block) = text("block") {
            if let Some(order) = data["order"].as_array() {
                let order = order
                    .iter()
                    .filter_map(|x| x.as_str().map(str::to_owned))
                    .collect();
                Action::Order { block, order }
            } else {
                let item = text("item")?;
                if let Some(value) = text("value") {
                    Action::Value { block, item, value }
                } else if let Some(n) = data["action"].as_u64() {
                    Action::Menu {
                        block,
                        item,
                        index: usize::try_from(n).ok()?,
                    }
                } else {
                    Action::Item { block, item }
                }
            }
        } else if let Some(field) = text("field") {
            Action::Field(field)
        } else if let Some(tab) = data["tab"].as_u64() {
            Action::Tab(usize::try_from(tab).ok()?)
        } else if let Some(section) = data["section"].as_u64() {
            Action::Section(usize::try_from(section).ok()?)
        } else {
            match text("action")?.as_str() {
                "save" => Action::Save,
                "back" => Action::Back,
                other => Action::Button(other.to_owned()),
            }
        };
        Some(Self {
            view: text("view")?,
            action,
            values: data["values"].as_object().cloned().unwrap_or_default(),
            file: data["file"].clone(),
            remove: data["remove"] == true,
        })
    }

    /// Wartość pola (brak – pusty tekst).
    #[must_use]
    pub fn value(&self, name: &str) -> &str {
        self.values
            .get(name)
            .and_then(Value::as_str)
            .unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn limits_and_ids() {
        let many = (0..MAX_BLOCKS + 1).map(|_| Block::divider());
        assert!(View::new("v", "").blocks(many).open().is_err());
        let twice = [
            Block::list("l", []),
            Block::card("", [Block::list("l", [])]),
        ];
        assert!(View::new("v", "").blocks(twice).open().is_err());
        assert!(View::new("zły id", "").open().is_err());
        let fields = |n: usize| (0..n).map(|i| Field::text(&format!("f{i}"), "", ""));
        let two = View::new("v", "").blocks([Block::fields(fields(20)), Block::fields(fields(20))]);
        assert!(two.open().is_err());
        assert!(patch("v", [Block::text("x")]).is_err());
        assert_eq!(
            patch("v", [Block::text("x").id("t")]).unwrap()["name"],
            "view-patch"
        );
    }

    #[test]
    fn account_window() {
        let f = Field::password("password", "Hasło").required();
        let v = View::new(ACCOUNT_VIEW, "Konto")
            .block(Block::fields([f]))
            .open()
            .unwrap();
        let f = &v["args"]["blocks"][0]["fields"][0];
        assert_eq!((&f["password"], &f["value"]), (&json!(true), &Value::Null));
        let save = AccountSave {
            login: Some("ola"),
            server: Some(None),
            ..Default::default()
        };
        let a = account_save(&save);
        assert_eq!(a["args"], json!({ "login": "ola", "server": null }));
        let save = AccountSave {
            server: Some(Some(("a.pl", 5))),
            connect: Some(true),
            ..Default::default()
        };
        assert_eq!(
            account_save(&save)["args"],
            json!({ "server": { "host": "a.pl", "port": 5 }, "connect": true })
        );
        assert_eq!(account_delete()["name"], "account-delete");
    }

    #[test]
    fn contract_names() {
        let c = Contract::parse(include_str!("../../../examples/panel/ui-contract.json")).unwrap();
        let view = |i: Item| {
            let list = Block::list("l", [i]);
            View::new("v", "").block(list).open().unwrap()
        };
        let row = || Item::new("a", "A");
        let good = row()
            .part("role")
            .state("full")
            .var("role-color", "#102030")
            .hook("role-row", &[("name", "A"), ("perms", "1 z 3")]);
        assert_eq!(c.check(&view(good)), Ok(()));
        for bad in [
            row().part("rola"),
            row().state("full inny"),
            row().var("role-bg", "#102030"),
            row().hook("inny", &[]),
            row().hook("role-row", &[("nazwa", "A")]),
        ] {
            assert!(c.check(&view(bad)).is_err());
        }
        assert!(Contract::parse("{}").is_err());
    }

    #[test]
    fn events() {
        let ev = |mut d: Value| {
            d["view"] = json!("v");
            Event::parse(&d).map(|e| e.action)
        };
        let (block, item) = ("b".to_owned(), "i".to_owned());
        assert_eq!(ev(json!({ "action": "save" })), Some(Action::Save));
        assert_eq!(
            ev(json!({ "action": "ok" })),
            Some(Action::Button("ok".into()))
        );
        assert_eq!(
            ev(json!({ "block": "b", "item": "i", "action": 2 })),
            Some(Action::Menu {
                block: block.clone(),
                item: item.clone(),
                index: 2
            })
        );
        assert_eq!(
            ev(json!({ "block": "b", "item": "i", "value": "" })),
            Some(Action::Value {
                block: block.clone(),
                item: item.clone(),
                value: String::new()
            })
        );
        assert_eq!(
            ev(json!({ "block": "b", "order": ["i"] })),
            Some(Action::Order {
                block: block.clone(),
                order: vec![item.clone()]
            })
        );
        assert_eq!(
            ev(json!({ "block": "b", "item": "i" })),
            Some(Action::Item { block, item })
        );
        assert_eq!(ev(json!({ "tab": 1 })), Some(Action::Tab(1)));
        assert_eq!(ev(json!({ "section": 2 })), Some(Action::Section(2)));
        assert_eq!(ev(json!({})), None);
    }
}
