// Słuchany utwór – przykładowa wtyczka Hejka IM (API 3, opis w docs/WTYCZKI.md).
// `hejka.nowPlaying` (uprawnienie tune; kontakty widzą utwór tylko z opcją „Pokazuj kontaktom
// słuchany utwór” w Ustawieniach), filtr „status” (opis stanu ustawiany przez użytkownika) i zdarzenie
// `auto-away` (początek i koniec automatycznego oddalenia). Prawdziwa wtyczka brałaby utwór
// z odtwarzacza – tu jest stała lista.
"use strict";

const plyta = [
  { artist: "Kult", title: "Arahja", source: "Spokojnie", length: 254 },
  { artist: "Republika", title: "Biała flaga", source: "Nowe sytuacje", length: 233 },
];
let nr = 0;
let pauza = false;

async function pokaz() {
  const t = pauza ? null : plyta[nr];
  const widoczny = await hejka.nowPlaying(t);
  hejka.log(`utwór: ${t ? `${t.artist} – ${t.title}` : "brak"}, ${widoczny ? "widoczny" : "ukryty"}`);
}

hejka.on("start", async () => {
  await hejka.filter("status", (s) => {
    if (!s.body.includes("{utwor}")) return undefined;
    const t = plyta[nr];
    const opis = s.body.replace("{utwor}", `${t.artist} – ${t.title}`);
    hejka.log(`opis: ${opis}`);
    return opis;
  });
  await pokaz();
  hejka.log("uruchomiona");
});

hejka.on("command", async (c) => {
  if (c.command !== "nastepny") return;
  nr = (nr + 1) % plyta.length;
  await pokaz();
});

hejka.on("auto-away", async (a) => {
  hejka.log(`autooddalenie: ${a.active ? "początek" : "koniec"} (${a.status})`);
  pauza = a.active;
  await pokaz();
});
