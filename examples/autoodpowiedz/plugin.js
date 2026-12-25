// Autoodpowiedź – przykładowa wtyczka Hejka IM (API 1, opis w docs/WTYCZKI.md).
// Gdy twój stan to „Nieobecny” (albo „Oddalony”, jeśli tak ustawisz), odpowiada na wiadomości
// – domyślnie każdemu rozmówcy raz, dopóki nie wrócisz.
"use strict";

// Tłumaczenia z lang/en.json (program od 0.9.29); starszy program – tekst z kodu.
const tr = hejka.tr || ((text, args = {}) => text.replace(/\{(\w+)\}/g, (all, k) => args[k] ?? all));

let status = "available";
let count = 0;
const replied = new Set();

function away() {
  return status === "extended_away" || (hejka.settings.oddalony && status === "away");
}

hejka.on("start", async (context) => {
  if (context.own) status = context.own.status;
  count = Number(await hejka.storage.get("licznik")) || 0;
  hejka.log(`uruchomiona, wysłane odpowiedzi: ${count}`);
});

hejka.on("own-status", (s) => {
  status = s.status;
  if (!away()) replied.clear();
});

hejka.on("message-in", async (m) => {
  if (!away()) return;
  const key = `${m.account}|${m.from}`;
  if (hejka.settings.raz && replied.has(key)) return;
  replied.add(key);
  await hejka.sendMessage(m.from, hejka.settings.tekst, m.account);
  count += 1;
  await hejka.storage.set("licznik", String(count));
});

hejka.on("command", async (c) => {
  if (c.command === "licznik") {
    await hejka.notify(tr("Wysłane autoodpowiedzi: {count}", { count }));
  } else if (c.command === "wyslij") {
    await hejka.sendMessage(c.jid, hejka.settings.tekst, c.account);
  } else if (c.command === "wstaw") {
    await hejka.insertText(c.account, c.jid, hejka.settings.tekst);
  }
});
