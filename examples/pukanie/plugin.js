// Pukanie – przykładowa wtyczka Hejka IM (API 3, opis w docs/WTYCZKI.md).
// Własne rozszerzenie XMPP w przestrzeni `urn:hejka:przyklad:puk:0` (`xmpp.namespaces` w opisie):
// `hejka.xmpp.message` wysyła element w wiadomości, zdarzenie `xmpp-extension` go odbiera, a na
// zapytanie IQ (`xmpp-iq`) odpowiada funkcja zwracająca element. Program ogłasza przestrzeń
// w możliwościach klienta (disco#info), więc drugi program wie, że może pukać.
"use strict";

const NS = "urn:hejka:przyklad:puk:0";
let puk = 0;

hejka.on("start", () => hejka.log("uruchomiona"));

hejka.on("command", async (c) => {
  if (c.command !== "puknij") return;
  try {
    await hejka.xmpp.message(c.account, c.jid, { name: "puk", ns: NS, attrs: { ile: "1" } });
    hejka.log(`puknięto: ${c.jid}`);
  } catch (e) {
    hejka.log(`puknij: ${e.message}`);
  }
});

hejka.on("xmpp-extension", (e) => {
  if (e.stanza !== "message" || e.payload.name !== "puk") return;
  puk += 1;
  const kto = e.from.split("/")[0];
  hejka.log(`puk od ${kto} (${puk})`);
  hejka.notify(`${kto} puka do Ciebie`, "Puk, puk!");
});

// Odpowiedź na <ile/>: element wyniku; inne zapytania – błąd (undefined od wszystkich funkcji).
hejka.on("xmpp-iq", (q) => {
  if (q.type !== "get" || q.payload.name !== "ile") return undefined;
  hejka.log(`pytanie od ${q.from}`);
  return { name: "ile", ns: NS, children: [String(puk)] };
});
