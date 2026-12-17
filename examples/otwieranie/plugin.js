// Otwieranie okien – przykładowa wtyczka Hejka IM (API 3, opis w docs/WTYCZKI.md).
// Akcja `open` (okna programu ze stałej listy) i `open-url` (strona https:// tylko w ciągu 5 s po
// kliknięciu polecenia wtyczki – sama z siebie wtyczka strony nie otworzy).
"use strict";

hejka.on("start", async () => {
  try {
    await hejka.openUrl(hejka.settings.strona);
    hejka.log("strona bez kliknięcia: otwarta (błąd!)");
  } catch (e) {
    hejka.log(`strona bez kliknięcia: odmowa (${e.message})`);
  }
  hejka.log("uruchomiona");
});

hejka.on("command", async (c) => {
  try {
    if (c.command === "historia") await hejka.open("archive", { account: c.account, jid: c.jid });
    else if (c.command === "wizytowka") await hejka.open("vcard", { account: c.account, jid: c.jid });
    else if (c.command === "podobny") {
      await hejka.open("add-contact", { account: c.account, jid: `nowy@${c.jid.split("@")[1]}` });
    } else if (c.command === "ustawienia") await hejka.open("settings");
    else if (c.command === "pomoc") await hejka.openUrl(hejka.settings.strona);
    hejka.log(`otwarto: ${c.command}`);
  } catch (e) {
    hejka.log(`${c.command}: ${e.message}`);
  }
});
