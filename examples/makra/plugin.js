// Wtyczka „Makra”: własne teksty wstawiane do rozmów (API 3, program od 0.9.20, `ui.windows`).
//
// - widok „makra” (menu Program) – szkielet `master-detail`: lista z kolejnością, szczegóły z edycją;
// - widok „wybierz” (okno rozmowy) – lista z szukaniem, kliknięcie wstawia makro i zamyka widok;
// - pierwsze trzy makra mają przyciski w oknie rozmowy (napisy zmienia `command-update`);
// - skrót (np. /m1) wysłany jako cała wiadomość zamienia się na tekst makra (filtr `send`).
//
// Widoki składa `ui` z js/hejka-ui.js (plik `.prepend`). Każde makro ma własny klucz danych, a „lista” trzyma
// kolejność – jedna wartość danych ma najwyżej 16 KiB, wszystkie razem 64 KiB.
"use strict";

const WINDOW = { mode: "own", width: 760, height: 500 };
const ASK_DELETE = 1; // numer okna `dialog`
const MAX_MACROS = 40;
const MAX_TEXT = 1000;
const BUTTONS = ["m1", "m2", "m3"];

let macros = []; // [{ id, name, short, text }]
let selected = null;
let deleting = null;
let error = "";
let chat = null; // rozmowa, dla której otwarto „wybierz”

const find = (id) => macros.find((m) => m.id === id) || null;
const cut = (text, n) => (text.length > n ? `${text.slice(0, n - 1)}…` : text);

// Ustawienia przychodzą ze „start”, dlatego dane czytamy dopiero wtedy.
let ready = null;

async function load() {
  const order = await hejka.storage.get("lista");
  if (order !== null) {
    const all = await Promise.all(JSON.parse(order).map(async (id) => [id, await hejka.storage.get(`makro.${id}`)]));
    macros = all.filter(([, v]) => v).map(([id, v]) => ({ id, ...JSON.parse(v) }));
  } else {
    // Pierwsze uruchomienie wersji 2: makra z ustawień wersji 1 albo ich wartości domyślne.
    macros = BUTTONS.map((id, i) => ({ id, name: `Makro ${i + 1}`, short: id, text: String(hejka.settings[id] || "") }))
      .filter((m) => m.text);
    for (const m of macros) await saveMacro(m);
    await saveOrder();
  }
  await updateButtons();
}

hejka.on("start", () => {
  ready = load().catch((e) => {
    error = `Nie wczytano makr: ${e.message || e}`;
    hejka.log(error);
  });
  return ready;
});

const saveMacro = ({ id, name, short, text }) => hejka.storage.set(`makro.${id}`, JSON.stringify({ name, short, text }));
const saveOrder = () => hejka.storage.set("lista", JSON.stringify(macros.map((m) => m.id)));

/** Napisy przycisków w oknie rozmowy; przycisk bez makra jest ukryty. */
const updateButtons = () => Promise.all(BUTTONS.map((command, i) =>
  hejka.updateCommand(command, macros[i] ? { label: macros[i].name, hidden: false } : { hidden: true })));

/** Zmiana danych; nieudany zapis (np. pełne dane wtyczki) – powód w oknie. */
async function change(edit) {
  error = "";
  try {
    await edit();
    await updateButtons();
  } catch (e) {
    error = `Nie zapisano: ${e.message || e}`;
  }
  return draw();
}

const items = (extra) => macros.map((m) => ui.item(m.id, m.name, {
  description: cut(`${m.short ? `/${m.short} – ` : ""}${m.text.replace(/\s+/g, " ")}`, 120), ...extra(m),
}));

function draw() {
  const m = find(selected);
  const view = {
    layout: "master-detail",
    window: WINDOW,
  };
  if (m) {
    // Nazwy pól z identyfikatorem makra – niezapisany tekst jednego nie przechodzi do drugiego.
    view.detail = { title: m.name, blocks: [
      ...(error ? [ui.notice("error", error)] : []),
      ui.fields([
        ui.text(`name-${m.id}`, "Nazwa", m.name, { max: 40 }),
        ui.text(`short-${m.id}`, "Skrót", m.short, { max: 16, placeholder: "np. m1",
          description: "Litery i cyfry. Wiadomość z samym „/skrót” zamieni się na tekst makra; pusty – bez skrótu." }),
        ui.text(`text-${m.id}`, "Tekst", m.text, { max: MAX_TEXT, multiline: true }),
      ]),
      ui.buttons([ui.button("save", "Zapisz", { primary: true }), ui.button("delete", "Usuń…", { danger: true })]),
    ] };
  }
  return hejka.views.open("makra", ui.view("Makra", [
    ...(error && !m ? [ui.notice("error", error)] : []),
    ui.buttons([ui.button("new", "Nowe makro", { primary: true })]),
    ui.list("macros", items((x) => ({ open: true, selected: x.id === selected })),
      { filter: "Szukaj makr", reorder: true, empty: "Nie masz jeszcze makr." }),
    ui.dim("Pierwsze trzy makra mają przyciski w oknie rozmowy."),
  ], view));
}

const drawPicker = () => hejka.views.open("wybierz", ui.view("Wybierz makro", [
  ui.list("macros", items(() => ({})), { filter: "Szukaj makr", empty: "Nie masz jeszcze makr – dodasz je w menu Program → „Makra…”." }),
]));

/** Powód, dla którego makra nie można zapisać, albo pusty napis. */
function problem(m) {
  if (!m.name) return "Podaj nazwę makra.";
  if (!m.text.trim()) return "Podaj tekst makra.";
  if (m.short && !/^[\p{L}\p{N}]+$/u.test(m.short)) return "Skrót może mieć tylko litery i cyfry.";
  if (m.short === "me") return "„/me” to polecenie programu – wybierz inny skrót.";
  const other = m.short && macros.find((x) => x.id !== m.id && x.short === m.short);
  return other ? `Skrót „/${m.short}” ma już makro „${other.name}”.` : "";
}

const insert = (to, m) => hejka.insertText(to.account, to.jid, m.text);

hejka.on("command", async (c) => {
  await ready;
  if (c.command === "makra") return draw();
  const to = { account: c.account, jid: c.jid };
  if (c.command === "wybierz") {
    chat = to;
    return drawPicker();
  }
  const m = macros[BUTTONS.indexOf(c.command)];
  if (m) return insert(to, m);
});

hejka.on("view-event", ui.on("wybierz", {
  "item:macros": async (ev) => {
    const m = find(ev.item);
    if (m && chat) await insert(chat, m);
    return hejka.views.close("wybierz");
  },
}));

hejka.on("view-event", ui.on("makra", {
  "item:macros": (ev) => { selected = ev.item; error = ""; return draw(); },
  "order:macros": (ev) => change(async () => {
    macros = ev.order.map(find).filter(Boolean);
    await saveOrder();
  }),
  "button:new": () => {
    if (macros.length >= MAX_MACROS) {
      error = `Najwięcej ${MAX_MACROS} makr.`;
      return draw();
    }
    return change(async () => {
      const m = { id: `x${Date.now().toString(36)}`, name: "Nowe makro", short: "", text: "" };
      await saveMacro(m);
      macros.push(m);
      selected = m.id;
      await saveOrder();
    });
  },
  save: (ev) => {
    const old = find(selected);
    if (!old) return draw();
    const value = (field) => String(ev.values[`${field}-${old.id}`] ?? old[field]);
    const m = { id: old.id, name: value("name").trim(), short: value("short").trim().replace(/^\//, "").toLowerCase(), text: value("text") };
    error = problem(m);
    if (error) return draw();
    return change(async () => {
      await saveMacro(m);
      Object.assign(old, m);
    });
  },
  "button:delete": () => {
    const m = find(selected);
    if (!m) return undefined;
    deleting = m.id;
    return hejka.dialog(ASK_DELETE, { title: "Usunąć makro?", text: m.name, buttons: ["yes", "no"] });
  },
}));

hejka.on("dialog-reply", (r) => {
  if (r.request !== ASK_DELETE || r.button !== "yes") return undefined;
  return change(async () => {
    macros = macros.filter((m) => m.id !== deleting);
    if (selected === deleting) selected = null;
    await saveOrder();
    await hejka.storage.set(`makro.${deleting}`, null);
  });
});

hejka.on("view-closed", (ev) => {
  if (ev.view === "makra") {
    selected = null;
    error = "";
  }
  if (ev.view === "wybierz") chat = null;
});

// Skrót jako cała wiadomość → tekst makra; `undefined` – wiadomość bez zmian.
hejka.filter("send", (msg) => {
  const typed = msg.body.trim();
  if (!typed.startsWith("/")) return undefined;
  const short = typed.slice(1).toLowerCase();
  const m = short && macros.find((x) => x.short === short);
  return m && m.text ? m.text : undefined;
});
