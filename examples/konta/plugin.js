// Konta i uwaga – przykładowa wtyczka Hejka IM (API 3, opis w docs/WTYCZKI.md).
// Pokazuje konta programu, zapisuje w dzienniku wczytanie listy kontaktów i zmiany kontaktów,
// powiadamia o prośbach o uwagę i prosi kontakt o uwagę z menu kontaktu.
"use strict";

function describe(a) {
  const ready = a.ready ? ", lista gotowa" : "";
  return `${a.account}: ${a.jid} (${a.network}, ${a.connection}, ${a.status}${ready})`;
}

hejka.on("start", async (context) => {
  const app = context.app || {};
  hejka.log(`uruchomiona: ${app.name} ${app.version}, API ${app.api}`);
  for (const a of await hejka.accounts.list()) hejka.log(`konto ${describe(a)}`);
});

hejka.on("contacts-ready", async ({ account }) => {
  const list = await hejka.contacts.list(account);
  const blocked = list.filter((c) => c.blocked).length;
  hejka.log(`lista gotowa: konto ${account}, kontaktów: ${list.length}, zablokowanych: ${blocked}`);
});

hejka.on("contact-updated", ({ jid, name, groups }) => {
  hejka.log(`zmieniony kontakt: ${jid} → ${name || "(bez nazwy)"} [${groups.join(", ")}]`);
});

hejka.on("attention", async ({ account, jid }) => {
  hejka.log(`prośba o uwagę od ${jid} (konto ${account})`);
  await hejka.notify(`${jid} prosi o uwagę`, "Konta i uwaga");
});

hejka.on("command", async (c) => {
  if (c.command === "konta") {
    const list = await hejka.accounts.list();
    hejka.log(`kont: ${list.length}`);
    await hejka.notify(list.map(describe).join("\n") || "Brak kont", "Konta programu");
  } else if (c.command === "uwaga") {
    try {
      await hejka.contacts.attention(c.account, c.jid);
      hejka.log(`poproszono o uwagę: ${c.jid}`);
    } catch (e) {
      hejka.log(`prośba o uwagę odrzucona: ${e.message}`);
      await hejka.notify(e.message, "Prośba o uwagę");
    }
  }
});
