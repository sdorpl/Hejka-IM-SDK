// Przykład „Panel klubu”: szkielet `settings` – działy, lista z kolejnością i menu, podstrona z zakładkami,
// uprawnienia i pasek zapisu (API 3, program od 0.9.20). Widoki składa `ui` z js/hejka-ui.js (plik `.prepend`).
//
// Wzorzec zapisu: pola tekstowe – paskiem („save”, tylko zmienione wartości); przełączniki, kolejność
// i uprawnienia – od razu. Po każdej zmianie rysujemy stronę od nowa z danych: okno samo zostawia przewinięcie.
"use strict";

const WINDOW = { mode: "own", width: 820, height: 560 };
// Nazwy z ui-contract.json – `LOOK.look` rzuca wyjątek przy literówce.
const LOOK = ui.contract({ parts: ["role"], states: ["full"], variables: ["role-color"], hooks: { "role-row": ["name", "perms"] } });
const PERMS = { pisanie: "Pisanie wiadomości", pliki: "Wysyłanie plików", zaproszenia: "Zapraszanie osób" };

let club = {
  name: "Klub szachowy", about: "Spotkania w środy.", language: "pl", open: "1",
  roles: [
    { id: "zarzad", name: "Zarząd", color: "#e5484d", perms: { pisanie: "allow", pliki: "allow", zaproszenia: "allow" } },
    { id: "gracze", name: "Gracze", color: "#3498db", perms: { pisanie: "allow", pliki: "inherit", zaproszenia: "deny" } },
  ],
};
let role = null; // otwarta podstrona roli

const ready = hejka.storage.get("club").then((t) => { if (t) club = JSON.parse(t); });

async function change(edit) {
  edit();
  await hejka.storage.set("club", JSON.stringify(club));
  return draw();
}

const draw = () => hejka.views.open("panel", role ? rolePage(role) : mainPage());

function mainPage() {
  return ui.view("Panel klubu", [
    ui.section("Ogólne", { group: "Klub", icon: "⚙" }),
    ui.fields([
      ui.text("name", "Nazwa", club.name, { max: 60, required: true }),
      ui.text("about", "Opis", club.about, { max: 300, multiline: true }),
      ui.select("language", "Język", club.language, { pl: "Polski", en: "Angielski" }),
    ], { commit: "bar" }),
    ui.fields([ui.check("open", "Klub otwarty", club.open, { send: true, description: "Każdy może dołączyć bez zaproszenia." })]),
    ui.section("Role", { group: "Ludzie", icon: "🛡", badge: String(club.roles.length) }),
    ui.list("roles", club.roles.map(roleItem),
      { reorder: true, filter: "Szukaj ról", empty: "Klub nie ma ról." }),
    ui.buttons([ui.button("add", "Dodaj rolę", { primary: true })]),
  ], { layout: "settings", header: { title: club.name, subtitle: `${club.roles.length} role` }, window: WINDOW });
}

// Wiersz roli z hookiem „role-row” z kontraktu (ui-contract.json): wygląd z ui/role-row.html albo ze skórki.
function roleItem(r) {
  const allowed = Object.keys(PERMS).filter((id) => r.perms[id] === "allow").length;
  const all = Object.keys(PERMS).length;
  return ui.item(r.id, r.name, {
    open: true, menu: ["Edytuj", "Usuń"],
    ...LOOK.look({ part: "role", state: allowed === all ? "full" : "", vars: { "role-color": r.color },
      hook: "role-row", markers: { name: r.name, perms: `${allowed} z ${all}` } }),
  });
}

function rolePage(r) {
  return ui.view(r.name, [], {
    back: "Role",
    window: WINDOW,
    tabs: [
      { title: "Wygląd", blocks: [ui.fields([
        ui.text("role-name", "Nazwa roli", r.name, { max: 40, required: true }),
        ui.color("role-color", "Kolor", r.color, { palette: ["#e5484d", "#3498db", "#30a46c", "#f5a623"] }),
      ], { commit: "bar" })] },
      { title: "Uprawnienia", blocks: [ui.perms("perms", [{ title: "Rozmowa", items: Object.entries(PERMS)
        .map(([id, label]) => ({ id, label, value: r.perms[id] })) }], { mode: "tri" })] },
    ],
  });
}

const find = (id) => club.roles.find((r) => r.id === id) || null;
const removeRole = (id) => change(() => { club.roles = club.roles.filter((r) => r.id !== id); });

hejka.on("command", async () => {
  await ready;
  role = null;
  return draw();
});
hejka.on("view-event", ui.on("panel", {
  save: (ev) => change(() => {
    if (role) {
      role.name = ev.values["role-name"] ?? role.name;
      role.color = ev.values["role-color"] ?? role.color;
    } else Object.assign(club, ev.values);
  }),
  back: () => { role = null; return draw(); },
  "field:open": (ev) => change(() => { club.open = ev.values.open; }),
  "item:roles": (ev) => { role = find(ev.item); return draw(); },
  "menu:roles": (ev) => {
    if (ev.action === 1) return removeRole(ev.item);
    role = find(ev.item);
    return draw();
  },
  "order:roles": (ev) => change(() => { club.roles = ev.order.map(find); }),
  "value:perms": (ev) => change(() => { if (role) role.perms[ev.item] = ev.value; }),
  "button:add": () => change(() => {
    role = { id: `r${Date.now().toString(36)}`, name: "Nowa rola", color: "#30a46c",
      perms: { pisanie: "inherit", pliki: "inherit", zaproszenia: "inherit" } };
    club.roles.push(role);
  }),
}));
hejka.on("view-closed", () => { role = null; });
