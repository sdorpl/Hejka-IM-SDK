// Numery zgłoszeń – przykładowa wtyczka Hejka IM (API 3, opis w docs/WTYCZKI.md).
// Odnośniki w treści (`plugin.links`) robi okno rozmowy według opisu wtyczki; skrypt nic nie musi robić.
// Uprawnienie `http` jest potrzebne, bo adresy odnośników mogą prowadzić tylko do hostów z `plugin.http`.
"use strict";

hejka.on("start", () => hejka.log("uruchomiona"));
