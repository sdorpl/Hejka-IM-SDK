// Przykład „Notatnik”: widoki wtyczki JS (API 3, program od 0.9.20, uprawnienie `ui.windows`).
//
// - „notatki” – szkielet `master-detail` w osobnym oknie: lista po lewej, notatka po prawej;
// - „opcje” – szkielet `form` w zakładce wspólnego okna, zapis paskiem;
// - usuwanie – pytanie w oknie `dialog`.
//
// Polecenia mają w addon.json `opens` – program pokazuje okno od razu, a wtyczka wypełnia je po
// zdarzeniu `command`. Cały stan jest w danych wtyczki (`storage`), widok zawsze rysujemy od nowa z niego.
"use strict";

const ASK_DELETE = 1; // numer okna `dialog`
const MAX_NOTES = 50;
const MAX_NOTE = 150; // 50 notatek mieści się w jednej wartości danych (16 KiB)

let notes = []; // [{ id, text }]
let options = { newest: "1", preview: "60" };
let selected = null;
let deleting = null;

const ready = (async () => {
  notes = JSON.parse((await hejka.storage.get("notes")) || "[]");
  options = Object.assign(options, JSON.parse((await hejka.storage.get("options")) || "{}"));
})();

const save = () => hejka.storage.set("notes", JSON.stringify(notes));
const title = (n) => n.text.split("\n")[0].slice(0, Number(options.preview)) || "(pusta notatka)";

function notesView() {
  const list = options.newest ? [...notes].reverse() : notes;
  const note = notes.find((n) => n.id === selected);
  const view = {
    title: "Notatki",
    layout: "master-detail",
    window: { mode: "own", width: 720, height: 480 },
    blocks: [
      { kind: "buttons", buttons: [{ id: "new", label: "Nowa notatka", primary: true }] },
      { kind: "list", id: "notes", filter: "Szukaj w notatkach", empty: "Nie masz jeszcze notatek.",
        items: list.map((n) => ({ id: n.id, label: title(n), open: true, selected: n.id === selected })) },
    ],
  };
  if (note) {
    view.detail = {
      title: title(note),
      blocks: [
        { kind: "fields", fields: [{ name: "text", label: "Treść", value: note.text, multiline: true, max: MAX_NOTE }] },
        { kind: "buttons", buttons: [
          { id: "save", label: "Zapisz", primary: true },
          { id: "delete", label: "Usuń…", danger: true },
        ] },
      ],
    };
  }
  return hejka.views.open("notatki", view);
}

function optionsView() {
  return hejka.views.open("opcje", {
    title: "Opcje notatnika",
    layout: "form",
    blocks: [{ kind: "fields", commit: "bar", fields: [
      { name: "newest", label: "Najnowsze na górze", check: true, value: options.newest },
      { name: "preview", label: "Znaków tytułu na liście", value: options.preview,
        number: { min: 10, max: 100, step: 10 } },
    ] }],
  });
}

hejka.on("command", async (c) => {
  await ready;
  if (c.command === "notatki") return notesView();
  if (c.command === "opcje") return optionsView();
});

hejka.on("view-event", async (ev) => {
  await ready;
  if (ev.view === "opcje" && ev.action === "save") {
    Object.assign(options, ev.values); // tylko zmienione pola
    await hejka.storage.set("options", JSON.stringify(options));
    return optionsView();
  }
  if (ev.view !== "notatki") return;
  if (ev.block === "notes") selected = ev.item;
  if (ev.action === "new") {
    if (notes.length >= MAX_NOTES) return hejka.log("za dużo notatek");
    selected = `n${Date.now().toString(36)}`;
    notes.push({ id: selected, text: "" });
    await save();
  }
  const note = notes.find((n) => n.id === selected);
  if (ev.action === "save" && note) {
    note.text = ev.values.text;
    await save();
  }
  if (ev.action === "delete" && note) {
    deleting = note.id;
    return hejka.dialog(ASK_DELETE, { title: "Usunąć notatkę?", text: title(note), buttons: ["yes", "no"] });
  }
  return notesView();
});

hejka.on("dialog-reply", async (r) => {
  if (r.request !== ASK_DELETE || r.button !== "yes") return;
  notes = notes.filter((n) => n.id !== deleting);
  selected = null;
  await save();
  return notesView();
});
