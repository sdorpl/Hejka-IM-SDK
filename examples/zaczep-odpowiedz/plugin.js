// Zaczepy – odpowiedź: przykładowa wtyczka Hejka IM (API 3, opis w docs/WTYCZKI.md).
// Zaczep na „przyklad/ping”: `od` to identyfikator wtyczki nadawcy wpisany przez program.
"use strict";

hejka.on("start", async () => {
  await hejka.hook("przyklad/ping", async (dane, od) => {
    hejka.log(`ping ${dane.n} od ${od}`);
    await hejka.hookSend("przyklad/pong", { n: dane.n });
  });
  hejka.log("uruchomiona");
});
