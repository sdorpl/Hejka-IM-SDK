# Hejka IM SDK

Wszystko, czego potrzeba do pisania **wtyczek** do komunikatora [Hejka IM](https://github.com/sdorpl/hejka-im) –
bez znajomości i bez pobierania kodu programu. Wtyczka rozmawia z programem wyłącznie komunikatami JSON
opisanymi w `docs/WTYCZKI.md`; nie ma plików nagłówkowych ani bibliotek programu do dołączania.

Licencja: GPL-3.0-or-later (`LICENSE`).

## Co jest w repozytorium

| Ścieżka | Zawartość |
|---|---|
| `docs/WTYCZKI.md` | pełny opis API wtyczek (API 1–3): `addon.json`, uprawnienia, zdarzenia, akcje, limity, wtyczki protokołowe WASM |
| `docs/sdk.html` | ten sam opis jako strona z indeksem wszystkich zdarzeń i akcji (otwórz w przeglądarce) |
| `docs/PACZKA.md` | paczka `.hjk` i wspólne pola `addon.json` |
| `examples/` | działające przykłady – wtyczki JS (API 1–3) i wtyczki protokołowe WASM w Ruście |
| `tools/pack-addon.py` | pakowanie katalogu dodatku w paczkę `.hjk` |
| `tools/sdk-site.py` | generowanie `docs/sdk.html` z `docs/WTYCZKI.md` (`--check` – czy aktualna) |
| `tools/lang.py` | zbieranie tekstów dodatku do `lang/<kod>.json` (tłumaczenia, od programu 0.9.29; `--check`) |

## Dwa rodzaje wtyczek

**Wtyczka JS** – skrypt `plugin.js` uruchamiany przez program w osobnym wątku (Web Worker), z dostępem do
obiektu `hejka` w granicach uprawnień z `addon.json`: polecenia w menu, filtry wiadomości, powiadomienia,
karty rozmów, dane kontaktów, własne rozszerzenia XMPP i inne. Nie trzeba nic kompilować.

**Wtyczka protokołowa (WASM)** – moduł `.wasm` (cel `wasm32-unknown-unknown`) dodający do Hejki **inną sieć**
(jak dodatki GG, IRC, Discord). Program uruchamia osobną instancję modułu dla każdego konta tej sieci,
podaje mu zdarzenia (`start`, `connect`, dane z gniazda, zegary…) i wykonuje zwrócone akcje (otwarcie gniazda,
wiadomość przychodząca, lista kontaktów…). Moduł eksportuje `hejka_alloc` i `hejka_message` i importuje
`hejka.send` – szczegóły w `docs/WTYCZKI.md`, „Wtyczki protokołowe (WASM)”.

## Przykłady

| Katalog | Rodzaj | Co pokazuje |
|---|---|---|
| `examples/autoodpowiedz` | JS, API 1 | autoodpowiedź w stanie „Nieobecny”, polecenia w menu |
| `examples/statystyki` | JS, API 2 | licznik wiadomości, karta w oknie rozmów |
| `examples/skroty` | JS, API 2 | filtry wiadomości – rozwijanie skrótów |
| `examples/makra` | JS, API 3 (od 0.9.20) | makra tekstowe: okno z listą i edycją, wybór w rozmowie, przyciski i skróty `/m1`… (z `js/hejka-ui.js`) |
| `examples/konta`, `niewyslane`, `gwiazdki`, `otwieranie`, `zgloszenia`, `utwor`, `pukanie`, `zaczep-*`, `nowosci` | JS, API 3 | konta, szkice, ikony i podmenu, otwieranie okien, własne odnośniki, słuchany utwór, rozszerzenia XMPP, wiadomości między wtyczkami, źródła powiadomień |
| `examples/notatnik` | JS, API 3 (od 0.9.20) | własne okna: lista ze szczegółami, formularz, pytanie, `opens` |
| `examples/panel` | JS, API 3 (od 0.9.20) | panel administracji: działy, role, uprawnienia (z `js/hejka-ui.js`), kontrakt okien dla skórek |
| `examples/kreator` | JS, API 3 (od 0.9.20) | kreator z krokami (z `js/hejka-ui.js`) |
| `examples/polozenie` | JS, API 3 (od 0.9.25) | położenie za zgodą użytkownika, widok odświeżany pociągnięciem w dół |
| `examples/hello-plugin` | WASM, Rust | najmniejszy szkielet wtyczki protokołowej |
| `examples/przekaznik` | WASM, Rust | pełna mała sieć: gniazdo TCP, wiersze JSON, wszystkie akcje sterowane przez serwer |

Opis przykładów JS – w `docs/WTYCZKI.md` (na początku) i w komentarzu na górze każdego `plugin.js`.

## Okna wtyczek

- `js/hejka-ui.js`, `rust/hejka-ui` – budowniczowie widoków (JS i Rust);
- `tools/view-preview` – podgląd okna w przeglądarce, na komputerze i telefonie;
- `tools/check-views.mjs` – sprawdzenie widoków przykładów walidatorem programu (`hejka-view-check`).

Opis: `docs/WTYCZKI.md`, „Widoki – przewodnik”.

## Szybki start – wtyczka JS

```bash
cp -r examples/autoodpowiedz moja-wtyczka
# zmień "id" i "name" w moja-wtyczka/addon.json, potem plugin.js
python3 -I tools/pack-addon.py moja-wtyczka moja-wtyczka.hjk
```

Paczkę instaluje się w programie: Program → „Zainstaluj dodatek z pliku…” (albo przeciągnięcie na okno).
Instalator pokazuje uprawnienia wtyczki; dziennik wtyczki i jej ustawienia są w Program → „Dodatki…”.

## Szybki start – wtyczka protokołowa (Rust → WASM)

```bash
rustup target add wasm32-unknown-unknown
cd examples/przekaznik
./build.sh            # moduł .wasm + paczka przekaznik.hjk
```

Własną zacznij od kopii `examples/hello-plugin` (albo `examples/przekaznik`): zmień nazwę pakietu w
`Cargo.toml`, `id` i `protocol` w `addon.json` i obsługę zdarzeń w `src/lib.rs`. Paczka wtyczki protokołowej to
`addon.json` z polami `plugin.module` (plik `.wasm`) i `plugin.protocol` (nazwa sieci, domena, pole loginu,
serwery) oraz sam moduł – przykład w `examples/przekaznik/addon.json`, pełny opis w `docs/WTYCZKI.md`.

## Zgodność

Opis i przykłady odpowiadają programowi Hejka IM **0.9.28** (API wtyczek 3). Wtyczka podaje w `addon.json`
wersję API, której używa; program obsługuje API 1, 2 i 3. Funkcje dodane w późniejszych wersjach programu są
w opisie oznaczone („od 0.9.6” itd.).

Wersję programu i API w tym pliku, `tools/pack-addon.py` i kod `examples/przekaznik/src/lib.rs` uzupełnia
z programu jego `tools/sync-sdk.py` – zmieniaj je w repozytorium programu.

## Zmiana opisu API

Źródłem jest `docs/WTYCZKI.md`; po zmianie: `python3 -I tools/sdk-site.py` (nie edytuj `docs/sdk.html` ręcznie).
Przykłady wtyczek JS sprawdza test programu (`crates/hejka-theme/tests/examples.rs` w repozytorium Hejka IM,
który szuka tego repozytorium obok siebie jako `../Hejka-IM-SDK` albo w zmiennej `HEJKA_SDK`).
