// Przykład „Kreator konta”: szkielet `wizard` (API 3, program od 0.9.20). Program rysuje kroki i przyciski,
// a wtyczka dostaje „next”, „back” i „finish” z wartościami pól obecnego kroku i odsyła następny krok.
// Widoki składa `ui` z js/hejka-ui.js (plik `.prepend`).
"use strict";

const STEPS = ["Serwer", "Dane", "Gotowe"];
let step = 0;
let error = "";
let data = {};

const fresh = () => { step = 0; error = ""; data = { server: "klub", nick: "", save: "1" }; };

function draw() {
  const warn = error ? [ui.notice("error", error)] : [];
  const pages = [
    () => [ui.fields([ui.select("server", "Gdzie założyć konto?", data.server,
      [{ value: "klub", label: "Klub", description: "Serwer klubu, dla członków" },
        { value: "publiczny", label: "Publiczny", description: "Otwarty dla wszystkich" }], { choice: "cards" })])],
    () => [...warn, ui.fields([
      ui.text("nick", "Pseudonim", data.nick, { required: true, max: 20, placeholder: "np. ola" }),
      ui.check("save", "Pamiętaj wybór", data.save),
    ])],
    () => [ui.heading("Wszystko gotowe"), ui.person(data.nick, [["Serwer", data.server], ["Pamiętaj", data.save ? "tak" : "nie"]])],
  ];
  return hejka.views.open("kreator", ui.view("Nowe konto", pages[step](), { layout: "wizard", steps: STEPS, step }));
}

function next(ev) {
  Object.assign(data, ev.values);
  // `required` pilnuje tylko okno – wtyczka i tak sprawdza.
  error = step === 1 && !/^[a-z0-9]{2,20}$/.test(data.nick) ? "Pseudonim: 2–20 małych liter i cyfr." : "";
  if (!error) step += 1;
  return draw();
}

hejka.on("command", () => { fresh(); return draw(); });
hejka.on("view-event", ui.on("kreator", {
  "button:next": next,
  back: () => { step = Math.max(0, step - 1); error = ""; return draw(); },
  "button:finish": async () => {
    if (data.save) await hejka.storage.set("last", JSON.stringify(data));
    return hejka.views.close("kreator");
  },
}));
