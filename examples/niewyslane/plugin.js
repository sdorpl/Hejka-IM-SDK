// Niewysłane – przykładowa wtyczka Hejka IM (API 3, opis w docs/WTYCZKI.md).
// Zapamiętuje niewysłany tekst zamykanej karty (`draft` w `tab-closed`), przypomina o nim wierszem
// informacji (`chat-info`) i znaczkiem karty z ikoną z paczki (`tab-badge`), wstawia go z powrotem.
"use strict";

let texts = {}; // "konto|adres" → niewysłany tekst

async function load() {
  try {
    texts = JSON.parse((await hejka.storage.get("teksty")) || "{}");
  } catch (_) {
    texts = {};
  }
}

const save = () => hejka.storage.set("teksty", JSON.stringify(texts));
const key = (account, jid) => `${account}|${jid}`;
const preview = (t) => (t.length > 40 ? `${t.slice(0, 40)}…` : t);

hejka.on("start", async () => {
  await load();
  for (const t of await hejka.tabs.list()) {
    if (texts[key(t.account, t.jid)]) await hejka.tabs.badge(t.account, t.jid, { icon: "notatka" });
  }
  hejka.log("uruchomiona");
});

hejka.on("tab-closed", async ({ account, jid, draft }) => {
  if (!draft) return;
  texts[key(account, jid)] = draft;
  await save();
  hejka.log(`zapamiętano tekst: ${jid}`);
});

hejka.on("tab-opened", async ({ account, jid }) => {
  const text = texts[key(account, jid)];
  if (!text) return;
  await hejka.tabs.badge(account, jid, { icon: "notatka" });
  await hejka.chatInfo(account, jid, `Niewysłany tekst: „${preview(text)}” – przycisk „Przywróć niewysłany tekst” wstawi go.`);
  hejka.log(`przypomniano: ${jid}`);
});

hejka.on("command", async (c) => {
  if (c.command !== "przywroc" || !c.jid) return;
  const k = key(c.account, c.jid);
  const text = texts[k];
  if (!text) {
    await hejka.chatInfo(c.account, c.jid, "Brak niewysłanego tekstu dla tej rozmowy.");
    return;
  }
  await hejka.insertText(c.account, c.jid, text);
  delete texts[k];
  await save();
  await hejka.tabs.badge(c.account, c.jid, null);
  hejka.log(`przywrócono: ${c.jid}`);
});
