# Paczka dodatku `.hjk` – format wspólny

Wtyczka (tak jak skórka, zestaw emotikon i zestaw dźwięków) to katalog z plikiem `addon.json` i plikami, do których
opis się odwołuje. Do rozpowszechniania pakuje się go w **paczkę `.hjk`**, czyli zwykłe archiwum ZIP. Pliki mogą
leżeć w korzeniu archiwum albo w jednym katalogu najwyższego poziomu (spakowany katalog dodatku). Część opisu
właściwa wtyczkom (`"kind": "plugin"`, pole `plugin`) – `docs/WTYCZKI.md`. Skórki, emotikony i dźwięki opisuje
`docs/DODATKI.md` w repozytorium programu (https://github.com/sdorpl/hejka-im).

Paczkę instaluje się w programie z menu Program → „Zainstaluj dodatek z pliku…”, w Ustawienia → Dodatki, upuszczając
ją na okno programu albo podając przy uruchomieniu (`hejka-im paczka.hjk`). Instalator pokazuje opis paczki
(a dla wtyczki – uprawnienia) i instaluje ją dopiero po potwierdzeniu. Paczka o tym samym identyfikatorze zastępuje
poprzednią wersję.

Paczkę z katalogu robi `python3 -I tools/pack-addon.py <katalog> <paczka.hjk>` (albo dowolny program do ZIP).

## Opis `addon.json`

```json
{
  "format": 1,
  "kind": "plugin",
  "id": "moja-wtyczka",
  "name": "Moja wtyczka",
  "version": "1.0",
  "author": "Imię Nazwisko",
  "description": "Krótki opis widoczny w instalatorze.",
  "license": "GPL-3.0-or-later",
  "plugin": { "api": 3, "script": "plugin.js", "permissions": [] }
}
```

| Pole | Wymagane | Znaczenie |
|---|---|---|
| `format` | tak | wersja formatu – dziś `1` |
| `kind` | tak | `skin`, `emoticons`, `sounds` albo `plugin` |
| `id` | tak | identyfikator i nazwa katalogu: małe litery a–z, cyfry, `-`, `_`, do 64 znaków; `standard` jest zarezerwowany |
| `name` | tak | nazwa, do 64 znaków |
| `version`, `author`, `description`, `license` | nie | do 32, 128, 1024 i 64 znaków |

Do tego część zależna od rodzaju – dla wtyczki pole `plugin` (`docs/WTYCZKI.md`). Plik w UTF-8, do 256 KiB.

## Ikony dodatku w skórkach

Od programu 0.9.22 skórka może podmienić ikony dodatku: w katalogu swoich ikon (`skin.icon_set`) ma podkatalog nazwany
`id` dodatku, a w nim pliki o nazwach kluczy z `protocol.icons` (np. `gg/available.png`) i `plugin.icons`
(np. `gg/cmd-roulette.svg`) – PNG, SVG albo GIF. Dlatego nie zmieniaj `id` dodatku ani kluczy ikon bez potrzeby. Dodatek nic
nie musi robić; polecenia z ikoną programu (`icon: "search"`) zmieniają się razem z ikoną programu.

## Ograniczenia paczki

Paczka do 32 MiB, do 512 plików, plik po rozpakowaniu do 16 MiB (do programu 0.9.30 – 8 MiB), całość do 64 MiB. Ścieżki tylko względne:
bez `..`, liter dysków, plików ukrytych (z kropką na początku), nazw urządzeń Windows (`con`, `nul`, `com1`…)
i plików różniących się tylko wielkością liter; w nazwach litery, cyfry, `.`, `_`, `-` i spacja. ZIP bez
szyfrowania i bez ZIP64, metody „bez kompresji” albo deflate. Paczka, która nie spełnia tych warunków albo
odwołuje się do brakującego pliku, nie jest instalowana – instalator podaje powód.
