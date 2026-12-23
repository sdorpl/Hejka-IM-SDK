// hejka-ui.js – budowniczowie widoków dla wtyczek JS Hejka IM (API 3, program od 0.9.20, `ui.windows`).
//
// Wtyczka JS to jeden plik, więc ten skrypt wstawia się przed nią: plik `.prepend` w katalogu dodatku ze ścieżką
// do hejka-ui.js – zrobi to `tools/pack-addon.py`. Daje jeden obiekt `ui`:
//
//   hejka.views.open("opcje", ui.view("Opcje", [
//     ui.fields([ui.text("nick", "Pseudonim", "Ola", { required: true })], { commit: "bar" }),
//   ], { layout: "form" }));
//   hejka.on("view-event", ui.on("opcje", { save: (ev) => …, "button:usun": …, "item:lista": … }));
//
// Ostatni argument każdej funkcji to dodatkowe pola z dokumentacji (docs/WTYCZKI.md, „Widoki wtyczki”). `ui.view`
// liczy bloki, pola i identyfikatory i rzuca wyjątek z miejscem błędu, zanim widok trafi do programu.
"use strict";

const ui = (() => {
  const LIMITS = Object.freeze({ blocks: 64, fields: 32, items: 200, rows: 500, options: 50, buttons: 8, perms: 100 });
  const bad = (text) => { throw new Error(`ui: ${text}`); };
  const atMost = (n, max, what) => (n > max ? bad(`${what}: ${n}, najwyżej ${max}`) : n);
  const len = (x) => (Array.isArray(x) ? x.length : 0);
  const validId = (id) => typeof id === "string" && /^[A-Za-z0-9_-]{1,32}$/.test(id);

  function count(blocks, c) {
    if (!Array.isArray(blocks)) bad("„blocks” musi być listą");
    for (const b of blocks) {
      if (!b || typeof b.kind !== "string") bad("blok bez „kind”");
      c.blocks += 1;
      if (b.id !== undefined) {
        if (!validId(b.id)) bad(`blok „${b.id}”: zły identyfikator (litery, cyfry, _ i -, do 32)`);
        if (c.ids.has(b.id)) bad(`blok „${b.id}” powtórzony`);
        c.ids.add(b.id);
      }
      atMost(len(b.items), LIMITS.items, `lista „${b.id}”`);
      atMost(len(b.rows), LIMITS.rows, `tabela „${b.id}”`);
      atMost(len(b.buttons), LIMITS.buttons, "przyciski bloku");
      for (const f of b.fields || []) {
        c.fields += 1;
        if (!validId(f.name)) bad(`pole „${f.name}”: zła nazwa`);
        if (c.names.has(f.name)) bad(`pole „${f.name}” powtórzone`);
        c.names.add(f.name);
        atMost(len(f.options), LIMITS.options, `pole „${f.name}”`);
        if (f.options && !f.options.some((o) => o.value === f.value)) bad(`pole „${f.name}”: wartość spoza listy`);
      }
      for (const g of b.groups || []) c.perms += len(g.items);
      if (b.blocks) count(b.blocks, c);
    }
    return c;
  }

  function check(v) {
    const c = { blocks: 0, fields: 0, perms: 0, ids: new Set(), names: new Set() };
    count(v.blocks || [], c);
    if (v.detail) count(v.detail.blocks, c);
    for (const t of v.tabs || []) count(t.blocks, c);
    atMost(c.blocks, LIMITS.blocks, "bloki widoku");
    atMost(c.fields, LIMITS.fields, "pola widoku");
    atMost(c.perms, LIMITS.perms, "uprawnienia widoku");
    return v;
  }

  const block = (kind, own, extra) => Object.assign({ kind }, own, extra);
  const field = (name, label, value, own, extra) => Object.assign({ name, label, value: String(value) }, own, extra);

  /** Zdarzenie → nazwa działania: „save”, „back”, „button:id” (także „button:refresh” – odświeżenie widoku z `refresh: true`), „field:nazwa”, „tab”, „section”, „item:blok”, „value:blok”,
   *  „menu:blok”, „order:blok”. */
  function eventName(ev) {
    if (ev.block !== undefined) {
      const kind = ev.order ? "order" : ev.value !== undefined ? "value" : typeof ev.action === "number" ? "menu" : "item";
      return `${kind}:${ev.block}`;
    }
    if (ev.field !== undefined) return `field:${ev.field}`;
    if (ev.tab !== undefined) return "tab";
    if (ev.section !== undefined) return "section";
    return ev.action === "save" || ev.action === "back" ? ev.action : `button:${ev.action}`;
  }

  return Object.freeze({
    LIMITS, eventName,
    // Bloki
    section: (title, extra) => block("section", { title }, extra),
    paragraph: (text, extra) => block("text", { text }, extra),
    heading: (text, extra) => block("text", { text, style: "heading" }, extra),
    dim: (text, extra) => block("text", { text, style: "dim" }, extra),
    list: (id, items, extra) => block("list", { id, items }, extra),
    table: (id, columns, rows, extra) => block("table", { id, columns, rows }, extra),
    fields: (fields, extra) => block("fields", { fields }, extra),
    buttons: (buttons, extra) => block("buttons", { buttons }, extra),
    notice: (tone, text, buttons = [], extra) => block("notice", { tone, text, buttons }, extra),
    person: (name, details, extra) => block("person", { name, details }, extra),
    perms: (id, groups, extra) => block("perms", { id, groups }, extra),
    row: (blocks, extra) => block("row", { blocks }, extra),
    card: (title, blocks, extra) => block("card", { title, blocks }, extra),
    collapse: (title, blocks, extra) => block("collapse", { title, blocks }, extra),
    divider: () => block("divider"),
    // Części bloków
    button: (id, label, extra) => Object.assign({ id, label }, extra),
    item: (id, label, extra) => Object.assign({ id, label }, extra),
    text: (name, label, value = "", extra) => field(name, label, value, null, extra),
    check: (name, label, on, extra) => field(name, label, on ? "1" : "", { check: true }, extra),
    /** `options` – `{ wartość: napis }` albo lista `{ value, label }`. */
    select: (name, label, value, options, extra) => field(name, label, value, { options: Array.isArray(options) ? options
      : Object.entries(options).map(([v, l]) => ({ value: v, label: l })) }, extra),
    color: (name, label, value, extra) => field(name, label, value, { color: true }, extra),
    number: (name, label, value, min, max, step = 1, extra) => field(name, label, value, { number: { min, max, step } }, extra),
    range: (name, label, [from, to], min, max, extra) => field(name, label, `${from},${to}`, { range: true, min, max }, extra),
    /** Kontrakt okien (`ui-contract.json`) – dodatkowe pola bloku, elementu, wiersza albo przycisku: `part`, `state`,
     *  `vars`, `hook`, `markers`; puste są pomijane. Nazwy sprawdza `ui.contract`. */
    look: (l) => Object.fromEntries(Object.entries(l).filter(([, v]) => v !== "" && v !== null && v !== undefined)),
    /** Nazwy z kontraktu okien: `const C = ui.contract({ parts: ["role"], hooks: { row: ["name"] } })` daje `C.look`,
     *  które rzuca wyjątek przy nazwie spoza kontraktu (literówka wychodzi w teście, nie u użytkownika). */
    contract: (c) => Object.freeze({
      look: (l) => {
        const known = (list, name, what) => (Array.isArray(list) ? list : Object.keys(list || {})).includes(name)
          || bad(`${what} „${name}” spoza kontraktu`);
        if (l.part) known(c.parts, l.part, "część");
        for (const st of String(l.state || "").split(" ").filter(Boolean)) known(c.states, st, "stan");
        for (const n of Object.keys(l.vars || {})) known(c.variables, n, "zmienna");
        if (l.hook) known(c.hooks, l.hook, "hook");
        for (const m of Object.keys(l.markers || {})) known((c.hooks || {})[l.hook]?.markers || (c.hooks || {})[l.hook], m, "znacznik");
        return ui.look(l);
      },
    }),
    /** Treść widoku do `hejka.views.open` – sprawdzona. */
    view: (title, blocks, extra) => check(Object.assign({ title, blocks }, extra)),
    /** Obsługa `view-event` widoku `view`; działanie bez funkcji trafia do `other` (jeśli jest). */
    on: (view, handlers) => (ev) => {
      if (ev.view !== view) return undefined;
      const name = eventName(ev);
      const fn = Object.prototype.hasOwnProperty.call(handlers, name) ? handlers[name] : handlers.other;
      return fn ? fn(ev) : undefined;
    },
  });
})();
