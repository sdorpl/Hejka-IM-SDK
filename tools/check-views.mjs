#!/usr/bin/env node
// Sprawdza widoki przykładów SDK walidatorem programu: uruchamia wtyczki JS z udawanym `hejka`, wysyła im
// zdarzenia, a zebrane widoki (i widoki skrzynki rust/hejka-ui) daje `hejka-view-check`.
//
//   node tools/check-views.mjs            # hejka-view-check z PATH albo HEJKA_VIEW_CHECK=…
import { spawnSync } from "node:child_process";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import vm from "node:vm";

const root = path.dirname(path.dirname(new URL(import.meta.url).pathname));
const check = process.env.HEJKA_VIEW_CHECK || "hejka-view-check";
// Przykład → polecenie (jak nazwa widoku) i działania użytkownika po kolei.
const EXAMPLES = {
  makra: ["makra", [{ block: "macros", item: "m1" }, { action: "save", values: { "name-m1": "", "text-m1": "x" } },
    { action: "save", values: { "name-m1": "Powitanie", "short-m1": "/Hej", "text-m1": "Dzień dobry!" } },
    { block: "macros", order: ["m2", "m1", "m3"] }, { action: "new" }, { action: "delete" }]],
  notatnik: ["notatki", [{ action: "new" }, { action: "save", values: { text: "Zakupy" } }]],
  panel: ["panel", [{ block: "roles", item: "gracze" }, { block: "perms", item: "pliki", value: "allow" },
    { action: "save", values: { "role-name": "Zawodnicy" } }, { action: "back" },
    { block: "roles", order: ["gracze", "zarzad"] }, { action: "add" }, { action: "back" },
    { block: "roles", item: "zarzad", action: 1 }]],
  kreator: ["kreator", [{ action: "next", values: { server: "publiczny" } }, { action: "next", values: { nick: "Z!" } },
    { action: "back" }, { action: "next" }, { action: "next", values: { nick: "ola" } }, { action: "finish" }]],
};

const dir = fs.mkdtempSync(path.join(os.tmpdir(), "hejka-widoki-"));
let failed = false;
function run(name, data, ui = []) {
  const file = path.join(dir, `${name}.json`);
  fs.writeFileSync(file, data);
  const r = spawnSync(check, [...ui, file], { encoding: "utf8" });
  if (r.error) throw new Error(`${check}: ${r.error.message}`);
  console.log(`${name}: ${r.status ? "BŁĄD" : "dobrze"}\n${r.stdout}${r.stderr}`);
  failed ||= r.status !== 0;
}

for (const [name, [view, events]] of Object.entries(EXAMPLES)) {
  const at = path.join(root, "examples", name);
  const before = path.join(at, ".prepend");
  const lib = fs.existsSync(before) ? fs.readFileSync(path.join(at, fs.readFileSync(before, "utf8").trim()), "utf8") : "";
  const handlers = {};
  const manifest = JSON.parse(fs.readFileSync(path.join(at, "addon.json"), "utf8"));
  const store = {};
  const views = [];
  const hejka = {
    on: (n, fn) => { (handlers[n] ||= []).push(fn); },
    settings: Object.fromEntries((manifest.plugin.settings || []).map((s) => [s.id, s.default])),
    filter: async () => {},
    updateCommand: async () => {},
    log: console.log,
    dialog: async () => {},
    storage: { get: async (k) => store[k] ?? null, set: async (k, v) => { store[k] = v; } },
    views: { open: async (id, content) => { views.push({ ...JSON.parse(JSON.stringify(content)), view: id }); }, close: async () => {} },
  };
  vm.runInNewContext(`${lib}\n${fs.readFileSync(path.join(at, "plugin.js"), "utf8")}`, { hejka, console });
  const emit = async (event, data) => { for (const fn of handlers[event] || []) await fn(data); };
  await emit("start", {});
  await emit("command", { command: view });
  for (const ev of events) await emit("view-event", { view, values: {}, ...ev });
  // Dodatek z kontraktem okien (`ui`): sprawdza też kontrakt, wygląd domyślny i nazwy użyte w widokach.
  const own = manifest.ui ? ["--ui", at] : [];
  run(name, JSON.stringify(views), own);
}

const rust = spawnSync("cargo", ["run", "-q", "--example", "widoki"], { cwd: path.join(root, "rust/hejka-ui"), encoding: "utf8" });
if (rust.status) { console.log(`rust/hejka-ui: BŁĄD\n${rust.stderr || rust.error}`); failed = true; } else run("hejka-ui", rust.stdout);
if (process.env.KEEP) console.log(`widoki w ${dir}`);
else fs.rmSync(dir, { recursive: true });
process.exit(failed ? 1 : 0);
