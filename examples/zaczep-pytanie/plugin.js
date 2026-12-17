// Zaczepy – pytanie: przykładowa wtyczka Hejka IM (API 3, opis w docs/WTYCZKI.md).
// Wiadomości między wtyczkami (wzór SendHook/HookEvent): `hejka.hookSend` rozgłasza dane pod nazwą
// do wtyczek zaczepionych na nią (`hejka.hook`), nadawcę wpisuje program. Bez odpowiedzi – odpowiedź
// to osobna wiadomość pod inną nazwą. Dane widzi każda zaczepiona wtyczka – nie wysyłaj nimi sekretów.
"use strict";

let n = 0;

hejka.on("start", async () => {
  await hejka.hook("przyklad/pong", (dane, od) => hejka.log(`pong ${dane.n} od ${od}`));
  hejka.log("uruchomiona");
});

hejka.on("command", async (c) => {
  if (c.command !== "ping") return;
  n += 1;
  const ile = await hejka.hookSend("przyklad/ping", { n });
  hejka.log(`ping ${n} do ${ile} wtyczek`);
});
