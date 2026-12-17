// Statystyki rozmów – przykładowa wtyczka Hejka IM (API 2, opis w docs/WTYCZKI.md).
// Liczy wiadomości z każdym rozmówcą (dane wtyczki), pokazuje licznik w podpowiedzi kontaktu,
// zmienia napis polecenia w menu Program, otwiera i zamyka karty okna rozmów, odtwarza dźwięk.
"use strict";

const MAX_TIPS_AT_START = 10; // akcji jest najwyżej 5 na sekundę – na starcie tylko kilka podpowiedzi
let counts = {}; // "konto|adres" → liczba wiadomości
let session = 0; // wiadomości od uruchomienia wtyczki

async function load() {
  try {
    counts = JSON.parse((await hejka.storage.get("liczniki")) || "{}");
  } catch (_) {
    counts = {};
  }
}

function tip(n) {
  return `Wiadomości w statystykach: ${n}`;
}

async function count(account, jid) {
  const k = `${account}|${jid}`;
  const first = !counts[k];
  counts[k] = (counts[k] || 0) + 1;
  session += 1;
  await hejka.storage.set("liczniki", JSON.stringify(counts));
  await hejka.contacts.setTooltip(account, jid, tip(counts[k]));
  await hejka.updateCommand("podsumowanie", { label: `Statystyki rozmów (${session} w tej sesji)` });
  if (first && hejka.settings.dzwiek) await hejka.playSound("notification");
  hejka.log(`wiadomości z ${jid}: ${counts[k]}`);
}

hejka.on("start", async (context) => {
  await load();
  const app = context.app || {};
  hejka.log(`uruchomiona: ${app.name} ${app.version}, API ${app.api}`);
  // Podpowiedzi dla kontaktów z listy, które już mają licznik.
  const contacts = await hejka.contacts.list();
  let shown = 0;
  for (const c of contacts) {
    const n = counts[`${c.account}|${c.jid}`];
    if (!n || shown >= MAX_TIPS_AT_START) continue;
    shown += 1;
    await hejka.contacts.setTooltip(c.account, c.jid, tip(n));
  }
  hejka.log(`kontaktów na liście: ${contacts.length}`);
});

hejka.on("message-in", (m) => count(m.account, m.from));
hejka.on("message-out", (m) => count(m.account, m.to));

hejka.on("tab-opened", (t) => hejka.log(`karta otwarta: ${t.jid}`));
hejka.on("tab-closed", (t) => hejka.log(`karta zamknięta: ${t.jid}`));
hejka.on("contact-selected", (c) => hejka.log(`zaznaczony kontakt: ${c.jid}`));

hejka.on("command", async (c) => {
  if (c.command === "podsumowanie") {
    const top = Object.entries(counts).sort((a, b) => b[1] - a[1]).slice(0, 3)
      .map(([k, n]) => `${k.split("|")[1]}: ${n}`);
    const contacts = await hejka.contacts.list();
    await hejka.notify(top.length ? top.join("\n") : "Jeszcze nic nie policzono.", "Najczęstsi rozmówcy");
    hejka.log(`podsumowanie, kontaktów na liście: ${contacts.length}`);
  } else if (c.command === "w-tle") {
    await hejka.tabs.open(c.account, c.jid);
  } else if (c.command === "zamknij") {
    await hejka.tabs.close(c.account, c.jid);
  }
});
