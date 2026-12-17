// Nowości – przykładowa wtyczka Hejka IM (API 3, opis w docs/WTYCZKI.md).
// Źródło powiadomień (wzór NewsSource): `hejka.news.source` zgłasza źródło (przy każdym uruchomieniu),
// `hejka.news.item` dodaje wpis do widoku „Powiadomienia” (ten sam tytuł i adres drugi raz – bez zmian),
// zdarzenie `news-fetch` – użytkownik odświeża wpisy. Użytkownik może wyłączyć źródło w menedżerze.
"use strict";

const ZRODLO = "hejka";
let nr = 2;

async function wpis(n) {
  const id = await hejka.news.item(ZRODLO, {
    title: `Wpis numer ${n}`,
    text: "Przykładowy wpis źródła powiadomień",
    url: `https://hejka.example/nowosci/${n}`,
  });
  hejka.log(`wpis ${n}: ${id === null ? "pominięty" : "dodany"}`);
}

hejka.on("start", async () => {
  await hejka.news.source(ZRODLO, "Nowości Hejki", "kanal");
  await wpis(1);
  await wpis(2);
  hejka.log("uruchomiona");
});

hejka.on("news-fetch", async (f) => {
  if (!f.sources.includes(ZRODLO)) return;
  nr += 1;
  await wpis(nr);
});
