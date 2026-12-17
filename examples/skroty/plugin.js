// Skróty – przykładowa wtyczka Hejka IM (API 2, opis w docs/WTYCZKI.md, „Filtry wiadomości”).
// Filtr „send” rozwija skróty przed wysłaniem i zatrzymuje wiadomości zaczęte od „//”;
// filtr „display” rozwija skróty w wiadomościach przychodzących (archiwum zachowuje oryginał).
"use strict";

/** Skróty z ustawień: „zw=zaraz wracam; nwm=nie wiem” → Map. */
function shortcuts() {
  const map = new Map();
  for (const pair of String(hejka.settings.skroty || "").split(";")) {
    const i = pair.indexOf("=");
    if (i < 1) continue;
    const key = pair.slice(0, i).trim().toLowerCase();
    const value = pair.slice(i + 1).trim();
    if (key && value && /^[\p{L}\p{N}]+$/u.test(key)) map.set(key, value);
  }
  return map;
}

/** Zamienia całe słowa będące skrótami; zwraca nową treść albo undefined (bez zmian). */
function expand(text) {
  const map = shortcuts();
  if (!map.size) return undefined;
  let changed = false;
  const out = text.replace(/[\p{L}\p{N}]+/gu, (word) => {
    const v = map.get(word.toLowerCase());
    if (v === undefined) return word;
    changed = true;
    return v;
  });
  return changed ? out : undefined;
}

hejka.on("start", () => hejka.log(`uruchomiona, skrótów: ${shortcuts().size}`));

hejka.filter("send", (m) => {
  if (m.body.startsWith("//")) {
    hejka.notify("Wiadomość zaczęta od „//” nie została wysłana.", "Skróty");
    hejka.log(`zatrzymano wiadomość do ${m.jid}`);
    return false;
  }
  const out = expand(m.body);
  if (out !== undefined) hejka.log(`rozwinięto przed wysłaniem do ${m.jid}`);
  return out;
});

hejka.filter("display", (m) => {
  if (!hejka.settings.przychodzace) return undefined;
  const out = expand(m.body);
  if (out !== undefined) hejka.log(`rozwinięto wiadomość od ${m.room ? `${m.jid}/${m.nick}` : m.jid}`);
  return out;
});
