// Widoki wtyczek sieci (API 3, od 0.9.8, akcje „view-open”, „view-close”): zakładka na widok, bloki
// tekstu, listy (wybór elementu), tabeli (wybór wiersza z identyfikatorem), galerii, pól i przycisków.
// Od 0.9.15 (szablony Lit): sekcje (blok `section`) z nawigacją z boku – na telefonie rząd zakładek u góry
// (wzór: ustawienia serwera w kliencie Discorda), pola wyboru (`options`), przełączniki (`check`), pola
// wysyłane od razu po zmianie (`send` → `view-event` z `field`), przyciski ostrzegawcze (`danger`).
// Od 0.9.20 („Widoki dodatków 2”): grupy, ikony i liczniki sekcji (telefon `touch-modern`: poziom 0 – lista
// działów, poziom 1 – dział), pasek niezapisanych zmian (`commit: "bar"` → `action: "save"`), bogatsze listy
// (kolor, ikona, licznik, wcięcie, nagłówki, przełącznik w wierszu, menu „⋮”, filtr, przeciąganie), przycisk
// główny (`primary`), podstrony (`back` → `action: "back"`, `tabs` → `tab` z numerem; telefon: następny poziom),
// zmiana działu (`section` z numerem),
// uprawnienia (`perms`: przełącznik albo trzy stany), pola koloru, liczby, przedziału, wybór kartami i symbolami,
// menu i obrazki wierszy tabeli, ostrzeżenie (`notice`), karta osoby (`person`), plik użytkownika (pole `image`,
// przycisk z `file`), szkielety okna (`layout`: `settings`, `form`, `master-detail`, `wizard`) i bloki układu
// (`row`, `card`, `collapse`, `divider`), czekanie na wtyczkę (`busy`; `rev` widoku rośnie z każdą jej odpowiedzią).
// Od 0.9.25: odświeżanie widoku (`refresh: true` → `action: "refresh"`) – gest, przycisk, F5.
// Kontrakt okien (`ui-contract.json`): `part`, `state`, `vars` na elementach (`data-hk-part`, `data-hk-state`, zmienne
// `--px-…`), hooki (szablon ze skórki albo wtyczki zamiast wbudowanego wiersza lub bloku, także czekania `busy`).
// Dane sprawdził rdzeń; Lit wstawia je jako tekst. Działania idą do wtyczki („view-event”), zamknięcie
// zakładki – „view-closed”.
"use strict";

const { invoke, listen, $, notice } = Hejka;
const appWindow = window.__TAURI__.window.getCurrentWindow();

let list = [];
/** Pokazany widok: „konto albo dodatek/identyfikator”. */
let active = null;
/** Stan okna na widok: wpisane wartości pól, ostatnie wartości od wtyczki, wybrana sekcja, filtry list,
 *  przełączniki i kolejność zmienione w oknie (do odpowiedzi wtyczki). */
const state = new Map();
/** Układ telefonu (`touch-modern`) – poziomy widoku; `null` na komputerze. */
let phone = null;

const viewKey = (o, view) => `${o.addon || o.account}/${view}`;
const keyOf = (v) => viewKey(v, v.view.view);
/** „Wtyczka – konto”; wtyczka bez konta (od 0.9.20) – sama nazwa. */
const sourceOf = (v) => (v.jid ? `${v.plugin} – ${Hejka.accountShort(v.jid)}` : v.plugin);
/** Wszystkie bloki widoku, także z niepokazanych zakładek podstrony. */
const blocksOf = (v) => flat([...v.view.blocks, ...(v.view.tabs || []).flatMap((t) => t.blocks),
  ...(v.view.detail ? v.view.detail.blocks : [])]);
/** Bloki razem z zagnieżdżonymi w blokach układu. */
const flat = (blocks) => blocks.flatMap((b) => (b.blocks ? [b, ...flat(b.blocks)] : [b]));
/** Podstrona: widok z powrotem albo zakładkami. */
const isSub = (v) => !!(v.view.back || v.view.tabs);
const pageOf = (v) => (isSub(v) ? `${v.view.back || ""}\n${v.view.title}` : v.view.steps ? `krok\n${v.view.step}` : "");
const fieldsOf = (v) => blocksOf(v).filter((b) => b.kind === "fields").flatMap((b) => b.fields)
  .filter((f) => !f.image); // pole obrazka nie ma wartości – plik idzie od razu
/** Pola z paskiem zapisu (`commit: "bar"`) bez `send`. */
const barFieldsOf = (v) => blocksOf(v).filter((b) => b.kind === "fields" && b.commit === "bar")
  .flatMap((b) => b.fields).filter((f) => !f.send && !f.image);

function stateOf(v) {
  const k = keyOf(v);
  if (!state.has(k)) {
    const filter = {};
    state.set(k, { typed: {}, server: {}, section: 0, msection: null, filter, mainFilter: filter, local: {},
      page: "", tab: 0, nav: [], mainScroll: 0, scrollTo: null, told: null, backSent: 0, rev: 0, waiting: new Set(),
      header: null, open: {}, missing: new Set(), detail: false, detailRev: 0, hooks: new Map() });
  }
  const s = state.get(k);
  if (s.rev !== v.view.rev) { // wtyczka odpowiedziała
    s.rev = v.view.rev;
    s.backSent = 0;
    s.waiting.clear();
  }
  // Wejście na podstronę, przejście na inną albo powrót: wpisane wartości należą do poprzedniej strony (rola A i B
  // mają te same nazwy pól); filtr i przewinięcie strony głównej wracają razem z nią.
  const page = pageOf(v);
  if (s.page !== page) {
    if (!s.page) s.mainScroll = $("#view").scrollTop;
    Object.assign(s, { page, tab: 0, typed: {}, server: {}, local: {}, backSent: 0, missing: new Set(),
      filter: page ? {} : s.mainFilter, scrollTo: page ? 0 : s.mainScroll });
  }
  // Wartość, którą wtyczka zmieniła, zastępuje wpisaną; pozostałe wpisane zostają po odświeżeniu.
  for (const f of fieldsOf(v)) {
    if (s.server[f.name] !== f.value || !(f.name in s.typed)) s.typed[f.name] = f.value;
    s.server[f.name] = f.value;
  }
  return s;
}

/** Stan zmieniony w oknie (przełącznik, kolejność) – do czasu, aż wtyczka przyśle inną wartość. */
function localValue(s, key, server) {
  const l = s.local[key];
  if (l && l.server === server) return l.value;
  delete s.local[key];
  return server;
}
const setLocal = (s, key, server, value) => { s.local[key] = { server, value }; };

/** Wartości pól widoku (wszystkich sekcji, także niepokazanych). */
function values(v) {
  const s = stateOf(v);
  const out = {};
  for (const f of fieldsOf(v)) out[f.name] = s.typed[f.name] ?? f.value;
  return out;
}

/** Puste pola `required` – zaznacza je i mówi, czego brakuje; `true`, gdy wszystko jest. */
function complete(v, fields) {
  const s = stateOf(v);
  const bad = fields.filter((f) => f.required && !String(s.typed[f.name] ?? f.value).trim());
  s.missing = new Set(bad.map((f) => f.name));
  render();
  if (bad.length) notice(tr("Uzupełnij: {fields}", { fields: bad.map((f) => f.label || f.name).join(", ") }));
  return !bad.length;
}

/** Zmienione, niezapisane pola paska zapisu. */
function dirty(v) {
  const s = stateOf(v);
  return barFieldsOf(v).filter((f) => (s.typed[f.name] ?? f.value) !== f.value);
}

async function send(v, extra) {
  try {
    await invoke("plugin_view_event", { account: v.account, addon: v.addon, view: v.view.view, block: null, item: null, action: null,
      field: null, value: null, menu: null, order: null, tab: null, section: null, file: null, remove: null,
      values: values(v), ...extra });
    return true;
  } catch (e) {
    notice(e);
    return false;
  }
}

/** Inny dział na ekranie (`i`) – wtyczka dostaje `section` z numerem, np. żeby dociągnąć jego dane. Pierwszy dział
 *  jest otwarty od początku, więc bez zdarzenia. Porównanie po nazwie: numer zmienia się, gdy działów przybywa. */
function tellSection(v, sections, i) {
  if (isSub(v) || i === null || !sections[i]) return;
  const s = stateOf(v);
  const { title } = sections[i];
  if (s.told === null) s.told = sections[0].title;
  if (s.told === title) return;
  s.told = title;
  send(v, { section: i });
}

/** Najdłuższe czekanie na odpowiedź wtyczki – potem przycisk znowu działa. */
const WAIT_MS = 30000;
/** Działanie z czekaniem: `key` zostaje zablokowany, aż wtyczka przyśle nową treść widoku. */
async function sendWaiting(v, key, extra) {
  const s = stateOf(v);
  const free = () => { if (s.waiting.delete(key)) render(); };
  s.waiting.add(key);
  render();
  const rev = s.rev;
  if (!await send(v, extra)) return free();
  setTimeout(() => { if (s.rev === rev) free(); }, WAIT_MS);
}

/** Odświeżenie widoku z `refresh` (od 0.9.25): gest i przycisk w pasku na telefonie, na komputerze przycisk i F5. */
function refresh(v) {
  if (v && v.view.refresh && !stateOf(v).waiting.has("refresh")) sendWaiting(v, "refresh", { action: "refresh" });
}

const ACCEPT = { image: "image/png,image/jpeg,image/gif,image/webp", audio: "audio/ogg,audio/mpeg,.ogg,.mp3" };
/** Wybór pliku (systemowy – także na Androidzie): `{name, data}` w base64; `null` – za duży albo nieczytelny. */
function pickFile(kind, max, done) {
  const input = Hejka.h("input", { type: "file", accept: ACCEPT[kind], hidden: true });
  input.addEventListener("cancel", () => input.remove());
  input.addEventListener("change", () => {
    const file = input.files && input.files[0];
    input.remove();
    if (!file) return;
    if (file.size > max) return notice(tr("Plik jest za duży (najwięcej {max} KiB)", { max: Math.floor(max / 1024) }));
    const r = new FileReader();
    r.onload = () => { const url = String(r.result); done({ name: file.name, data: url.slice(url.indexOf(",") + 1) }); };
    r.onerror = () => notice(tr("Nie udało się odczytać pliku"));
    r.readAsDataURL(file);
  });
  document.body.append(input);
  input.click();
}

const imageSrc = (img) => `data:${img.type};base64,${img.data}`;
/** Kolor z danych (rdzeń sprawdził `#rrggbb`) – przez CSSOM, bo CSP nie dopuszcza atrybutu `style`. */
const colorVar = (name, color) => Lit.ref((el) => { if (el) el.style.setProperty(name, color || ""); });
/** Zmienne wtyczki (`vars`, sprawdzone w rdzeniu) na elemencie. */
const varsRef = (vars) => Lit.ref((el) => {
  if (!el) return;
  for (const n of el.hkVars || []) if (!vars || !(n in vars)) el.style.removeProperty(n);
  el.hkVars = Object.keys(vars || {});
  for (const n of el.hkVars) el.style.setProperty(n, vars[n]);
});

/** Wygląd okien wtyczek (`plugin_view_style`): identyfikator dodatku → `{css, skin_css, templates, default_templates}`. */
const styles = new Map();
async function loadStyles(again) {
  const ids = [...new Set(list.map((v) => v.source).filter(Boolean))];
  if (!again && ids.every((id) => styles.has(id))) return;
  await Promise.all(ids.map(async (id) => {
    if (!again && styles.has(id)) return;
    try { styles.set(id, await invoke("plugin_view_style", { id })); } catch (e) { styles.set(id, {}); console.warn("wygląd okien wtyczki", id, e); }
  }));
  const all = [...styles.values()];
  Hejka.setPluginStyles(all.map((x) => x.css || "").join("\n"), all.map((x) => x.skin_css || "").join("\n"));
}
/** Węzeł hooka `name` albo `null` (nie ma szablonu – wygląd programu). */
function hookNode(v, name, key, values, slots, actions) {
  const st = styles.get(v.source) || {};
  const trees = [(st.templates || {})[name], (st.default_templates || {})[name]];
  return Hejka.hook(stateOf(v).hooks, `${name}/${key}`, trees, { values, slots, actions });
}
/** Okno wtyczki dla arkuszy: czyje i który widok. */
function markPlugin(v, ...els) {
  for (const el of els) {
    if (v.source) el.dataset.hkPlugin = v.source; else delete el.dataset.hkPlugin;
    el.dataset.hkView = v.view.view;
  }
}

const isMobile = () => document.documentElement.classList.contains("mobile");

/** Obrazek z pliku: podgląd, „Wybierz plik…”, „Usuń”. */
function imageField(v, f) {
  const { html, nothing } = Lit;
  const name = f.label || f.name;
  const key = `field:${f.name}`;
  const wait = stateOf(v).waiting.has(key);
  const pick = () => pickFile("image", f.max_bytes, (file) => sendWaiting(v, key, { field: f.name, file }));
  return html`<div class="field view-group-field"><span class="view-field-name">${name}</span>
    <div class="view-image-field"><div class=${`view-image view-image-${f.image}`}>${wait
      ? html`<span class="busy-wait view-wait" role="status" aria-label=${tr("Czekaj")}></span>`
      : f.preview ? html`<img src=${imageSrc(f.preview)} alt=${name}>` : html`<span aria-hidden="true">+</span>`}</div>
      <div class="view-image-buttons"><button type="button" class="button" ?disabled=${wait} @click=${pick}>${tr("Wybierz plik…")}</button>
      ${f.preview ? html`<button type="button" class="button" ?disabled=${wait}
        @click=${() => sendWaiting(v, key, { field: f.name, remove: true })}>${tr("Usuń")}</button>` : nothing}</div></div>
    ${f.description ? html`<span class="dim field-desc">${f.description}</span>` : nothing}</div>`;
}

function field(v, f, bar) {
  const { html, nothing, classMap } = Lit;
  if (f.image) return imageField(v, f);
  const s = stateOf(v);
  const value = s.typed[f.name] ?? f.value;
  const collect = bar && !f.send; // zmiana czeka na „Zapisz” paska
  const set = (val, now) => {
    s.typed[f.name] = val;
    if (val) s.missing.delete(f.name);
    if (now && f.send) send(v, { field: f.name });
    if (collect) render();
  };
  const changed = collect && value !== f.value;
  const missing = s.missing.has(f.name);
  const desc = f.description ? html`<span class="dim field-desc">${f.description}</span>` : Lit.nothing;
  if (f.check) {
    // Etykieta po lewej, przełącznik po prawej, opis pod spodem (A0 – nie kolumna `label.field`).
    return html`<label class=${classMap({ field: true, "field-check": true, "view-changed": changed })}>
      <span class="field-check-label">${f.label || f.name}</span>
      <input type="checkbox" class="view-switch" role="switch" .checked=${value === "1"}
        @change=${(e) => set(e.target.checked ? "1" : "", true)}>${desc}</label>`;
  }
  const cls = (extra) => classMap({ field: true, "view-changed": changed, ...extra });
  const name = f.label || f.name;
  if (f.color) return colorField(f, value, set, cls({ "view-group-field": true }), desc);
  if (f.range) return rangeField(f, value, set, cls({ "view-group-field": true, "range-field": true }), desc);
  if (f.number) {
    const { min, max, step } = f.number;
    const ok = (t) => /^-?\d+$/.test(t.trim()) && Number(t) >= min && Number(t) <= max;
    return html`<label class=${cls({})}>${name}<input type="number" inputmode=${min < 0 ? "text" : "numeric"} min=${min}
      max=${max} step=${step} .value=${Lit.live(value)} @change=${(e) => {
        // Poza granicami albo nie liczba – najbliższa dozwolona albo poprzednia wartość.
        const n = Math.round(Number(e.target.value));
        const t = e.target.value.trim();
        const next = ok(t) ? String(Number(t)) : t && Number.isFinite(n) ? String(Math.min(max, Math.max(min, n))) : value;
        e.target.value = next;
        if (next !== value) set(next, true);
      }}>${desc}</label>`;
  }
  if (f.options && (f.symbols || f.choice === "cards")) {
    const cards = !f.symbols;
    return html`<div class=${cls({ "view-group-field": true })}><span class="view-field-name">${name}</span>
      <div class=${cards ? "view-cards" : "symbols"} role="radiogroup" aria-label=${name}
        @keydown=${radioKeys}>${f.options.map((o, i) => html`<button type="button" role="radio"
        class=${cards ? "view-card-option" : "symbol"} aria-checked=${String(o.value === value)}
        tabindex=${o.value === value ? 0 : -1}
        @click=${() => { if (o.value !== value) { set(o.value, true); render(); } }}>
        ${cards ? html`<span class="view-card-mark" aria-hidden="true"></span><span class="view-card-text">
            <span class="view-card-label">${o.label}</span>${o.description
              ? html`<span class="dim view-card-desc">${o.description}</span>` : Lit.nothing}</span>`
          : html`<span class="sym" aria-hidden="true">${f.symbols[i]}</span><span>${o.label}</span>`}</button>`)}
      </div>${desc}</div>`;
  }
  if (f.options) {
    return html`<label class=${classMap({ field: true, "view-changed": changed })}>${f.label || f.name}
      <select .value=${value} @change=${(e) => set(e.target.value, true)}>
        ${f.options.map((o) => html`<option value=${o.value} ?selected=${o.value === value}>${o.label}</option>`)}
      </select>${desc}</label>`;
  }
  // Tekst: zmiana wysyłana po opuszczeniu pola (Enter w jednym wierszu też); w pasku zapisu – od razu licznik.
  const onInput = (e) => { if (collect) set(e.target.value); else s.typed[f.name] = e.target.value; };
  const input = f.multiline
    ? html`<textarea maxlength=${f.max} placeholder=${f.placeholder || nothing} aria-required=${f.required ? "true" : nothing}
        .value=${Lit.live(value)} @input=${onInput}
        @change=${(e) => set(e.target.value, true)}></textarea>`
    : html`<input type=${f.password ? "password" : "text"} autocomplete=${f.password ? "new-password" : "off"} maxlength=${f.max} placeholder=${f.placeholder || nothing}
        aria-required=${f.required ? "true" : nothing} .value=${Lit.live(value)}
        @input=${onInput} @change=${(e) => set(e.target.value, true)}>`;
  return html`<label class=${classMap({ field: true, "view-changed": changed, "view-missing": missing })}>
    <span>${f.label || f.name}${f.required ? html`<span class="view-required" aria-hidden="true"> *</span>` : nothing}</span>${input}${desc}</label>`;
}

/** Strzałki w grupie przycisków wyboru (role `radio`): następna/poprzednia możliwość. */
function radioKeys(ev) {
  const by = { ArrowRight: 1, ArrowDown: 1, ArrowLeft: -1, ArrowUp: -1 }[ev.key];
  if (!by) return;
  const all = [...ev.currentTarget.querySelectorAll("[role=radio]")];
  const next = all[(all.indexOf(ev.target) + by + all.length) % all.length];
  ev.preventDefault();
  next.focus();
  next.click();
}

/** Kolor: próbka z wyborem systemu, paleta i zapis `#rrggbb`. */
function colorField(f, value, set, cls, desc) {
  const { html, nothing } = Lit;
  const name = f.label || f.name;
  const pick = (c) => { if (c !== value) { set(c, true); render(); } };
  return html`<div class=${cls}><span class="view-field-name">${name}</span><div class="view-color">
    <input type="color" aria-label=${name} .value=${Lit.live(value)} @change=${(e) => pick(e.target.value.toLowerCase())}>
    ${f.palette.length ? html`<div class="view-palette" role="group" aria-label=${tr("{name} – paleta", { name })}>${f.palette.map((c) => html`<button
      type="button" class="view-swatch" title=${c} aria-label=${c} aria-pressed=${String(c === value)}
      ${colorVar("--view-color", c)} @click=${() => pick(c)}></button>`)}</div>` : nothing}
    <code class="dim">${value}</code></div>${desc}</div>`;
}

/** Przedział „od–do” na dwóch suwakach jednej osi (jak w oknie `dialog`); wartość „od,do”. */
function rangeField(f, value, set, cls, desc) {
  const { html } = Lit;
  const name = f.label || f.name;
  const { min, max } = f.range;
  const [a, b] = value.split(",").map(Number);
  const pct = (n) => ((n - min) / (max - min)) * 100;
  const move = (ev, low) => {
    // Suwaki się nie mijają: „od” kończy się na „do” i odwrotnie.
    const n = low ? Math.min(Number(ev.target.value), b) : Math.max(Number(ev.target.value), a);
    ev.target.value = n;
    set(low ? `${n},${b}` : `${a},${n}`, ev.type === "change");
    render();
  };
  const slider = (low) => html`<input type="range" min=${min} max=${max} step="1" .value=${Lit.live(String(low ? a : b))}
    aria-label=${low ? tr("{name} – od", { name }) : tr("{name} – do", { name })} @input=${(e) => move(e, low)} @change=${(e) => move(e, low)}>`;
  return html`<div class=${cls}><span class="view-field-name">${name}<span class="range-value">${a} – ${b}</span></span>
    <div class="range"><div class="range-fill" ${Lit.ref((el) => {
      if (el) { el.style.left = `${pct(a)}%`; el.style.right = `${100 - pct(b)}%`; }
    })}></div>${slider(true)}${slider(false)}</div>${desc}</div>`;
}

function openMenu(v, blockId, it, entries, at) {
  const r = at.getBoundingClientRect();
  Hejka.popup(entries.map((label, i) => ({ label, action: () => send(v, { block: blockId, item: it.id, menu: i }) })),
    r.right, r.bottom, { head: { name: it.label } });
}

/** Menu „⋮” elementu: na komputerze rozwijane, na telefonie arkusz (`Hejka.popup`). */
function menuButton(v, blockId, it, entries) {
  const { html } = Lit;
  return html`<button type="button" class="view-more" aria-label=${tr("Więcej: {label}", { label: it.label })} title=${tr("Więcej")}
    @click=${(ev) => { ev.stopPropagation(); openMenu(v, blockId, it, entries, ev.currentTarget); }}>⋮</button>`;
}

function filterBox(b, s) {
  const { html } = Lit;
  return html`<input type="search" class="view-filter" placeholder=${b.filter} aria-label=${b.filter}
    .value=${Lit.live(s.filter[b.id] || "")} @input=${(e) => { s.filter[b.id] = e.target.value; render(); }}>`;
}

/** Przestawienie elementu listy (przeciąganie za uchwyt, Alt+↑/↓) – kolejność od razu do wtyczki. */
function moveItem(v, b, items, from, to) {
  to = Math.max(0, Math.min(items.length - 1, to));
  if (from === to) return;
  const ids = items.map((it) => it.id);
  const [x] = ids.splice(from, 1);
  ids.splice(to, 0, x);
  setLocal(stateOf(v), `order:${b.id}`, b.items.map((it) => it.id).join(","), ids);
  render();
  send(v, { block: b.id, order: ids });
}

/** Uchwyt przeciągania (mysz i palec): wiersz idzie za wskaźnikiem, po puszczeniu – nowe miejsce. */
function dragHandle(v, b, items, i) {
  const { html } = Lit;
  let start = null;
  const row = (ev) => ev.currentTarget.closest(".view-item");
  const down = (ev) => {
    if (ev.button !== 0) return;
    ev.preventDefault();
    ev.stopPropagation();
    start = { y: ev.clientY, id: ev.pointerId };
    try { ev.currentTarget.setPointerCapture(ev.pointerId); } catch { /* wskaźnik już puszczony */ }
  };
  const move = (ev) => {
    if (!start || ev.pointerId !== start.id) return;
    const r = row(ev);
    if (r) { r.classList.add("view-dragging"); r.style.transform = `translateY(${ev.clientY - start.y}px)`; }
  };
  const up = (ev) => {
    if (!start || ev.pointerId !== start.id) return;
    const r = row(ev);
    const by = Math.round((ev.clientY - start.y) / ((r && r.offsetHeight) || 40));
    if (r) { r.classList.remove("view-dragging"); r.style.transform = ""; }
    start = null;
    if (by) moveItem(v, b, items, i, i + by);
  };
  return html`<span class="view-handle" title=${tr("Przeciągnij, aby przestawić (Alt+↑/↓)")} aria-hidden="true"
    @pointerdown=${down} @pointermove=${move} @pointerup=${up} @pointercancel=${up}
    @click=${(e) => e.stopPropagation()}>⠿</span>`;
}

function listBlock(v, b) {
  const { html, nothing, classMap } = Lit;
  const s = stateOf(v);
  const ordered = localValue(s, `order:${b.id}`, b.items.map((it) => it.id).join(","));
  let items = b.items;
  if (Array.isArray(ordered)) {
    const by = new Map(b.items.map((it) => [it.id, it]));
    items = ordered.map((id) => by.get(id)).filter(Boolean);
  }
  const q = (s.filter[b.id] || "").toLowerCase();
  const shown = q ? items.filter((it) => !it.header && `${it.label} ${it.description || ""}`.toLowerCase().includes(q))
    : items;
  const pick = (it) => {
    if (it.header) return;
    openDetail(v, b);
    send(v, { block: b.id, item: it.id });
  };
  const toggle = (it, on) => {
    const val = on ? "1" : "";
    setLocal(s, `toggle:${b.id}:${it.id}`, it.toggle, val);
    send(v, { block: b.id, item: it.id, value: val });
  };
  const row = (it) => {
    const i = items.indexOf(it);
    const tg = it.toggle === null || it.toggle === undefined ? null : localValue(s, `toggle:${b.id}:${it.id}`, it.toggle);
    const sw = () => html`<input type="checkbox" class="view-switch" role="switch" aria-label=${it.label}
        .checked=${tg === "1"} @click=${(e) => e.stopPropagation()} @change=${(e) => toggle(it, e.target.checked)}>`;
    const own = it.hook && hookNode(v, it.hook, `${b.id}/${it.id}`, it.values, {
      image: it.image ? html`<img src=${imageSrc(it.image)} alt=${it.label}>` : null,
      toggle: tg !== null ? sw() : null,
      menu: it.menu ? menuButton(v, b.id, it, it.menu) : null,
      handle: b.reorder && !q ? dragHandle(v, b, items, i) : null,
    }, {
      select: () => pick(it), open: () => pick(it),
      toggle: () => { if (tg !== null) { toggle(it, tg !== "1"); render(); } },
      menu: (ev) => { if (it.menu) openMenu(v, b.id, it, it.menu, ev.currentTarget); },
    });
    return html`<li data-hk-part=${it.part || nothing} data-hk-state=${it.state || nothing} ${varsRef(it.vars)}
      class=${classMap({ "view-item": true, "view-hooked": !!own, "view-item-header": !!it.header,
        "view-item-selected": !!it.selected, [`view-indent-${it.indent}`]: !!it.indent })}
      tabindex=${it.header ? -1 : 0} aria-current=${it.selected ? "true" : nothing}
      @click=${() => pick(it)}
      @contextmenu=${(ev) => { if (it.menu) { ev.preventDefault(); openMenu(v, b.id, it, it.menu, ev.currentTarget); } }}
      @keydown=${(ev) => {
        if (ev.key === "Enter") pick(it);
        else if (b.reorder && !q && ev.altKey && (ev.key === "ArrowUp" || ev.key === "ArrowDown")) {
          ev.preventDefault();
          moveItem(v, b, items, i, i + (ev.key === "ArrowUp" ? -1 : 1));
        }
      }}>
      ${own || html`${b.reorder && !q ? dragHandle(v, b, items, i) : nothing}
      ${it.color ? html`<span class="view-dot" ${colorVar("--view-color", it.color)}></span>` : nothing}
      ${it.icon ? html`<span class="view-item-icon" aria-hidden="true">${it.icon}</span>` : nothing}
      ${it.image ? html`<img src=${imageSrc(it.image)} alt=${it.label}>` : nothing}
      <div class="view-item-text"><span class="view-item-label">${it.label}</span>
        ${it.description ? html`<span class="dim view-item-desc">${it.description}</span>` : nothing}</div>
      ${it.badge ? html`<span class="view-count">${it.badge}</span>` : nothing}
      ${tg !== null ? sw() : nothing}
      ${it.menu ? menuButton(v, b.id, it, it.menu) : nothing}
      ${it.open ? html`<span class="view-chev" aria-hidden="true">›</span>` : nothing}`}
    </li>`;
  };
  return html`${b.filter ? filterBox(b, s) : nothing}
    ${shown.length ? html`<ul class="view-list">${Lit.repeat(shown, (it) => it.id, row)}</ul>`
      : html`<p class="dim view-empty">${q ? tr("Nic nie pasuje.") : b.empty || tr("Brak pozycji.")}</p>`}`;
}

/** Uprawnienia w grupach: przełącznik (`toggle`) albo ✕ / ／ / ✓ (`tri`); zmiana od razu do wtyczki. */
const TRI = [["deny", "✕", tr("Odmów")], ["inherit", "／", tr("Dziedzicz")], ["allow", "✓", tr("Zezwól")]];
function permsBlock(v, b) {
  const { html, nothing, classMap } = Lit;
  const s = stateOf(v);
  const q = (s.filter[b.id] || "").toLowerCase();
  const groups = b.groups.map((g) => ({ ...g,
    items: q ? g.items.filter((it) => `${it.label} ${it.description}`.toLowerCase().includes(q)) : g.items }))
    .filter((g) => g.items.length);
  const set = (it, val) => {
    setLocal(s, `perm:${b.id}:${it.id}`, it.value, val);
    render();
    send(v, { block: b.id, item: it.id, value: val });
  };
  const row = (it) => {
    const val = localValue(s, `perm:${b.id}:${it.id}`, it.value);
    const text = html`<span class="view-perm-text"><span class="view-perm-label">${it.label}</span>
      ${it.description ? html`<span class="dim view-perm-desc">${it.description}</span>` : nothing}</span>`;
    if (b.mode === "tri") {
      return html`<div class="view-perm">${text}<div class="view-tri" role="radiogroup" aria-label=${it.label}>
        ${TRI.map(([key, sign, name]) => html`<button type="button" role="radio" aria-checked=${String(val === key)}
          aria-label=${name} title=${name} class=${classMap({ [`view-tri-${key}`]: true, active: val === key })}
          @click=${() => { if (val !== key) set(it, key); }}>${sign}</button>`)}</div></div>`;
    }
    return html`<label class="view-perm">${text}<input type="checkbox" class="view-switch" role="switch"
      .checked=${Lit.live(val === "1")} @change=${(e) => set(it, e.target.checked ? "1" : "")}></label>`;
  };
  return html`${b.filter ? filterBox(b, s) : nothing}
    ${groups.length ? groups.map((g) => html`<div class="view-perm-group" role="group" aria-label=${g.title || nothing}>
      ${g.title ? html`<h3 class="view-nav-group">${g.title}</h3>` : nothing}
      ${Lit.repeat(g.items, (it) => it.id, row)}</div>`)
      : html`<p class="dim view-empty">${q ? tr("Nic nie pasuje.") : tr("Brak pozycji.")}</p>`}`;
}

function button(v, btn) {
  const { html, nothing, classMap } = Lit;
  const { wait, click } = buttonAct(v, btn);
  return html`<button type="button" class=${classMap({ button: true, danger: !!btn.danger, primary: !!btn.primary })}
    data-hk-part=${btn.part || nothing} data-hk-state=${btn.state || nothing} ${varsRef(btn.vars)}
    ?disabled=${wait} aria-busy=${String(wait)} @click=${click}>${wait
      ? html`<span class="busy-wait view-wait" aria-hidden="true"></span>` : nothing}${btn.label}</button>`;
}

/** Działanie przycisku: wybór pliku, czekanie na wtyczkę (`busy`). */
function buttonAct(v, btn) {
  const { html, nothing, classMap } = Lit;
  const wait = stateOf(v).waiting.has(btn.id);
  const act = (extra) => (btn.busy ? sendWaiting(v, btn.id, extra) : send(v, extra));
  const click = () => (btn.file ? pickFile(btn.file, btn.max_bytes, (file) => act({ action: btn.id, file }))
    : act({ action: btn.id }));
  return { wait, click };
}

/** Blok: czekanie, hook z szablonu albo wbudowany; część i stan z kontraktu – na osobnym elemencie wokół. */
function block(v, b) {
  const { html, nothing } = Lit;
  const body = b.busy ? busyBlock(v, b) : hookBlock(v, b) || plainBlock(v, b);
  if (!b.part && !b.state && !b.vars) return body;
  return html`<div class="view-part" data-hk-part=${b.part || nothing} data-hk-state=${b.state || nothing} ${varsRef(b.vars)}>${body}</div>`;
}

/** Czekanie na wtyczkę: koło programu albo hook z własną animacją (tylko tu działa `infinite`). */
function busyBlock(v, b) {
  const { html } = Lit;
  const own = b.busy !== "wait" && hookNode(v, b.busy, b.id, b.values);
  if (own) return html`<div class="view-busy-own" role="status" data-hk-busy="">${own}</div>`;
  return html`<div class="view-busy" role="status" aria-label=${tr("Czekaj")} data-hk-busy=""><span class="busy-wait view-wait"></span></div>`;
}

function hookBlock(v, b) {
  if (!b.hook) return null;
  const { html } = Lit;
  const { open } = stateOf(v);
  const key = b.id || b.title;
  return hookNode(v, b.hook, b.id, b.values, {
    content: plainBlock(v, b),
    image: b.image ? html`<img src=${imageSrc(b.image)} alt="">` : null,
  }, {
    open: () => { if (b.button) { const a = buttonAct(v, b.button); if (!a.wait) a.click(); } },
    toggle: () => { if (b.kind === "collapse") { open[key] = !(open[key] ?? b.open); render(); } },
  });
}

function plainBlock(v, b) {
  const { html, nothing } = Lit;
  switch (b.kind) {
    case "text":
      return b.style === "heading" ? html`<h2 class="plugin-text">${b.text}</h2>`
        : html`<p class=${b.style === "dim" ? "dim plugin-text" : "plugin-text"}>${b.text}</p>`;
    case "list":
      return listBlock(v, b);
    case "table":
      return html`<div class="panel"><div class="box"><table class="results">
        <thead><tr>${b.columns.map((c) => html`<th>${c}</th>`)}${b.rowMenu ? html`<th class="view-row-menu"></th>` : nothing}</tr></thead>
        <tbody>${b.rows.map((r) => html`<tr class=${r.id ? "pickable" : ""}
          data-hk-part=${r.part || nothing} data-hk-state=${r.state || nothing} ${varsRef(r.vars)}
          @click=${() => { if (r.id) { openDetail(v, b); send(v, { block: b.id, item: r.id }); } }}>
          ${r.cells.map((c, i) => html`<td>${i === 0 && r.image
            ? html`<img class="view-cell-image" src=${imageSrc(r.image)} alt="">` : nothing}${c}</td>`)}
          ${b.rowMenu ? html`<td class="view-row-menu">${r.id
            ? menuButton(v, b.id, { id: r.id, label: r.cells[0] || "" }, b.rowMenu) : nothing}</td>` : nothing}</tr>`)}
        </tbody></table></div></div>`;
    case "notice":
      return html`<div class="view-notice view-notice-${b.tone}" role=${b.tone === "info" ? "note" : "alert"}>
        <p class="plugin-text">${b.text}</p>${b.buttons.length ? html`<div class="view-notice-buttons">
          ${b.buttons.map((btn) => button(v, btn))}</div>` : nothing}</div>`;
    case "person":
      return html`<div class="plugin-card"><div class="avatar card-photo">${b.image
          ? html`<img src=${imageSrc(b.image)} alt=${b.name}>` : nothing}</div>
        <div class="card-body"><h2>${b.name}</h2>${b.details.length ? html`<dl>${b.details.map(([l, x]) => html`<dt>${l}</dt><dd>${x}</dd>`)}</dl>`
          : nothing}</div></div>`;
    case "images":
      return html`<div class="view-gallery">${b.images.map((it) => html`<figure>
        <img src=${imageSrc(it.image)} alt=${it.label || ""}>
        ${it.label ? html`<figcaption class="dim">${it.label}</figcaption>` : nothing}</figure>`)}</div>`;
    case "fields":
      return html`<form class=${b.inline ? "form view-inline" : "form"} novalidate @submit=${(ev) => ev.preventDefault()}>
        ${b.fields.map((f) => (f.width || b.inline ? html`<div class=${`view-w-${f.width || "m"}`}>${field(v, f, b.commit === "bar")}</div>`
          : field(v, f, b.commit === "bar")))}</form>`;
    case "row":
      return html`<div class="view-row">${b.blocks.map((x) => html`<div class="view-col">${block(v, x)}</div>`)}</div>`;
    case "card":
      return html`<section class="view-card">${b.title || b.button ? html`<header class="view-card-head"><h3>${b.title}</h3>
        ${b.button ? button(v, b.button) : nothing}</header>` : nothing}${b.blocks.map((x) => block(v, x))}</section>`;
    case "collapse": {
      const { open } = stateOf(v);
      const key = b.id || b.title;
      return html`<details class="view-collapse" ?open=${open[key] ?? b.open} @toggle=${(e) => { open[key] = e.target.open; }}>
        <summary>${b.title}</summary><div class="view-collapse-body">${b.blocks.map((x) => block(v, x))}</div></details>`;
    }
    case "divider":
      return html`<hr class="view-divider">`;
    case "perms":
      return permsBlock(v, b);
    case "buttons":
      return html`<footer class="view-buttons">${b.buttons.map((btn) => button(v, btn))}</footer>`;
    default:
      return nothing;
  }
}

/** Bloki przed pierwszą sekcją (zawsze widoczne) i sekcje `{title, group, icon, badge, danger, blocks}`. */
function split(blocks) {
  const head = [];
  const sections = [];
  for (const b of blocks) {
    if (b.kind === "section") sections.push({ ...b, blocks: [] });
    else (sections.length ? sections[sections.length - 1].blocks : head).push(b);
  }
  return { head, sections };
}

/** Pasek niezapisanych zmian: „Cofnij” tylko w oknie, „Zapisz” – `save` z wartościami zmienionych pól. */
function saveBar(v) {
  const { html, nothing } = Lit;
  const d = dirty(v);
  if (!d.length) return nothing;
  const s = stateOf(v);
  const short = isMobile();
  const undo = () => { for (const f of d) s.typed[f.name] = f.value; render(); };
  const save = () => {
    if (!complete(v, barFieldsOf(v))) return;
    const changed = {};
    for (const f of d) changed[f.name] = s.typed[f.name];
    send(v, { action: "save", values: changed });
  };
  return html`<div class="view-savebar" role="status">
    <span class="view-savebar-text">${short ? tr("Zmiany: {count}", { count: d.length }) : tr("Masz niezapisane zmiany ({count})", { count: d.length })}</span>
    <button type="button" class="button view-undo" @click=${undo}>${tr("Cofnij")}</button>
    <button type="button" class="button primary" @click=${save}>${short ? tr("Zapisz") : tr("Zapisz zmiany")}</button></div>`;
}

/** Nagłówek okna (`header`): baner, obrazek, tytuł, podtytuł; z hookiem – układ z szablonu skórki albo wtyczki. */
function header(v, h) {
  const { html, nothing } = Lit;
  if (!h) return nothing;
  const image = h.image ? html`<img src=${imageSrc(h.image)} alt="">` : null;
  const own = h.hook && hookNode(v, h.hook, "header", h.values, { image }, {});
  return html`<div class="view-header${h.banner ? " with-banner" : ""}${own ? " view-hooked" : ""}"
    data-hk-part=${h.part || nothing} data-hk-state=${h.state || nothing} ${varsRef(h.vars)}>
    ${h.banner ? html`<img class="view-banner" src=${imageSrc(h.banner)} alt="">` : nothing}
    ${own || html`${image || nothing}
    <div class="view-header-text"><strong>${h.title}</strong>${h.subtitle ? html`<span class="dim">${h.subtitle}</span>` : nothing}</div>`}</div>`;
}

/** `master-detail`: na telefonie wybór elementu z listy otwiera szczegóły jako poziom. */
function openDetail(v, b) {
  if (v.view.layout !== "master-detail" || !flat(v.view.blocks).includes(b)) return;
  const s = stateOf(v);
  s.detail = true;
  s.detailRev = s.rev;
  if (phone) render();
}

function detailBody(v) {
  const { html } = Lit;
  const d = v.view.detail;
  return d ? html`${d.blocks.map((b) => block(v, b))}` : html`<p class="dim view-empty">${tr("Wybierz element z listy.")}</p>`;
}

/** Kreator: kroki, treść kroku, „Wstecz / Dalej / Zakończ” (`back`, `next`, `finish` – treść podmienia wtyczka). */
function wizard(v) {
  const { html, nothing } = Lit;
  const { steps, step } = v.view;
  const s = stateOf(v);
  const last = step + 1 === steps.length;
  const wait = s.waiting.has("wizard");
  const go = (action) => { if (action === "back" || complete(v, fieldsOf(v))) sendWaiting(v, "wizard", { action }); };
  return html`<ol class="view-steps">${steps.map((t, i) => html`<li class=${i < step ? "done" : i === step ? "active" : ""}
      aria-current=${i === step ? "step" : nothing}><span class="view-step-no">${i < step ? "✓" : i + 1}</span>
      <span class="view-step-title">${t}</span></li>`)}</ol>
    ${Lit.keyed(step, html`<div>${v.view.blocks.map((b) => block(v, b))}</div>`)}
    <footer class="view-buttons">${step ? html`<button type="button" class="button" ?disabled=${wait}
      @click=${() => go("back")}>${tr("Wstecz")}</button>` : nothing}<button type="button" class="button primary" ?disabled=${wait}
      aria-busy=${String(wait)} @click=${() => go(last ? "finish" : "next")}>${last ? tr("Zakończ") : tr("Dalej")}</button></footer>`;
}

/** Nawigacja sekcji z nagłówkami grup (komputer i telefon bez `touch-modern`). */
function sectionNav(v, sections, s, pick) {
  const { html, nothing, classMap } = Lit;
  let last = "";
  return html`<nav class="view-section-nav" role="tablist">${header(v, s.header)}${sections.map((x, i) => {
    const head = x.group && x.group !== last ? html`<h3 class="view-nav-group">${x.group}</h3>` : nothing;
    last = x.group || "";
    return html`${head}<button type="button" role="tab" aria-selected=${String(i === s.section)}
      class=${classMap({ active: i === s.section, danger: !!x.danger })} @click=${() => pick(i)}>
      ${x.icon ? html`<span class="view-nav-icon" aria-hidden="true">${x.icon}</span>` : nothing}
      <span class="view-nav-title">${x.title}</span>
      ${x.badge ? html`<span class="view-count">${x.badge}</span>` : nothing}</button>`;
  })}</nav>`;
}

/** Porzucenie niezapisanych zmian – pytanie; `true`, gdy nie ma czego gubić albo użytkownik się zgodził. */
async function mayDiscard(v, text, ok) {
  return !dirty(v).length || await Hejka.confirm(tr("Niezapisane zmiany"), text, ok, tr("Anuluj"));
}

/** „‹” podstrony: wtyczka dostaje `back` i sama podmienia treść. Gdy nie odpowiada, następne „‹” zamyka widok. */
async function goBack(v, section) {
  const s = stateOf(v);
  if (s.backSent) {
    if (Date.now() - s.backSent > 1500) closeView(v);
    return;
  }
  if (!await mayDiscard(v, tr("Wrócić bez zapisu?"), tr("Wróć"))) return;
  if (section !== undefined) s.section = section;
  s.typed = {};
  s.backSent = Date.now();
  render();
  send(v, { action: "back" });
}

/** Zakładki podstrony; wtyczka dostaje `tab` z numerem (np. żeby dociągnąć listę członków). */
function subTabs(v) {
  const { html, nothing } = Lit;
  const tabs = v.view.tabs || [];
  if (!tabs.length) return nothing;
  const s = stateOf(v);
  const pick = (i, ev) => {
    if (i === s.tab) return;
    s.tab = i;
    s.scrollTo = 0;
    render();
    ev.target.scrollIntoView({ inline: "nearest", block: "nearest" });
    send(v, { tab: i });
  };
  return html`<nav class="view-subtabs" role="tablist">${tabs.map((t, i) => html`<button type="button" role="tab"
    aria-selected=${String(i === s.tab)} class=${i === s.tab ? "active" : ""}
    @click=${(ev) => pick(i, ev)}>${t.title}</button>`)}</nav>`;
}

/** Treść podstrony bez okruszków: bloki stałe, zakładki, bloki wybranej zakładki. */
function subBody(v) {
  const { html } = Lit;
  const s = stateOf(v);
  const tabs = v.view.tabs || [];
  if (s.tab >= tabs.length) s.tab = 0;
  if (!tabs.length) return sectioned(v);
  return html`${v.view.blocks.map((b) => block(v, b))}${subTabs(v)}
    ${Lit.keyed(`${s.page}/${s.tab}`, html`<div role="tabpanel">${tabs[s.tab].blocks.map((b) => block(v, b))}</div>`)}`;
}

/** Podstrona na komputerze: okruszki „‹ Role / Redakcja”, działy strony głównej zostają z boku. */
function subPage(v) {
  const { html, nothing } = Lit;
  const s = stateOf(v);
  const crumbs = html`<nav class="view-crumbs" aria-label=${tr("Położenie")}>${v.view.back ? html`<button type="button"
    class="view-back" ?disabled=${!!s.backSent} @click=${() => goBack(v)}>‹ ${v.view.back}</button>
    <span class="dim" aria-hidden="true">/</span>` : nothing}<h2 class="view-section-title">${v.view.title}</h2></nav>`;
  if (!s.nav.length || !v.view.back) return html`${crumbs}${subBody(v)}${saveBar(v)}`;
  return html`<div class="view-sections">${sectionNav(v, s.nav, s, (i) => goBack(v, i))}
    <section class="view-section">${crumbs}${subBody(v)}</section></div>${saveBar(v)}`;
}

function content(v) {
  const { html, nothing } = Lit;
  const { layout } = v.view;
  if (layout === "wizard") return html`${header(v, v.view.header)}${wizard(v)}`;
  if (layout === "master-detail") {
    const d = v.view.detail;
    return html`${header(v, v.view.header)}<div class="view-md"><div class="view-master">${v.view.blocks.map((b) => block(v, b))}</div>
      <section class="view-detail">${d && d.title ? html`<h2 class="view-section-title">${d.title}</h2>` : nothing}${detailBody(v)}</section>
      </div>${saveBar(v)}`;
  }
  return isSub(v) ? subPage(v) : Lit.html`${sectioned(v)}${saveBar(v)}`;
}

function sectioned(v) {
  const { html } = Lit;
  const { head, sections } = split(v.view.blocks);
  const s = stateOf(v);
  if (!isSub(v)) {
    s.nav = sections;
    s.header = v.view.header;
  }
  if (!sections.length) return html`${header(v, v.view.header)}${head.map((b) => block(v, b))}`;
  if (s.section >= sections.length) s.section = 0;
  const pick = (i) => { s.section = i; render(); $("#view").scrollTop = 0; };
  return html`${head.map((b) => block(v, b))}
    <div class="view-sections">
      ${sectionNav(v, sections, s, pick)}
      <section class="view-section" role="tabpanel">
        <h2 class="view-section-title">${sections[s.section].title}</h2>
        ${sections[s.section].blocks.map((b) => block(v, b))}
      </section>
    </div>`;
}

function tabsRow() {
  const { html } = Lit;
  return Lit.repeat(list, keyOf, (x) => html`<button type="button"
      class=${keyOf(x) === active ? "view-tab active" : "view-tab"} @click=${() => switchTo(keyOf(x))}>
      ${x.view.title || x.plugin}<span class="view-tab-close" title=${tr("Zamknij")}
        @click=${(ev) => { ev.stopPropagation(); closeView(x); }}>×</span></button>`);
}

function switchTo(key) {
  active = key;
  if (phone) phone.reset();
  render();
}

function render() {
  const v = list.find((x) => keyOf(x) === active) || list[0];
  if (!v) return;
  active = keyOf(v);
  const title = v.view.title || tr("Wtyczka");
  if (document.title !== title) {
    document.title = title;
    appWindow.setTitle(title).catch(() => {});
  }
  if (phone) return phone.render(v);
  const tabs = $("#view-tabs");
  tabs.hidden = list.length < 2;
  Lit.render(tabsRow(), tabs);
  $("#source").textContent = sourceOf(v);
  $("#refresh").hidden = !v.view.refresh;
  $("#refresh").disabled = stateOf(v).waiting.has("refresh");
  markPlugin(v, $("#view"));
  $("#view").dataset.layout = v.view.layout || (isSub(v) ? $("#view").dataset.layout || "" : "sections");
  Lit.render(content(v), $("#view"));
  const s = stateOf(v);
  if (s.scrollTo !== null) $("#view").scrollTop = s.scrollTo;
  s.scrollTo = null;
  tellSection(v, split(v.view.blocks).sections, s.section);
}

// ------------------------------------------------------------ telefon (`touch-modern`)
/** Poziom 0: (zakładki widoków), bloki przed sekcjami i lista działów w grupach (wiersze K2: ikona, licznik,
 *  „›”); poziom 1: dział; podstrona (`back`, `tabs`) – poziom nad nimi. „‹” w pasku K0 (i Wstecz) cofa poziom,
 *  na dnie zamyka okno; na podstronie – prosi wtyczkę o powrót (`back`), a poziom znika z jej odpowiedzią. */
function mobileLayout() {
  // Przed obsługą Wstecz poziomów (`Hejka.m.view`) – kolejność rejestracji to kolejność wywołania.
  Hejka.onBack(() => {
    const v = current();
    if (!v) return false;
    if (v.view.steps && v.view.step) { // kreator: Wstecz – poprzedni krok
      if (!stateOf(v).waiting.has("wizard")) sendWaiting(v, "wizard", { action: "back" });
      return true;
    }
    if (!lvSub) return false;
    if (v.view.back) goBack(v);
    else { stateOf(v).detail = false; render(); } // szczegóły zamyka samo okno
    return true;
  });
  const mv = Hejka.m.view();
  const level0 = document.createElement("div");
  level0.className = "plugin-content plugin-view view-m-level";
  const level1 = document.createElement("div");
  level1.className = "plugin-content plugin-view view-m-level";
  const levelSub = document.createElement("div");
  levelSub.className = "plugin-content plugin-view view-m-level";
  let lv0 = null;
  let lv1 = null;
  let lvSub = null;
  /** Zdejmowanie poziomów przez program – `onShow` niższego poziomu nie rysuje w trakcie. */
  let popping = false;
  const current = () => list.find((x) => keyOf(x) === active);
  // Pociągnięcie treści w dół i to samo polecenie w pasku – gest ma zawsze widoczny odpowiednik.
  const refreshAction = { label: tr("Odśwież"), icon: "refresh", run: () => refresh(current()) };
  const pull = Hejka.touch.pull(mv.el.querySelector(".m-levels"), {
    enabled: () => { const v = current(); return !!(v && v.view.refresh); },
    run: refreshAction.run,
  });
  function body0(v) {
    const { html, nothing, classMap } = Lit;
    const { head, sections } = split(v.view.blocks);
    const top = html`${list.length > 1 ? html`<nav class="view-tabs">${tabsRow()}</nav>` : nothing}
      <p class="dim view-source">${sourceOf(v)}</p>${header(v, v.view.header)}`;
    if (v.view.steps) return html`${top}${wizard(v)}`;
    if (v.view.tabs) return html`${top}${subBody(v)}${saveBar(v)}`;
    let last = null;
    const rows = sections.map((x, i) => {
      const cap = x.group !== last && (x.group || last !== null) ? html`<h3 class="view-m-group">${x.group}</h3>` : nothing;
      last = x.group;
      return html`${cap}<div class=${classMap({ "view-m-row": true, danger: !!x.danger })} role="button" tabindex="0"
        @click=${() => openSection(i)} @keydown=${(e) => { if (e.key === "Enter") openSection(i); }}>
        <span class="view-m-icon" aria-hidden="true">${x.icon}</span>
        <span class="view-m-title">${x.title}</span>
        ${x.badge ? html`<span class="view-count">${x.badge}</span>` : nothing}
        <span class="view-chev" aria-hidden="true">›</span></div>`;
    });
    return html`${top}${head.map((b) => block(v, b))}<div class="view-m-sections">${rows}</div>${saveBar(v)}`;
  }
  function openSection(i) {
    const v = current();
    if (!v) return;
    stateOf(v).msection = i;
    lv1 = mv.push({ title: "", body: level1 });
    phone.render(v);
    level1.scrollTop = 0;
  }
  phone = {
    render(v) {
      const actions = v.view.refresh ? [refreshAction] : [];
      pull.busy(stateOf(v).waiting.has("refresh"));
      for (const lv of [lv0, lv1, lvSub]) if (lv && (lv.actions || []).length !== actions.length) { lv.actions = actions; lv.refresh(); }
      markPlugin(v, level0, level1, levelSub);
      const { sections } = split(v.view.blocks);
      const s = stateOf(v);
      const detail = v.view.layout === "master-detail" && s.detail;
      if (v.view.back || detail) {
        // Poziomy pod spodem zostają, jak były – wrócą z odpowiedzią wtyczki.
        if (!lvSub) lvSub = mv.push({ title: "", body: levelSub, actions });
        const old = detail && s.detailRev === s.rev; // wtyczka jeszcze nie przysłała szczegółów wybranego elementu
        lvSub.setTitle((detail ? !old && v.view.detail && v.view.detail.title : v.view.title) || v.view.title || v.plugin);
        Lit.render(Lit.html`${detail ? old ? block(v, { busy: "wait" }) : detailBody(v) : subBody(v)}${saveBar(v)}`, levelSub);
        if (s.scrollTo !== null) levelSub.scrollTop = 0;
        s.scrollTo = null;
        return;
      }
      s.scrollTo = null;
      if (lvSub) {
        lvSub = null;
        popping = true;
        mv.pop();
        popping = false;
      }
      if (mv.depth() < 2) s.msection = null;
      if (s.msection !== null && s.msection >= sections.length) { s.msection = null; phone.reset(); }
      if (lv0) lv0.setTitle(v.view.title || v.plugin);
      Lit.render(body0(v), level0);
      if (s.msection !== null && lv1) {
        lv1.setTitle(sections[s.msection].title);
        Lit.render(Lit.html`${sections[s.msection].blocks.map((b) => block(v, b))}${saveBar(v)}`, level1);
      }
      tellSection(v, sections, s.msection);
    },
    reset() {
      popping = true;
      lvSub = null;
      mv.reset();
      popping = false;
    },
  };
  // Powrót na poziom 0 (Wstecz z działu) – rysuje listę działów od nowa.
  lv0 = mv.push({ title: tr("Wtyczka"), body: level0, onShow: () => { const v = current(); if (v && !popping) phone.render(v); } });
  if (list.length) render();
}

async function closeView(v) {
  // Niezapisane zmiany paska zapisu – pytanie przed zamknięciem.
  if (!await mayDiscard(v, tr("Widok „{title}” ma niezapisane zmiany. Zamknąć bez zapisu?", { title: v.view.title || v.plugin }), tr("Zamknij"))) return;
  try {
    await invoke("plugin_view_close", { account: v.account, addon: v.addon, view: v.view.view });
  } catch (e) {
    notice(e);
  }
}

async function load(ev) {
  try {
    list = await invoke("plugin_views");
  } catch (e) {
    return notice(e);
  }
  if (!list.length) return appWindow.close();
  await loadStyles(false);
  // Stan zamkniętych widoków nie jest potrzebny.
  for (const k of [...state.keys()]) if (!list.some((x) => keyOf(x) === k)) state.delete(k);
  const p = ev && ev.payload;
  if (p && p.fresh) {
    const k = viewKey(p, p.view);
    if (k !== active && phone) phone.reset();
    active = k;
  }
  render();
}

document.addEventListener("keydown", (ev) => {
  if (ev.key === "Escape" && !ev.defaultPrevented && !document.querySelector("dialog[open], .popup")) {
    const v = list.find((x) => keyOf(x) === active);
    if (v) {
      ev.preventDefault();
      closeView(v);
    }
  }
});
document.addEventListener("keydown", (ev) => {
  if (!(ev.key === "F5" || (ev.key.toLowerCase() === "r" && ev.ctrlKey && !ev.altKey && !ev.shiftKey))) return;
  ev.preventDefault(); // bez przeładowania strony okna
  if (!ev.repeat && !document.querySelector("dialog[open], .popup")) refresh(list.find((x) => keyOf(x) === active));
});
$("#refresh").addEventListener("click", () => refresh(list.find((x) => keyOf(x) === active)));
listen("plugin-views", (payload) => load({ payload }));
// Okno konta wtyczki (`account-delete`): o usunięcie pyta zawsze program, swoimi słowami.
listen("account-delete-ask", async ({ session, jid }) => {
  const yes = await Hejka.confirm(tr("Usuń konto"),
    tr("Czy na pewno usunąć konto {jid} z programu?", { jid: Hejka.accountLogin(jid) }), tr("Usuń"), tr("Anuluj"));
  invoke("account_delete_answer", { session, yes: !!yes }).catch(notice);
});
// Zmiana skórki (także podgląd kolorystyki) i dodatków – okna wtyczek na żywo.
for (const ev of ["skin-changed", "addons-changed"]) listen(ev, () => loadStyles(true).then(render));
Hejka.m.whenActive(mobileLayout);
load();
