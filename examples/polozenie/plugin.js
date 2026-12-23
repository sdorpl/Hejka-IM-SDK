// Przykład „Gdzie jestem” (API 3, program od 0.9.25): `hejka.location()` i widok z `refresh: true`.
// Widok składa `ui` z js/hejka-ui.js (plik `.prepend`).
"use strict";

const WARSAW = { lat: 52.23, lon: 21.01 };
let draws = 0;

/** Odległość po powierzchni Ziemi (km). */
function distance(a, b) {
  const rad = (x) => (x * Math.PI) / 180;
  const s = Math.sin(rad(b.lat - a.lat) / 2) ** 2
    + Math.cos(rad(a.lat)) * Math.cos(rad(b.lat)) * Math.sin(rad(b.lon - a.lon) / 2) ** 2;
  return Math.round(2 * 6371 * Math.asin(Math.sqrt(s)));
}

function draw(text) {
  draws += 1;
  return hejka.views.open("gdzie", ui.view("Gdzie jestem", [
    ui.paragraph(text),
    ui.paragraph(`Odświeżono: ${draws}`),
    ui.buttons([ui.button("pytaj", "Podaj położenie", { primary: true })]),
  ], { refresh: true }));
}

/** Tylko po działaniu użytkownika – inaczej program odmówi. `null` – użytkownik nie wyraził zgody. */
async function ask() {
  try {
    const p = await hejka.location();
    hejka.log(p ? `położenie: ${p.lat} ${p.lon}` : "położenie: odmowa");
    return p ? `Do Warszawy masz ${distance(p, WARSAW)} km.` : "Bez położenia nie policzę odległości.";
  } catch (e) {
    hejka.log(`położenie: błąd (${e.message})`);
    return e.message;
  }
}

hejka.on("start", async () => {
  await ask(); // bez działania użytkownika – błąd w dzienniku
  hejka.log("uruchomiona");
});
hejka.on("command", () => draw("Naciśnij przycisk, a program zapyta o zgodę."));
hejka.on("view-event", ui.on("gdzie", {
  "button:pytaj": async () => draw(await ask()),
  "button:refresh": () => { hejka.log("odświeżenie"); return draw("Odświeżono widok."); },
}));
