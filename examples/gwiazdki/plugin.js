// Gwiazdki – przykładowa wtyczka Hejka IM (API 3, opis w docs/WTYCZKI.md).
// Polecenia z ikonami z paczki (`plugin.icons`) i w podmenu (`group`), miejsca `contacts` (zaznaczone
// kontakty) i `text` (tekst z okna rozmowy), znaczek przy kontakcie na liście (`contact-badge`).
"use strict";

let stars = {}; // "konto|adres" → true

async function load() {
  try {
    stars = JSON.parse((await hejka.storage.get("gwiazdki")) || "{}");
  } catch (_) {
    stars = {};
  }
}

const save = () => hejka.storage.set("gwiazdki", JSON.stringify(stars));
const key = (account, jid) => `${account}|${jid}`;

hejka.on("start", async () => {
  await load();
  for (const k of Object.keys(stars)) {
    const [account, jid] = k.split("|");
    await hejka.contacts.badge(Number(account), jid, { icon: "gwiazdka" }).catch(() => {});
  }
  hejka.log("uruchomiona");
});

hejka.on("command", async (c) => {
  if (c.command === "oznacz" || c.command === "zdejmij") {
    const on = c.command === "oznacz";
    for (const { account, jid } of c.contacts) {
      if (on) stars[key(account, jid)] = true;
      else delete stars[key(account, jid)];
      await hejka.contacts.badge(account, jid, on ? { icon: "gwiazdka" } : null);
    }
    await save();
    hejka.log(`${on ? "oznaczono" : "zdjęto"}: ${c.contacts.length}`);
  } else if (c.command === "pokaz") {
    const list = Object.keys(stars).map((k) => k.split("|")[1]);
    await hejka.notify(list.length ? list.join(", ") : "Żaden kontakt nie ma gwiazdki.", "Kontakty z gwiazdką");
    hejka.log(`z gwiazdką: ${list.length}`);
  } else if (c.command === "licz") {
    await hejka.notify(`Znaków: ${[...c.text].length}`, "Policz znaki");
    hejka.log(`znaków: ${[...c.text].length}`);
  }
});
