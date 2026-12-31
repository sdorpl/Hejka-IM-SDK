# Wtyczki Hejka IM – SDK dla autorów

Wtyczka to dodatek rodzaju `plugin`: skrypt JavaScript z opisem w `addon.json`, pakowany jak każdy dodatek
w paczkę `.hjk` (format paczki i wspólne pola opisu – `docs/PACZKA.md`). Wtyczka działa na każdej platformie
programu (Linux, Windows, Android) i nie zależy od systemu.

Przykłady:

- `examples/autoodpowiedz/` (API 1) – autoodpowiedź w stanie „Nieobecny”, z poleceniem w menu Program,
  w menu kontaktu i przyciskiem w oknie rozmów, z ustawieniami i własnymi danymi;
- `examples/statystyki/` (API 2) – liczy wiadomości z rozmówcami, pokazuje licznik w podpowiedzi
  kontaktu, zmienia napis swojego polecenia, otwiera rozmowę w tle i zamyka kartę, odtwarza dźwięk;
- `examples/skroty/` (API 2) – filtry wiadomości: rozwija skróty przed wysłaniem i w wiadomościach
  przychodzących, nie wysyła wiadomości zaczętej od „//”;
- `examples/konta/` (API 3) – konta programu w dymku, gotowość listy i zmiany kontaktów w dzienniku,
  dymek przy prośbie o uwagę, prośba o uwagę z menu kontaktu;
- `examples/niewyslane/` (API 3) – zapamiętuje niewysłany tekst zamkniętej karty, przypomina o nim
  wierszem informacji i znaczkiem z własną ikoną, przycisk wstawia go z powrotem;
- `examples/gwiazdki/` (API 3) – polecenia z ikonami i w podmenu, gwiazdka (znaczek kontaktu) dla
  kilku zaznaczonych kontaktów, liczenie znaków zaznaczonego tekstu z menu okna rozmowy;
- `examples/otwieranie/` (API 3) – otwiera historię, wizytówkę i dodawanie kontaktu z menu kontaktu,
  własne ustawienia i stronę pomocy (tylko po kliknięciu polecenia) z menu Program;
- `examples/zgloszenia/` (API 3) – własne odnośniki w treści: numery zgłoszeń („#1234”) i strony wiki
  („wiki:Hasło”) prowadzą do serwisu projektu.
- `examples/utwor/` (API 3) – słuchany utwór (`now-playing`, pokazywany kontaktom za zgodą użytkownika),
  filtr opisu stanu (`{utwor}` w opisie zamienia na utwór) i pauza na czas automatycznego oddalenia (`auto-away`).
- `examples/pukanie/` (API 3) – własne rozszerzenie XMPP: element `<puk/>` w wiadomości w obie strony
  i odpowiedź na zapytanie IQ `<ile/>` (`xmpp.namespaces`, `hejka.xmpp`, zdarzenia `xmpp-extension` i `xmpp-iq`).
- `examples/zaczep-pytanie/` i `examples/zaczep-odpowiedz/` (API 3) – wiadomości między wtyczkami:
  polecenie jednej rozgłasza „przyklad/ping”, druga odpowiada „przyklad/pong”.
- `examples/nowosci/` (API 3) – źródło powiadomień: wpisy z ikoną źródła w widoku „Powiadomienia”,
  odświeżanie (`news-fetch`), klik otwiera stronę wpisu.
- `examples/notatnik/` (API 3, od programu 0.9.20) – własne okna wtyczki JS (`ui.windows`): lista ze szczegółami
  w osobnym oknie, formularz opcji z paskiem zapisu, pytanie przed usunięciem i `opens`.
- `examples/panel/` (API 3, od programu 0.9.20) – panel administracji: działy, role z kolejnością i menu, podstrona
  z zakładkami i uprawnieniami, pasek zapisu; widoki przez `js/hejka-ui.js`.
- `examples/kreator/` (API 3, od programu 0.9.20) – kreator konta: kroki, sprawdzanie danych, karta podsumowania.
- `examples/polozenie/` (API 3, od programu 0.9.25) – położenie użytkownika za jego zgodą (`location-get`) i widok
  odświeżany gestem (`refresh`).
- wtyczka „Gofile” (repozytorium `Hejka-IM-Gofile`, API 3, od programu 0.9.10) – własna forma doręczenia plików:
  plik wysłany z okna rozmowy trafia na gofile.io, a rozmówca dostaje odnośnik (`plugin.upload`, niżej
  „Forma doręczenia plików”).

Paczka: `python3 -I tools/pack-addon.py examples/autoodpowiedz autoodpowiedz.hjk`.

## Wersje API

| Wersja | Co dodaje |
|---|---|
| 1 | zdarzenia wiadomości, stanów i poleceń; akcje wysyłania, powiadomień, stanu, wstawiania tekstu, danych wtyczki |
| 2 | lista kontaktów i wizytówki, dodawanie/usuwanie/blokowanie kontaktów, pokoje i stan pisania, karty okna rozmów, stan jednego konta i stan kierowany, rozłączenie konta, zmiana poleceń, dopisek w podpowiedzi kontaktu, dźwięki, kontrolowany klient HTTP (pobieranie i wysyłanie), filtry wiadomości, wersja i język programu w `start` |
| 3 | od programu 0.9.10 także formy doręczenia plików (`upload`, `files.upload`); konta programu, gotowość listy, zmiany kontaktów, stan blokady, prośby o uwagę; wiersz informacji w oknie rozmowy, znaczki kart z ikonami wtyczki (`icons`), niewysłany tekst zamkniętej karty; ikony i podmenu poleceń, polecenia dla kilku zaznaczonych kontaktów i dla tekstu z okna rozmowy, znaczki kontaktów; otwieranie okien programu i stron po poleceniu użytkownika; własne odnośniki w treści (`links`) |

Program obsługuje wtyczki API 1, 2 i 3. Wtyczka starszego API działa bez zmian (może też wołać nowe akcje,
które nie wymagają nowych uprawnień); uprawnienia API 2 (`contacts.write`, `rooms.read`, `tabs.read`, `tabs.write`,
`sound`, `http`, `messages.filter`) może zadeklarować tylko wtyczka z `"api": 2` albo nowszym. Wtyczki protokołowe (WASM) też mają wersje 1
i 2 – z własnym zestawem zdarzeń i akcji (niżej, „Wtyczki protokołowe (WASM)”).

## Jak działa wtyczka

- Skrypt działa w osobnym wątku (Web Worker okna listy kontaktów) – **bez dostępu do okien (DOM), plików, sieci
  i programu**. Jedyną drogą do programu jest obiekt `hejka`: wtyczka dostaje **zdarzenia** i odpowiada
  **akcjami**. Każdą akcję sprawdza i wykonuje program, nie wtyczka.
- Akcje i zdarzenia z treścią wymagają **uprawnień** zadeklarowanych w `addon.json`. Instalator pokazuje je przed
  instalacją; instalacja oznacza zgodę. W menedżerze wtyczek (Program → „Dodatki…”, zakładka „Wtyczki”, albo Ustawienia
  → Dodatki) użytkownik może je potem odebrać – akcja bez uprawnienia kończy się błędem
  (odrzucona obietnica), zdarzenie bez uprawnienia nie przychodzi.
- Interfejs wtyczki jest **deklaratywny**: polecenia (pozycje menu, przyciski) i pola ustawień opisuje
  `addon.json`, a rysuje je program – tylko jako tekst. Wtyczka nie dostarcza HTML ani CSS.
- Program pilnuje wtyczki: co kilka sekund sprawdza, czy odpowiada; zawieszona (np. pętla bez końca) jest
  zatrzymywana i wyłączana z komunikatem. Wyjątek w wtyczce nie psuje programu ani innych wtyczek – trafia do stanu
  wtyczki w menedżerze. Wyjątek albo błąd składni już przy wykonaniu skryptu (najwyższy poziom, poza obsługą
  zdarzeń) – wtyczka jest zatrzymywana ze stanem „błąd przy starcie” i komunikatem błędu. Zbyt wiele wiadomości (ponad 50 na sekundę) albo za duża wiadomość (ponad 64 KiB) – też
  zatrzymanie albo odrzucenie.
- Tryb awaryjny: `hejka-im --bez-wtyczek` uruchamia program bez wtyczek. Gdy poprzednie uruchomienie przerwało się
  w trakcie startu wtyczek, program pyta przy następnym starcie, co zrobić z wtyczką, która nie zdążyła się
  uruchomić (wyłączyć – zalecane, usunąć albo zostawić).

## Opis `addon.json`

```json
{
  "format": 1,
  "kind": "plugin",
  "id": "autoodpowiedz",
  "name": "Autoodpowiedź",
  "version": "1.0",
  "plugin": {
    "api": 1,
    "script": "plugin.js",
    "permissions": ["messages.read", "messages.send", "status.read", "notify", "chat.insert", "storage"],
    "commands": [
      { "id": "licznik", "label": "Autoodpowiedź: licznik", "place": "program" },
      { "id": "wyslij", "label": "Wyślij autoodpowiedź", "place": "contact" },
      { "id": "wstaw", "label": "Autoodpowiedź", "place": "chat" }
    ],
    "settings": [
      { "id": "tekst", "label": "Treść odpowiedzi", "type": "text", "max": 500, "default": "Jestem nieobecny." },
      { "id": "raz", "label": "Odpowiadaj każdemu rozmówcy tylko raz", "type": "bool", "default": true },
      { "id": "ile", "label": "Ile razy", "type": "number", "min": 1, "max": 10, "default": 1 }
    ]
  }
}
```

| Pole `plugin` | Znaczenie |
|---|---|
| `api` | wersja API – `1`, `2` albo `3`; wtyczka dla innej wersji nie jest instalowana |
| `script` | plik `.js` w paczce, UTF-8, do 512 KiB |
| `permissions` | uprawnienia (niżej); nieznane – paczka odrzucona |
| `commands` | do 16 poleceń (API 3 – do 32, od programu 0.9.14 – do 96: starszy program odrzuci opis z ponad 32 poleceniami; od programu 0.9.9 działania `settings` liczą się osobno – do 16 obok poleceń menu): `id` (jak identyfikator dodatku), `label` (do 64 znaków), `place`: `program` (menu Program, nad „Dodatki…”), `contact` (menu kontaktu), `chat` (przycisk na pasku okna rozmów); API 3 także `contacts` (menu kilku kontaktów zaznaczonych Ctrl+klikiem i menu jednego kontaktu – lista kontaktów w zdarzeniu `command`) i `text` (menu pola pisania i menu wiadomości w oknie rozmowy – zaznaczony tekst, bez zaznaczenia całe pole albo treść wiadomości); `icon` (API 3) – nazwa ikony z `plugin.icons`, a od programu 0.9.6 także nazwa ikony z zestawu programu (kontrakt skórek, np. `contact-add`, `room-add`, `account`, `search` – w barwach skórki, jak ikony menu programu; starszy program odrzuci taki opis), pokazywana przed napisem; `group` (API 3, do 64 znaków) – polecenia jednej wtyczki z tym samym `group` w jednym miejscu tworzą podmenu o tym napisie (na pasku okna rozmów – przycisk z menu). Miejsca `contacts` i `text` – tylko wtyczki JS. Od programu 0.8.5 (API 3) także `settings` – przycisk w karcie „Działania” na stronie wtyczki w oknie „Dodatki” (działania konfiguracyjne, które nie zaśmiecają menu programu; `group` – nagłówek grupy przycisków); u wtyczki sieci polecenie idzie do sesji połączonych kont. Od programu 0.9.6 (API 3) także `message` – tylko wtyczki sieci: pozycja menu wiadomości w rozmowach i konferencjach tej sieci (zdarzenie `command` z identyfikatorem wiadomości); polecenia `chat` i `message` wtyczki sieci program pokazuje tylko w oknach tej sieci. Od programu 0.9.8 (API 3) także `participant` – tylko wtyczki sieci: menu uczestnika na liście konferencji (zdarzenie `command` z `room`, `participant` i `nick`) |
| `settings` | do 32 pól: `id`, `label`, `type`: `text` (`max` – długość, domyślnie 200, najwięcej 2000), `bool`, `number` (`min`, `max`, liczby całkowite); `default` musi pasować do pola. Od programu 0.8.5 (API 3): `group` (do 64 znaków) – nagłówek grupy pól, `help` (do 300 znaków) – opis pod polem. Strona wtyczki zapisuje zmianę pola od razu (tekst – po chwili) |
| `http` | API 2: do 16 hostów, z których wtyczka może pobierać i na które może wysyłać (`http-get`, `http-post`) – nazwa dokładna albo `*.domena`, bez adresów IP i portów; tylko razem z uprawnieniem `http` (i odwrotnie); instalator i menedżer pokazują listę. Wtyczka protokołowa może podać wpis `{ "host": …, "plain": true }` – z tego hosta wolno pobierać także bez szyfrowania (`http://`, tylko port 80), np. gdy serwer sieci nie ma HTTPS; instalator dopisuje to przy hoście |
| `links` | API 3: do 16 własnych odnośników w treści rozmów – `{ "pattern": "#{liczba}", "url": "https://zgloszenia.example.org/{liczba}" }`. Wzorzec (do 200 znaków, bez odstępów) to **tekst dosłowny z polami**, nie wyrażenie regularne: `{liczba}` – cyfry (do 20), `{slowo}` – litery, cyfry i `_` (do 64); 1–3 różne pola rozdzielone tekstem, wzorzec musi mieć tekst dosłowny (sam `{liczba}` zamieniłby każdą liczbę). Pasuje całe słowo wiadomości (bez końcowych znaków przestankowych). `url` – `https://` (do 500 znaków) do hosta z listy `http` (więc wtyczka potrzebuje też uprawnienia `http`), pola tylko ze wzorca – wartości wstawia program (zakodowane jak w adresie). Instalator i menedżer pokazują wzorce i adresy; odnośniki robi okno rozmowy (bez udziału skryptu), klik otwiera przeglądarkę systemu. Tylko wtyczki JS |
| `xmpp` | API 3: `{ "namespaces": ["urn:przyklad:gra:1"] }` – do 8 przestrzeni nazw XML własnych rozszerzeń XMPP (`urn:`, `http://` albo `https://`, do 200 znaków ASCII); razem z uprawnieniem `xmpp`. Przestrzenie programu (lista kontaktów, logowanie, pokoje, archiwum, PEP, rozszerzenia wiadomości, cały `jabber:`…) są zabronione – lista w `crates/hejka-core/src/xmpp_ns.rs` repozytorium programu. Program ogłasza przestrzenie włączonych wtyczek w `disco#info` i skrócie caps; instalator je pokazuje. Tylko wtyczki JS |
| `upload` | API 3, od programu 0.9.10: `{ "label": "Gofile", "description": "…" }` – własna **forma doręczenia plików**: przycisk o napisie `label` (do 32 znaków) w oknie „Forma doręczenia” (opis do 120 znaków – podpowiedź, na telefonie wiersz listy). Razem z uprawnieniem `files.upload`; wymaga listy `http` (pliki idą tylko na te hosty). Opis – niżej, „Forma doręczenia plików”. Tylko wtyczki JS; starszy program odrzuci taki opis |
| `icons` | API 3: do 32 ikon wtyczki – nazwa (jak identyfikator: małe litery, cyfry, `-`, `_`) → plik `.svg` albo `.png` w paczce, do 64 KiB; SVG bez skryptów, `foreignObject` i adresów zewnętrznych (jak ikony sieci). Ikony pokazuje program (znaczki karty `tab-badge` i kontaktu `contact-badge`, ikony poleceń), zawsze jako obrazek |

Innych pól w części `plugin` być nie może (paczka zostanie odrzucona).

### Tłumaczenia dodatku (od programu 0.9.29)

Program działa po polsku i w innych językach (Ustawienia → Język). Dodatek każdego rodzaju może mieć własne
tłumaczenia – sekcja `languages` na **najwyższym poziomie** `addon.json`, obok `plugin` (starszy program ją pomija
i pokazuje teksty z opisu):

```json
"languages": { "en": "lang/en.json" }
```

```json
{ "language": "en", "name": "English", "texts": {
  "Autoodpowiedź: licznik": "Auto-reply: counter",
  "Odpowiedziano: {n}": "Replies sent: {n}",
  "{n} osoba|{n} osoby|{n} osób": { "one": "{n} person", "other": "{n} people" }
} }
```

- Kluczem jest dosłowny **polski** tekst z opisu albo kodu, puste tłumaczenie zostawia tekst polski, a pola `{nazwa}`
  muszą być te same. Polski nie ma pliku. Do 32 języków, plik do 512 KiB; język bez pliku – teksty polskie.
- **Opis tłumaczy program**: `name`, `description` dodatku oraz `label`, `group`, `help`, `description` i `reason` w `plugin`,
  `space_commands` i `location`. Identyfikatorów, wartości domyślnych i nazwy sieci (`protocol.name`) nie zmienia.
  Paczka z błędnym plikiem albo tłumaczeniem niespełniającym limitów opisu nie daje się zainstalować.
- **Teksty z kodu tłumaczy wtyczka**: JS – `hejka.tr("Odpowiedziano: {n}", { n })` i `hejka.trn(n, "{n} osoba", "{n} osoby",
  "{n} osób")` (od zdarzenia `start`; w kodzie najwyższego poziomu skryptu katalogu jeszcze nie ma). Na starszym programie
  tych funkcji brak: `const tr = hejka.tr || ((t, a = {}) => t.replace(/\{(\w+)\}/g, (x, k) => a[k] ?? x));`. WASM – pole
  `texts` wiadomości `start` (`{ language, texts }`, brak – teksty z kodu); w Ruście `hejka_ui::Texts::from_start(&start)`
  i `texts.tr("Brak {ip}", &[("ip", &ip)])`. Kod języka programu: `context.app.language` (JS), `host.language` (WASM).
- Zmiana języka działa po ponownym uruchomieniu programu, więc katalog nie zmienia się w trakcie pracy wtyczki.
- Pliki zbiera i uzupełnia `python3 -I tools/lang.py <katalog dodatku> en --name English` (z `--check` – sprawdza,
  czy niczego nie brakuje).

## Uprawnienia

| Uprawnienie | Daje |
|---|---|
| `messages.read` | zdarzenia `message-in`, `message-out` |
| `messages.send` | akcja `send-message` |
| `contacts.read` | zdarzenie `contact-status` |
| `status.read` | zdarzenia `own-status`, `account-connected`; własny stan w `start` |
| `status.write` | akcja `set-status` |
| `notify` | akcja `notify` |
| `chat.insert` | akcja `insert-text` |
| `storage` | akcje `storage-get`, `storage-set` |
| `contacts.read` (API 2 – więcej) | także zdarzenia `contact-added`, `contact-removed`, `contact-selected`; akcje `contacts-list`, `contact-get`, `contact-vcard`, `contact-tooltip` |
| `messages.read` (API 2 – więcej) | także zdarzenie `typing` |
| `status.read` (API 2 – więcej) | także zdarzenie `account-disconnected` |
| `status.read` (API 3 – więcej) | także akcja `accounts-list`, zdarzenie `auto-away` |
| `status.write` (API 3 – więcej) | także filtr opisu stanu `hejka.filter("status")` |
| `tune` (API 3) | akcja `now-playing` – słuchany utwór pokazywany kontaktom (XEP-0118), gdy użytkownik na to pozwolił |
| `xmpp` (API 3) | akcje `xmpp-iq`, `xmpp-message`, `xmpp-iq-reply`, zdarzenia `xmpp-iq`, `xmpp-extension` – tylko w przestrzeniach `xmpp.namespaces` |
| `news` (API 3) | akcje `news-source`, `news-item`, zdarzenie `news-fetch` – wpisy w widoku „Powiadomienia” |
| `contacts.read` (API 3 – więcej) | także zdarzenia `contact-updated`, `contacts-ready`; pole `blocked` w kontakcie; akcja `contact-badge` |
| `messages.read` (API 3 – więcej) | także zdarzenie `attention` |
| `messages.send` (API 3 – więcej) | także akcja `attention-send` |
| `files.upload` (API 3, od 0.9.10) | forma doręczenia `plugin.upload`: zdarzenia `file-upload`, `file-upload-cancel`; akcje `file-upload-send`, `file-upload-done`, `file-upload-error` |
| `ui.windows` (API 3, od 0.9.20) | własne okna: akcje `dialog`, `dialog-close`, `view-open`, `view-patch`, `view-close`; zdarzenia `dialog-reply`, `view-event`, `view-closed`. Tylko wtyczki JS (wtyczki sieci mają okna bez uprawnienia); starszy program odrzuci opis z tym uprawnieniem |
| `messages.read` + `tabs.read` (API 3) | pole `draft` w zdarzeniu `tab-closed` |
| `tabs.write` (API 3 – więcej) | także akcja `tab-badge` |
| `chat.info` (API 3) | akcja `chat-info` – wiersz informacji w oknie rozmowy |
| `contacts.write` (API 2) | akcje `contact-add`, `contact-remove`, `contact-block` |
| `rooms.read` (API 2) | zdarzenia `room-message-in`, `room-message-out`, `room-presence` |
| `tabs.read` (API 2) | zdarzenia `tab-opened`, `tab-closed`, `tab-activated`; akcja `tabs-list` |
| `tabs.write` (API 2) | akcje `tab-open`, `tab-close`, `tab-focus` |
| `sound` (API 2) | akcja `play-sound` |
| `messages.filter` (API 2) | filtry wiadomości `hejka.filter` (akcja `filter-register`) – zmiana treści przed wysłaniem i przed wyświetleniem, zatrzymanie wysłania |
| `http` (API 2) | akcje `http-get`, `http-post` i (API 3, od 0.9.28) `http-request` – tylko hosty z listy `http`; jedno uprawnienie na pobieranie i wysyłanie (decyzja 2026-12-09), instalator pokazuje je jako „Pobieranie i wysyłanie danych” |

Bez uprawnień wtyczka dostaje `start`, `command` (kliknięcie jej polecenia) i `settings`, może pisać do dziennika
(`log`) i zmieniać swoje polecenia (`command-update`).

## Obiekt `hejka`

```js
hejka.on(nazwa, (dane) => { … })      // zdarzenie; funkcja może być async
hejka.settings                        // bieżące wartości pól ustawień (aktualizowane przed zdarzeniem „settings”)
hejka.plugin                          // { id, name, version, permissions } – uprawnienia zatwierdzone
hejka.call(akcja, argumenty)          // dowolna akcja → Promise (wynik albo błąd z opisem)
hejka.sendMessage(do, treść, konto?)  // = call("send-message", { to, body, account })
hejka.notify(tekst, tytuł?)           // = call("notify", { text, title })
hejka.setStatus(stan?, opis?, opcje?) // = call("set-status", { status, description, account, to }) – opcje API 2
hejka.insertText(konto, jid, tekst)   // = call("insert-text", { account, jid, text })
hejka.storage.get(klucz)              // = call("storage-get", { key }) → tekst albo null
hejka.storage.set(klucz, wartość)     // = call("storage-set", { key, value }); null usuwa
hejka.log(tekst)                      // = call("log", { text }) – dziennik programu i menedżer wtyczek
// od programu 0.9.29 – tłumaczenia z paczki („Tłumaczenia dodatku”)
hejka.tr(tekst, { pole: wartość }?)   // tekst w języku programu
hejka.trn(n, "{n} osoba", "{n} osoby", "{n} osób", pola?)  // odmiana przez liczby
// API 2
hejka.contacts.list(konto?)           // = call("contacts-list", { account }) → [kontakt]
hejka.contacts.get(konto, jid)        // = call("contact-get", …) → kontakt albo null
hejka.contacts.vcard(konto, jid)      // = call("contact-vcard", …) → wizytówka (czeka do 15 s)
hejka.contacts.add(konto, jid, nazwa?, grupa?) / .remove(konto, jid) / .block(konto, jid, blokuj = true)
hejka.contacts.setTooltip(konto, jid, tekst | null)  // = call("contact-tooltip", …)
hejka.tabs.list() / .open(konto, jid) / .close(konto, jid) / .focus(konto, jid)
hejka.updateCommand(polecenie, { label?, hidden? })  // = call("command-update", …)
hejka.playSound(dźwięk)               // = call("play-sound", { sound })
hejka.http.get(adres, max?)           // = call("http-get", { url, max }) → { url, type, body }
hejka.http.post(adres, treść, typ?, max?) // = call("http-post", { url, body, type, max }) → { url, type, body }
hejka.filter("send" | "display", (wiadomość) => …)  // filtr wiadomości (niżej, „Filtry wiadomości”)
// API 3
hejka.accounts.list()                 // = call("accounts-list") → [konto]
hejka.contacts.attention(konto, jid)  // = call("attention-send", { account, jid }) – prośba o uwagę
hejka.chatInfo(konto, jid, tekst)     // = call("chat-info", { account, jid, text })
hejka.tabs.badge(konto, jid, { text } | { icon } | null)  // = call("tab-badge", …); null usuwa
hejka.contacts.badge(konto, jid, { text } | { icon } | null)  // = call("contact-badge", …); null usuwa
hejka.open(okno, { account, jid })   // = call("open", { window, account, jid }) – okno programu
hejka.openUrl(adres)                  // = call("open-url", { url }) – strona https:// po poleceniu
hejka.location()                      // = call("location-get") – { lat, lon } za zgodą użytkownika albo null (od 0.9.25)
hejka.filter("status", (opis) => …)   // filtr opisu stanu (niżej, „Filtry wiadomości”)
hejka.nowPlaying(utwór | null)        // = call("now-playing", utwór) → czy kontakty go zobaczą
hejka.xmpp.iq(konto, adres, "get" | "set", element)  // = call("xmpp-iq", …) → element odpowiedzi albo null
hejka.xmpp.message(konto, adres, element, { body?, type? })  // = call("xmpp-message", …)
hejka.on("xmpp-iq", (q) => element | null | false)  // odpowiedź na zapytanie do nas (niżej)
hejka.hook(nazwa, (dane, od) => …)    // zaczep na wiadomości innych wtyczek (akcja „hook-register”)
hejka.hookSend(nazwa, dane)           // = call("hook-send", { name, data }) → liczba odbiorców
hejka.news.source(źródło, nazwa, ikona?)  // = call("news-source", …) – źródło powiadomień
hejka.news.item(źródło, { title, text?, time?, url? })  // = call("news-item", …) → numer wpisu albo null
// od programu 0.9.28 (http)
hejka.http.request(adres, { method?, headers?, body?, max? })  // = call("http-request", …) → { status, headers, body }
// od programu 0.9.10 (files.upload)
hejka.upload.send(wysyłka, adres, { method?, field?, form?, headers?, max? })  // = call("file-upload-send", …) → { status, type, body }
hejka.upload.done(wysyłka, odnośnik, tekst?)  // = call("file-upload-done", { upload, url, text })
hejka.upload.error(wysyłka, powód)    // = call("file-upload-error", { upload, text })

// od programu 0.9.20 (ui.windows) – treść jak w „Okno wtyczki” i „Widoki wtyczki”
hejka.dialog(numer, { title, text, buttons, fields, … })  // = call("dialog", { request, … }); odpowiedź: zdarzenie „dialog-reply”
hejka.closeDialog(numer)
hejka.views.open(widok, { title, blocks, layout, window, … })  // = call("view-open", { view, … })
hejka.views.patch(widok, bloki)       // = call("view-patch", { view, blocks })
hejka.views.close(widok)
```

Kontakt (`contacts-list`, `contact-get`): `{ account, jid, name, groups, status, description, subscription,
blocked }` (`subscription`: `none`, `to`, `from`, `both`; `blocked` – API 3, kontakt na liście zablokowanych
konta, XEP-0191).

Konto (`accounts-list`, API 3; wzór `GetUserUID`, `GetNetworkState`, `GetAccountInfo`, `DefaultNick`):
`{ account, jid, network, connection, status, description, nick, ready }` – `network`: `jabber` albo
identyfikator wtyczki protokołowej; `connection`: `offline`, `connecting`, `retrying`, `online`, `auth_failed`;
`status` i `description` – wybrany stan konta (`unavailable` i pusty opis, gdy konto nie jest połączone);
`nick` – domyślny pseudonim (część adresu przed „@”, jak przy wejściu do pokoju); `ready` – lista kontaktów
wczytana w tym połączeniu (jak zdarzenie `contacts-ready`). Kolejność – jak w Ustawienia → Konta.

### Zdarzenia

| Zdarzenie | Dane | Uprawnienie |
|---|---|---|
| `start` | `{ app: { name, version, language, platform, api }, own?: { status, description } }` (`app` – API 2; `own` – z `status.read`) | – |
| `command` | `{ command, account, jid }` (`account`, `jid` – `null` dla miejsca `program`); API 3: miejsce `contacts` – `{ command, contacts: [{ account, jid }] }` (1–100 kontaktów, bez powtórzeń; `account`, `jid` – `null`), miejsce `text` – także `text` (do 4000 znaków, wiersze zostają, dłuższy tekst przycięty) | – |
| `settings` | wartości wszystkich pól | – |
| `message-in` | `{ account, from, body }` – wiadomość w rozmowie (nie w pokoju) | `messages.read` |
| `message-out` | `{ account, to, body }` – wysłana z okna albo przez inną wtyczkę | `messages.read` |
| `contact-status` | `{ account, jid, status, description }` | `contacts.read` |
| `own-status` | `{ account, status, description }` (`account` – `null` dla wszystkich kont) | `status.read` |
| `account-connected` | `{ account, jid }` | `status.read` |
| `account-disconnected` (API 2) | `{ account, reason }` – połączone konto straciło połączenie (rozłączenie, ponawianie, zły login; `reason` może być pusty) | `status.read` |
| `typing` (API 2) | `{ account, jid, state }` – `composing`, `paused`, `active`, `inactive`, `gone` | `messages.read` |
| `contact-added` (API 2) | `{ account, jid, name, groups }` – nowy kontakt na liście (także z innego urządzenia) | `contacts.read` |
| `contact-removed` (API 2) | `{ account, jid }` | `contacts.read` |
| `contact-selected` (API 2) | `{ account, jid }` – kontakt zaznaczony na liście | `contacts.read` |
| `room-message-in` (API 2) | `{ account, room, nick, body }` – wiadomość w pokoju (bez historii z serwera) | `rooms.read` |
| `room-message-out` (API 2) | `{ account, room, body }` – własna wiadomość w pokoju | `rooms.read` |
| `room-presence` (API 2) | `{ account, room, nick, jid, status, description, left, new_nick }` – uczestnik wszedł, zmienił stan albo wyszedł (`jid` – gdy pokój go ujawnia) | `rooms.read` |
| `tab-opened` / `tab-closed` (API 2) | `{ account, jid, room }` – karta okna rozmów otwarta / zamknięta; w `tab-closed` (API 3) także `draft` – niewysłany tekst z pola pisania, gdy użytkownik zamknął oglądaną kartę z tekstem w polu (tylko wtyczki z `messages.read`; bez tekstu, przy zamknięciu całego okna i przez `tab-close` – pole nie występuje) | `tabs.read` |
| `tab-activated` (API 2) | `{ account, jid, room }` – wybrana karta | `tabs.read` |
| `contact-updated` (API 3) | `{ account, jid, name, groups }` – zmieniona nazwa albo grupy kontaktu z listy (także z innego urządzenia; `name` – `null` bez nazwy) | `contacts.read` |
| `contacts-ready` (API 3) | `{ account }` – lista kontaktów konta wczytana po połączeniu (stany kontaktów przychodzą później, zdarzeniami `contact-status`) | `contacts.read` |
| `auto-away` (API 3) | `{ active, status }` – początek (`active: true`, `status` – stan nadany po bezczynności: `away` albo `xa`) i koniec automatycznego oddalenia (`active: false`, `status` – stan przywrócony); wzór `AutoAway/On`, `Off` | `status.read` |
| `xmpp-iq` (API 3) | `{ request, account, from, type, payload }` – zapytanie IQ do nas (`type`: `get`/`set`) z elementem w przestrzeni wtyczki; dostaje je tylko pierwsza (według identyfikatora) włączona wtyczka z tą przestrzenią. Odpowiada pierwsza funkcja, która zwróci coś innego niż `undefined`: element – wynik, `null` – pusty wynik, `false` albo wyjątek – błąd. Bez odpowiedzi w **5 s** – błąd `service-unavailable` | `xmpp` |
| `xmpp-extension` (API 3) | `{ account, from, stanza, payload }` – element z przestrzeni wtyczki w wiadomości (`stanza: "message"`) albo obecności (`"presence"`); do 4 elementów z jednej strofy, bez kopii z archiwum serwera | `xmpp` |
| `hook` (API 3) | `{ name, data, from }` – wiadomość innej wtyczki (`from` – jej identyfikator, wpisuje program); obsługuje ją `hejka.hook(name, fn)` – `fn(data, from)`, nie `hejka.on` | – (zaczep) |
| `news-fetch` (API 3) | `{ sources }` – użytkownik wybrał „Odśwież wpisy wtyczek” w menu widoku „Powiadomienia”; `sources` – włączone źródła tej wtyczki | `news` |
| `file-upload` (API 3, od 0.9.10) | `{ upload, account, jid, room, name, size, type }` – użytkownik wybrał formę doręczenia tej wtyczki dla pliku (`upload` – numer wysyłki, `room` – pokój, `type` – rodzaj pliku według treści i nazwy); niżej „Forma doręczenia plików” | `files.upload` |
| `file-upload-cancel` (API 3, od 0.9.10) | `{ upload }` – użytkownik przerwał wysyłkę w oknie „Transfery plików” | `files.upload` |
| `dialog-reply`, `view-event`, `view-closed` (API 3, od 0.9.20) | jak w wtyczkach sieci – „Okno wtyczki (API 3)” i „Widoki wtyczki”. Okno i widoki skryptu nie należą do żadnego konta | `ui.windows` |
| `attention` (API 3) | `{ account, jid }` – kontakt prosi o uwagę (XEP-0224); tylko prośby, które program przyjął: opcja „Pozwalaj innym na proszenie o moją uwagę” (Ustawienia → Rozmowa) włączona, kontakt z listy, najwyżej jedna na 10 s od kontaktu | `messages.read` |

Stany: `available` (Połączony), `chatty` (Wolny), `away` (Oddalony), `extended_away` (Nieobecny), `busy` (Zajęty),
`unavailable` (Rozłączony). `account` to numer konta w programie.

### Akcje

| Akcja | Argumenty | Uprawnienie | Uwagi |
|---|---|---|---|
| `send-message` | `to`, `body`, `account?` | `messages.send` | tylko rozmowa (nie pokój); bez `account` – pierwsze połączone konto; wiadomość widać w oknie rozmów i archiwum |
| `notify` | `text` (do 400 znaków), `title?` | `notify` | dymek z nazwą wtyczki (Android – powiadomienie systemu); gdy dymka nie będzie (wyłączone dymki, brak zgody na powiadomienia) albo program jest na ekranie telefonu – pasek komunikatu w oknie głównym (od programu 0.8.4) |
| `set-status` | `status?`, `description?`, `account?`, `to?` | `status.write` | bez `account` – wszystkie konta, jak menu stanów; z `account` (API 2) – tylko to konto, jak menu konta na pasku stanu; z `to` (API 2, wymaga `account`) – stan kierowany do jednego adresu (tylko konta Jabber; trwa do następnej zmiany stanu) |
| `insert-text` | `account`, `jid`, `text` (do 2000 znaków) | `chat.insert` | otwiera rozmowę i dopisuje tekst w polu; nie wysyła |
| `storage-get` | `key` | `storage` | klucz: litery, cyfry, `.`, `_`, `-`, do 64 znaków |
| `storage-set` | `key`, `value` (tekst do 16 KiB albo `null`) | `storage` | razem do 256 kluczy i 64 KiB; dane znikają z wtyczką |
| `log` | `text` (do 300 znaków) | – | |
| `contacts-list` (API 2) | `account?` | `contacts.read` | kontakty wszystkich kont albo jednego, do 5000 |
| `contact-get` (API 2) | `account`, `jid` | `contacts.read` | kontakt albo `null` |
| `contact-vcard` (API 2) | `account`, `jid` | `contacts.read` | wizytówka z serwera (pola jak w oknie wizytówki); do 15 s, najwyżej 64 zapytania naraz; tylko konta Jabber |
| `contact-tooltip` (API 2) | `account`, `jid`, `text` (do 200 znaków albo `null` – usuwa) | `contacts.read` | wiersz wtyczki w podpowiedzi kontaktu na liście (tylko tekst, z nazwą wtyczki); do 1000 dopisków na wtyczkę; znika z wtyczką |
| `contact-add` (API 2) | `account`, `jid`, `name?`, `group?` | `contacts.write` | dodanie na serwerze i prośba o autoryzację, jak „Dodaj kontakt” |
| `contact-remove` (API 2) | `account`, `jid` | `contacts.write` | usunięcie z listy na serwerze |
| `contact-block` (API 2) | `account`, `jid`, `block?` (domyślnie `true`) | `contacts.write` | zablokowanie / odblokowanie (XEP-0191; tylko konta Jabber) |
| `tabs-list` (API 2) | – | `tabs.read` | `[{ account, jid, room, name, unread }]` |
| `tab-open` (API 2) | `account`, `jid` | `tabs.write` | karta rozmowy z kontaktem bez wybierania jej (okno rozmów otwiera się w tle); pokój – tylko gdy jego karta już jest |
| `tab-focus` (API 2) | `account`, `jid` | `tabs.write` | jak `tab-open`, ale karta wybrana, a okno na wierzchu |
| `tab-close` (API 2) | `account`, `jid` | `tabs.write` | zamknięcie karty jak w oknie (z pokoju – wyjście) |
| `command-update` (API 2) | `command`, `label?` (do 64 znaków), `hidden?` | – | zmiana napisu albo ukrycie własnego polecenia z opisu; znika po ponownym uruchomieniu wtyczki |
| `play-sound` (API 2) | `sound`: `message_first`, `message_in`, `message_out`, `room_in`, `room_out`, `attention`, `contact_online`, `auth_request`, `notification`, `transfer`, `transfer_end` | `sound` | dźwięk zestawu wybranego przez użytkownika, wg ustawień dźwięków (wyciszenia, odstęp 2 s) |
| `http-get` (API 2) | `url` (`https://`, host z listy `http`), `max?` (bajty, domyślnie 64 KiB, najwięcej 256 KiB) | `http` | pobranie przez rdzeń (pośrednik z ustawień, weryfikacja certyfikatu, bez adresów lokalnych, przekierowanie = błąd, odpowiedź inna niż 2xx = błąd); wynik `{ url, type, body }` (tekst UTF-8) |
| `http-post` (API 2) | `url` jak w `http-get`, `body?` (tekst, do 12 KiB), `type?` (`typ/podtyp`, opcjonalnie `; charset=…`; domyślnie `text/plain; charset=utf-8`), `max?` jak w `http-get` | `http` | wysłanie treści żądaniem `POST` (wzór `URLPost`) – zasady jak w `http-get`; wynik `{ url, type, body }` |
| `http-request` (API 3, od 0.9.28) | `url` i `max?` jak w `http-get`, `method?` (`GET` – domyślnie – `POST`, `PUT`, `PATCH`, `DELETE`), `headers?` (obiekt, do 16: `Authorization`, `Accept`, `Accept-Language`, `Content-Language`, `Content-Type`, `If-Match`, `If-None-Match`, `User-Agent`, `Origin`, `Referer`, `Range` i `X-*` poza `X-Forwarded-*` i `X-Real-IP`; wartości bez znaków sterujących, do 4 KiB), `body?` (tekst, do 12 KiB; nie przy `GET`) | `http` | żądanie do usługi – adres i granice jak w `http-get`, ale odpowiedź **z każdym kodem**, także 3xx–5xx (ocenia wtyczka): `{ status, headers, body }`; `headers` – nazwy małymi literami: `content-type`, `location`, `etag`, `retry-after`, `last-modified`, `content-range`, `x-*`. Błąd akcji – tylko połączenie, limit czasu albo za duża odpowiedź. Wartości nagłówków (tokeny) nie trafiają do komunikatów ani dziennika. Starszy program: sprawdź `typeof hejka.http.request === "function"` |

| `accounts-list` (API 3) | – | `status.read` | konta programu (wyżej, „Konto”) |
| `attention-send` (API 3) | `account`, `jid` | `messages.send` | prośba o uwagę (XEP-0224) jak przycisk w oknie rozmowy: tylko kontakt (nie pokój), tylko konta Jabber, opcja „Pozwalaj innym na proszenie o moją uwagę” (Ustawienia → Rozmowa) włączona, najwyżej raz na 10 s do kontaktu; komunikat „Wysłano prośbę o uwagę.” w rozmowie (karta otwiera się w tle) |
| `chat-info` (API 3) | `account`, `jid` (kontakt, pokój albo „pokój/pseudonim”), `text` (do 500 znaków) | `chat.info` | wiersz informacji w otwartej karcie (wzór `AddLineInfo`): komunikat programu „Wtyczka „nazwa”: tekst”, zawsze jako tekst, bez archiwum; karty nie otwiera – bez karty błąd |
| `tab-badge` (API 3) | `account`, `jid`, `text?` (do 8 znaków) albo `icon?` (nazwa z `plugin.icons`); bez obu – usunięcie | `tabs.write` | znaczek wtyczki przy karcie okna rozmów (wzór `TabCaption`, `TabImage`), z nazwą wtyczki w podpowiedzi; zostaje dla rozmowy także po zamknięciu i ponownym otwarciu karty; do 200 znaczków na wtyczkę, znikają z jej zatrzymaniem |
| `contact-badge` (API 3) | `account`, `jid` (kontakt bez zasobu), `text?` (do 2 znaków) albo `icon?` (nazwa z `plugin.icons`); bez obu – usunięcie | `contacts.read` | znaczek wtyczki przy kontakcie na liście (wzór `BuddyFill`, `SetHTMLStatus` – bez HTML), za ikonami kontaktu, z nazwą wtyczki w podpowiedzi; także dla adresów spoza listy (pokaże się, gdy kontakt się pojawi); do 1000 znaczków na wtyczkę, znikają z jej zatrzymaniem |
| `open` (API 3) | `window`: `settings` (strona tej wtyczki w oknie „Dodatki” – jej ustawienia), `archive` (`account`, `jid` – historia rozmowy z kontaktem albo pokojem), `vcard` (`account`, `jid`), `add-contact` (`jid` – wpisany adres, `account?`; użytkownik zatwierdza okno sam), `chat` (`account`, `jid` – rozmowa na wierzchu, jak dwuklik na liście) | – (`chat` – `tabs.write`) | okno programu ze stałej listy (wzór `RunAction`, `AddForm`); innych okien wtyczka nie otworzy, dane z okien do niej nie wracają |
| `open-url` (API 3) | `url` – tylko `https://`, do 2048 znaków, bez odstępów | – | strona w przeglądarce systemu (na Androidzie – przeglądarka telefonu; wzór `OpenURL`) – **tylko w ciągu 5 s po kliknięciu polecenia tej wtyczki** i raz na kliknięcie; inaczej błąd (wtyczka nie otworzy strony sama z siebie) |
| `location-get` (API 3, od 0.9.25) | – (sekcja `location` w `addon.json`) | `{ lat, lon }` albo `null` – odmowa | położenie użytkownika za jego zgodą, przybliżone do ok. 1 km; **tylko w ciągu 5 s po działaniu użytkownika** (polecenie, okno, widok) – to samo działanie nie otworzy już strony. Opis: „Położenie użytkownika” |
| `now-playing` (API 3) | `artist?`, `title?`, `source?` (tekst, do 128 znaków), `length?` (sekundy, 0–65535), `uri?` (`http(s)://`, do 500 znaków); bez wykonawcy i tytułu – koniec słuchania | `tune` | słuchany utwór (wzór `CurrentSong`): program publikuje go (XEP-0118, PEP) na połączonych kontach Jabber, **tylko gdy użytkownik włączył „Pokazuj kontaktom słuchany utwór”** (Ustawienia → Bezpieczeństwo; domyślnie wyłączone), najwyżej raz na 10 s – częstsza zmiana zastępuje czekającą. Wynik: `true`, gdy utwór trafi do kontaktów. Wyłączenie opcji albo wtyczki wysyła pusty utwór |
| `xmpp-iq` (API 3) | `account`, `to` (adres, serwer albo usługa, z zasobem albo bez), `type`: `get`/`set`, `payload` – element | `xmpp` | zapytanie IQ (wzór `SendXML`); wynik `{ payload }` (element albo `null`), błąd XMPP – błąd akcji „błąd XMPP: warunek” (np. `service-unavailable`); bez odpowiedzi w 15 s – błąd. Najwyżej 16 zapytań jednej wtyczki naraz; tylko konta Jabber |
| `xmpp-message` (API 3) | `account`, `to`, `payload`, `body?` (treść jak z okna), `type?`: `chat` (domyślnie) albo `normal` | `xmpp` | wiadomość z elementem rozszerzenia; bez treści okno rozmów jej nie pokazuje |
| `xmpp-iq-reply` (API 3) | `request`, `payload?` albo `error: true` | `xmpp` | odpowiedź na zdarzenie `xmpp-iq` – woła ją sam `hejka.on("xmpp-iq", …)` |
| `hook-register` (API 3) | `name` – litery i cyfry ASCII, `.`, `_`, `-`, `/`, 1–64 znaki | – | zaczep na wiadomości o tej nazwie (wzór `HookEvent`); woła je `hejka.hook` przy pierwszej funkcji dla nazwy. Do 64 zaczepów na wtyczkę; znikają z zatrzymaniem wtyczki |
| `hook-send` (API 3) | `name`, `data` – dowolny JSON (do 16 KiB) | – | rozgłoszenie do wtyczek zaczepionych na `name` (wzór `SendHook`) w kolejności rejestracji, bez nadawcy i bez odpowiedzi (odpowiedź – osobna wiadomość). Wynik – liczba odbiorców. **Dane dostaje każda wtyczka, która zaczepi się na nazwę** – nie wysyłaj nimi sekretów; nazwy poprzedzaj identyfikatorem wtyczki albo projektu (`moja-wtyczka/…`). Wtyczki protokołowe (WASM) API 3 – te same akcje i zdarzenie `hook` (do każdej połączonej sesji konta tej wtyczki) |
| `news-source` (API 3) | `source` – małe litery, cyfry, `-`, `_` (do 32), `name` (do 64 znaków), `icon?` – nazwa z `plugin.icons` | `news` | źródło powiadomień (wzór `NewsSource/Add`) – zgłaszane przy każdym uruchomieniu; do 8 na wtyczkę. Menedżer wtyczek pokazuje źródła z polem „włączone” – wyłączone nie dodaje wpisów, a jego wpisy znikają |
| `news-item` (API 3) | `source`, `title` (do 200 znaków), `text?`, `time?` (sekundy od 1970 r.; przyszły – „teraz”, starszy niż 30 dni – pominięty), `url?` (`https://`, do 500 znaków) | `news` | wpis w widoku „Powiadomienia” i jego liczniku (wzór `NewsSource/Item`): nazwa i ikona źródła, „tytuł – opis”, klik otwiera `url` w przeglądarce. Ten sam wpis (źródło, tytuł, adres) drugi raz – bez zmian, wynik to jego numer (odświeżenie nie robi z przeczytanego nowego); źródło wyłączone albo „Wpisy wtyczek” wyłączone w Ustawienia → Powiadomienia – `null`. Do 200 wpisów na źródło i 1000 wszystkich (najstarsze wypadają), wpisy żyją 30 dni; usunięcie wtyczki usuwa jej wpisy |
| `file-upload-send` (API 3, od 0.9.10) | `upload`, `url` (`https://`, host z listy `http`), `method?` (`POST` – domyślnie – albo `PUT`), `field?` (nazwa pola pliku, domyślnie `file`), `form?` (do 16 pól tekstowych `{ nazwa: wartość }` przed plikiem), `headers?` (do 8: `Authorization`, `Accept`, `Accept-Language`, `X-*`), `max?` (jak w `http-get`) | `files.upload` | program wysyła plik formularzem `multipart/form-data` (porcjami, z postępem w oknie transferów; plik do 100 MiB) – **treść pliku nie trafia do wtyczki**. Wynik – odpowiedź serwera `{ status, type, body }` z każdym kodem (ocenia wtyczka); błąd połączenia albo przerwanie – błąd akcji i koniec wysyłki. Raz na wysyłkę, do 60 s po `file-upload` |
| `file-upload-done` (API 3, od 0.9.10) | `upload`, `url` (`https://`, do 2048 znaków), `text?` (do 500 znaków) | `files.upload` | koniec wysyłki: program wysyła rozmówcy (rozmowa albo pokój) wiadomość „`text`” + odnośnik w drugim wierszu, bez `text` – „nazwa, rozmiar: odnośnik”, jak wiadomość z okna (wiersz w rozmowie, archiwum). Tylko po udanym `file-upload-send`, do 60 s |
| `file-upload-error` (API 3, od 0.9.10) | `upload`, `text` (do 300 znaków) | `files.upload` | wysyłka nieudana – komunikat „nazwa wtyczki: powód” i „Ponów” w oknie rozmowy |
| `dialog`, `dialog-close`, `view-open`, `view-patch`, `view-close` (API 3, od 0.9.20) | jak w wtyczkach sieci – „Okno wtyczki (API 3)” i „Widoki wtyczki” | `ui.windows` | okno z pytaniem (jedno naraz) i do 4 widoków; akcja do 4 MiB. Zatrzymanie, wyłączenie albo ponowny start wtyczki zamyka jej okna |
| `filter-register` (API 2) | `phase`: `send`, `display` albo (API 3) `status` | `messages.filter` (`status` – `status.write`) | zgłoszenie filtra etapu (woła je `hejka.filter` przy pierwszym filtrze etapu); ważne do zatrzymania wtyczki |

Akcje są ograniczone do 20 naraz i 5 na sekundę – częstsze kończą się błędem „Za dużo akcji naraz”. Akcja ponad
16 KiB jest odrzucana.

### Elementy XML rozszerzeń (API 3)

Wtyczka nie pisze surowego XML. Element to JSON: `{ "name": "ruch", "ns": "urn:przyklad:gra:1",
"attrs": { "pole": "e4" }, "children": ["tekst", { "name": "czas", "children": ["12"] }] }` – `ns` wymagane
w elemencie głównym (z `xmpp.namespaces`), w dzieciach pominięte znaczy „jak rodzic” (dziecko może mieć inną
przestrzeń, np. `jabber:x:data`). Nazwy elementów i atrybutów – litera albo `_`, potem litery, cyfry, `-`, `_`,
`.` (do 64, bez `:` i bez `xml…`); tekst bez znaków sterujących; do 16 poziomów, 512 elementów i tekstów,
16 KiB. Identyfikatora, nadawcy ani typu strofy wtyczka nie podaje – strofę buduje program (`hejka-xmpp`),
konsola XML pokazuje ją jak każdą inną. Element z sieci przychodzi w tej samej postaci (`ns` w dzieciach – tylko
inna niż rodzica; atrybuty z przestrzenią, np. `xml:lang`, pominięte); za duży albo za głęboki nie dociera.

### Filtry wiadomości (API 2)

Wzór: `PreSendMsg` i `AddLine` z SDK programu-wzoru. Wtyczka z uprawnieniem `messages.filter` rejestruje funkcję:

```js
hejka.filter("send", (m) => …)     // wiadomość pisana w oknie rozmów, przed wysłaniem
hejka.filter("display", (m) => …)  // wiadomość przychodząca, przed pokazaniem
```

`m` – `{ account, jid, room, body }` (dla `display` w pokoju także `nick`). Funkcja (może być `async`) zwraca:

- tekst – nowa treść (sprawdzana jak wpisana w oknie: bez znaków sterujących; pusta albo za długa – bez zmian);
- `false` – tylko w `send`: wiadomość nie zostaje wysłana, tekst zostaje w polu pisania, okno pokazuje
  „Wtyczka „…” zatrzymała wysłanie wiadomości”;
- cokolwiek innego – bez zmian.

Zasady:

- Kilka wtyczek z filtrem – po kolei (według identyfikatora), każda dostaje treść po poprzedniej; kilka filtrów
  jednej wtyczki – w kolejności rejestracji. Wyjątek w filtrze – zgłoszony w menedżerze, treść bez zmian.
- Program czeka na każdą wtyczkę najwyżej **0,5 s**; spóźniona odpowiedź znaczy „bez zmian”. Trzy spóźnienia
  z rzędu wyłączają filtry wtyczki do jej ponownego uruchomienia (komunikat w programie i menedżerze).
- `send` – tylko wiadomości pisane w oknie rozmów (rozmowa i pokój); wiadomości wysyłane przez wtyczki
  (`send-message`) i automatyczne odpowiedzi programu nie przechodzą przez filtry.
- `status` (API 3, uprawnienie `status.write`; wzór `PreSetNote`) – opis stanu ustawiany przez użytkownika
  (menu stanów, „Zmień opis”, menu konta, ikona w zasobniku), przed wysłaniem. `m` – `{ account, status, body }`
  (`account` – `null` dla wszystkich kont). Pusty tekst wolno (stan bez opisu), za długi – opis bez zmian;
  zatrzymać zmiany stanu się nie da. Stan ustawiany przez wtyczki (`set-status`) i automatyczne oddalenie nie
  przechodzi przez filtry. Zapamiętane opisy dostają opis po filtrach.
- `display` – wiadomości przychodzące na bieżąco (rozmowa i pokój), bez historii z serwera i komunikatów programu.
  Zmieniona treść trafia do okna, powiadomień i zdarzeń wtyczek (`message-in`, `room-message-in`); **archiwum
  zapisuje oryginał**, więc historia wczytana z archiwum pokazuje treść bez zmian.

### Forma doręczenia plików (API 3, od programu 0.9.10)

Wtyczka nie ma dostępu do plików, ale może dodać **własną formę doręczenia** – np. usługę wymiany plików, gdy
serwer konta nie ma wysyłania (HTTP File Upload) albo rozmówca jest w innej sieci. Opis wtyczki ma pole
`upload` i uprawnienie `files.upload` (oraz `http` z hostami usługi):

```json
"permissions": ["files.upload", "http"],
"http": ["*.gofile.io"],
"upload": { "label": "Gofile", "description": "Plik na gofile.io – rozmówca dostaje odnośnik do pobrania" }
```

Przebieg:

1. Użytkownik wysyła plik jak zwykle (przycisk w oknie rozmowy, schowek, przeciągnięcie). Gdy jakaś włączona
   wtyczka ma formę doręczenia, program zawsze otwiera okno „Forma doręczenia” (także dla zwykłych plików) –
   formy wtyczek są tam za formami programu (Obrazek, Plik, URL, Bezpośrednio), na telefonie – na liście form.
   Działają dla każdego konta (Jabber i sieci wtyczek), w rozmowie i w pokoju.
2. Wybór formy: plik pojawia się w oknie „Transfery plików” (Negocjacja), a wtyczka dostaje `file-upload`.
3. Wtyczka w ciągu **60 s** woła `file-upload-send` z adresem usługi, nazwą pola pliku i polami formularza.
   Program wysyła plik (`multipart/form-data`, tylko `https://` na host z `plugin.http`, bez przekierowań,
   pośrednik z ustawień sieci) i oddaje odpowiedź serwera. Przerwanie w oknie transferów kończy żądanie błędem.
4. Wtyczka czyta odnośnik z odpowiedzi i w ciągu **60 s** woła `file-upload-done` (rozmówca dostaje wiadomość
   z odnośnikiem) albo `file-upload-error` (komunikat i „Ponów”). Bez odpowiedzi w czasie – wysyłka nieudana
   („wtyczka nie odpowiedziała na czas”).

```js
hejka.on("file-upload", async (f) => {
  try {
    const r = await hejka.upload.send(f.upload, "https://upload.gofile.io/uploadfile", { field: "file" });
    const j = JSON.parse(r.body);
    if (j.status !== "ok") throw new Error(j.status);
    await hejka.upload.done(f.upload, j.data.downloadPage, `Plik ${f.name} do pobrania:`);
  } catch (e) {
    await hejka.upload.error(f.upload, String(e.message || e)).catch(() => {});
  }
});
```

Zasady: najwyżej 16 wysyłek formą wtyczek naraz; wtyczka obsługuje tylko własne wysyłki (`upload` z jej
zdarzenia); `file-upload-send` raz na wysyłkę; nagłówki `Content-Type`, `Content-Length`, `Host`, ciasteczka
i podobne ustawia program. Wtyczka wyłączona albo z odebranym uprawnieniem nie ma formy w oknie, a jej trwające
wysyłki kończą się po czasie. Rozpoznanie programu: `app.version` w `start` (0.9.10 i nowsze).

## Protokół wiadomości (API 1–3)

Obiekt `hejka` to cienka warstwa nad wiadomościami Workera; ten sam protokół obsłuży w przyszłości wykonawca WASM.
Każda wiadomość ma pole `api` (program wysyła `3`, przyjmuje `1`–`3`) – inna wersja jest odrzucana.

- Program → wtyczka: `{api, type: "start", plugin, settings, context}`, `{api, type: "event", name, data}`,
  `{api, type: "ping", n}`, `{api, type: "result", id, ok, value | error}`, `{api, type: "filter", request,
  phase, data}` (API 2).
- Wtyczka → program: `{api, type: "loaded"}` (dopisuje program po skrypcie wtyczki), `{api, type: "pong", n}`, `{api, type: "action", id, name, args}`,
  `{api, type: "error", text}`, `{api, type: "filter-result", request, body, cancel}` (API 2).

Pierwsza odpowiedź na `ping` po `loaded` oznacza, że skrypt się wykonał (wtyczka „działa”); `pong` bez `loaded`
albo błąd przed `loaded` – skrypt przerwany, wtyczka zatrzymana ze stanem „błąd przy starcie”; brak odpowiedzi
przez 10 s po starcie albo 8 s później – wtyczka zawieszona.

## Cykl życia

1. Instalacja paczki (instalator pokazuje uprawnienia; „Włącz wtyczkę po instalacji”).
2. Start programu albo włączenie wtyczki: nowy Worker, wykonanie skryptu (rejestracja `hejka.on`), zdarzenie
   `start`.
3. Zdarzenia i akcje. Zmiana ustawień w menedżerze – zdarzenie `settings` (bez ponownego uruchomienia).
4. Wyłączenie, usunięcie, zmiana uprawnień albo nowa wersja – Worker jest zatrzymywany (i uruchamiany od nowa, gdy
   wtyczka nadal jest włączona). Stan w pamięci wtyczki ginie – trwałe dane trzymaj w `storage`.

## Wtyczki protokołowe (WASM)

Wtyczka protokołowa dodaje do Hejki **inną sieć** (np. GG – dodatek „Sieć GG” z osobnego repozytorium
`Hejka-GG`; IRC – dodatek „Sieć IRC” z repozytorium `Hejka-IRC` – przykład sieci bez listy kontaktów na serwerze,
z kanałami jako konferencjami). Do napisania wtyczki nie jest potrzebny kod programu – tylko ten opis i cel
`wasm32-unknown-unknown`. Najmniejszy szkielet – `examples/hello-plugin`; najmniejszy działający przykład – wtyczka
„Przekaźnik” (`examples/przekaznik`, Rust): przekazuje
zdarzenia programu do serwera wierszami JSON, a wiersze serwera – programowi jako akcje (na niej testuje się
host). To moduł WebAssembly (`.wasm`) uruchamiany w rdzeniu przez interpreter `wasmi` – na Linuxie, Windowsie
i Androidzie tak samo. Konto tej sieci użytkownik dodaje w oknie „Nowe konto” (wybór „Sieć”) albo w Ustawienia →
Konta; dla każdego połączonego konta rdzeń uruchamia osobną instancję modułu. Kontakty, rozmowy, archiwum
i powiadomienia działają jak dla kont Jabber.

**Wersje:** wtyczka podaje `"api": 1`, `2` albo `3`; program rozmawia z modułem w tej wersji (`api` w każdej
wiadomości). API 1 – połączenie, cała lista kontaktów, stany, wiadomości i pisanie (moduły API 1 działają bez
zmian). API 2 dodaje edycję listy z okien programu, prośby o dodanie, blokowanie, stan „Niewidoczny”,
wiadomości wysłane z innego programu na tym samym koncie i zaległe (z czasem), awatary (ze skrótem albo z wersją),
katalog osób w oknie wyszukiwania, polecenia i ustawienia wtyczki, powiadomienia, dane wtyczki i pobieranie przez
HTTPS (z hostów oznaczonych `plain` – także HTTP). API 3 dodaje okna dialogowe wtyczki (`dialog`, niżej),
potwierdzenia doręczenia i przeczytania (`message-ack`), błąd wiadomości, prośbę o uwagę, wizytówki, limity
sieci, konferencje, obrazki i pliki (`protocol.features`), a od programu 0.8.3 – żądania HTTP do usług sieci
(`http-request`: metoda, nagłówki z tokenem, formularz albo plik, kod odpowiedzi).
Bez API 2 zmiany listy z okien programu kończą się
komunikatem „ta funkcja nie jest jeszcze dostępna”.

### Opis w `addon.json`

```json
"plugin": {
  "api": 2,
  "module": "gg.wasm",
  "permissions": ["network", "storage", "http"],
  "http": [{ "host": "avatars.gg.pl", "plain": true }],
  "commands": [{ "id": "ustawienia", "label": "Opcje sieci GG…", "place": "program" }],
  "settings": [{ "id": "friends", "label": "Stan widoczny tylko dla znajomych", "type": "bool" }],
  "protocol": {
    "name": "GG",
    "domain": "gg",
    "login": { "label": "Numer GG", "digits": true, "max": 10 },
    "invisible": true,
    "directory": true,
    "icons": { "available": "icons/available.svg", "unavailable": "icons/unavailable.svg" },
    "links": { "register": "https://login.gg.pl/register/", "password": "https://login.gg.pl/przypomnij-haslo-gg/" },
    "network": [
      { "host": "appmsg.gadu-gadu.pl", "port": 80, "plain": true },
      { "host": "*.gadu-gadu.pl", "port": 443 }
    ]
  }
}
```

- `module` zamiast `script` (jedno z dwóch); plik binarny WebAssembly do 16 MiB (do programu 0.9.30 – 8 MiB).
- `protocol.name` – nazwa sieci w oknach; `domain` – część identyfikatora konta i kontaktów (`login@domain`,
  jedna etykieta DNS bez kropek, do 32 znaków); `login` – etykieta pola, `digits` (tylko cyfry, zera na początku
  pomijane), `max` – najdłuższy login; od 0.9.2 `email: true` – login jak e-mail albo numer telefonu (litery,
  cyfry, `. _ - +` i jedno `@`): w identyfikatorze konta program zapisuje `@` jako `\40` (XEP-0106), wtyczce
  w `connect` i w oknach podaje zwykły login.
- `protocol.network` – jedyne adresy, z którymi wtyczka może się łączyć (do 16): nazwa DNS (bez adresów IP),
  dokładna albo `*.domena` (co najmniej dwie etykiety po `*.`), port, `plain: true` – połączenie bez TLS. Lista
  wymaga uprawnienia `network` i odwrotnie; instalator i menedżer ją pokazują. Odebrane uprawnienie = brak sieci.
- `protocol.icons` – własne ikony stanów sieci (stan → plik w paczce): `available`, `chatty`, `away`,
  `extended_away`, `busy`, `invisible`, `unavailable`, `connecting`. PNG albo SVG do 64 KiB; SVG bez skryptów,
  `foreignObject`, encji i odwołań do innych plików (`href` tylko `#id`). Program pokazuje je przy kontaktach
  sieci (adresy `…@domena`), w kartach okna rozmów i na pasku stanu przy koncie tej sieci; stan bez ikony –
  ikona stanu ze skórki.
- `protocol.links` – strony sieci: `register` (rejestracja – okno „Rejestracja w sieci …” i odnośnik w oknie
  nowego konta), `password` (przypomnienie hasła), `account` (konto na stronie sieci – menu ikony sieci na pasku
  stanu i edycja konta). Tylko `https://` z nazwą domeny, do 300 znaków. Okno prosi rdzeń o rodzaj strony,
  a adres bierze rdzeń z opisu – innego adresu przez to nie otworzy.
- `protocol.invisible` (API 2) – sieć ma stan „Niewidoczny”: program dodaje go do menu stanów konta tej sieci
  (ikona sieci na pasku stanu). Stan dotyczy jednego konta – menu stanów wszystkich kont go nie ma, a autostan
  (Oddalony po bezczynności) nie zmienia konta ze stanem wybranym osobno.
- `protocol.directory` (API 2) – sieć ma katalog osób: okno „Wyszukiwanie kontaktów” pokazuje dla kont tej sieci
  jedną usługę (adres – domena sieci) z formularzem rdzenia (identyfikator z etykietą `login.label`, imię,
  nazwisko, pseudonim, miejscowość, rok urodzenia albo przedział, płeć, tylko dostępni). Formularz sprawdza rdzeń
  (co najmniej jedno pole, do 64 znaków, rok `1980` albo `1980 1985`) i wysyła zdarzenie `directory-search`;
  wyniki (`directory-result`) trafiają do tabeli okna z „Dodaj kontakt”.
- `protocol.limits` (API 3) – limity sieci w znakach: `message` (1–65536) – dłuższej wiadomości program nie
  wysyła (komunikat w oknie rozmowy, tekst zostaje w polu pisania), `description` (1–1024) – dłuższy opis stanu
  program przycina przed `set-status`.
- `http` (od programu 0.9.21; na najwyższym poziomie `addon.json`, obok `plugin`, tylko wtyczka protokołowa API 3):
  `{"max_response": 8388608}` – największa odpowiedź `http-request`, o jaką wtyczka może poprosić w `max` (1 bajt –
  16 MiB; bez tej części 1 MiB). Program zwiększa wtedy pamięć modułu, a w `start` podaje przyjętą wartość jako
  `host.http_max`. Naraz działają dwa żądania z `max` ponad 1 MiB. Starszy program pomija tę część i nie podaje
  `host.http_max` – wtyczka prosi wtedy o najwyżej 1 MiB;
- `voice` (od programu 0.9.22; na najwyższym poziomie `addon.json`, obok `plugin`, tylko sieć z funkcją `files`) –
  nagrania głosowe, które przyjmuje sieć: `formats` – od najlepszego, 1–4 bez powtórzeń: `mp4-flat` (AAC w zwykłym MP4
  z długością w nagłówku; program przerabia nagranie zapisane w kawałkach), `mp4` (tak, jak nagrał system), `ogg-opus`,
  `webm-opus`; opcjonalnie `max_seconds` (1–600, dłuższe nagranie program kończy sam) i `max_bytes` (jak
  `send_limits.file`). Program bierze pierwszy format pasujący do tego, co nagrał system – `mp4-flat` jest jedyną
  przeróbką, więc podaj też formaty innych systemów (Linux nagrywa Opus). Gdy żaden nie pasuje, użytkownik dostaje
  komunikat. Bez `voice` nagranie idzie bez zmian (do 0.9.21 program zawsze robił `mp4-flat`). Przykład:
  `"voice": { "formats": ["mp4-flat", "ogg-opus"], "max_seconds": 300 }`.
- `impexp` (od programu 0.9.22; na najwyższym poziomie `addon.json`, tylko wtyczka protokołowa API 3) – lista kontaktów
  w formacie sieci w oknie „Import / Eksport kontaktów”: `import` i `export` – identyfikatory poleceń z `plugin.commands`
  miejsca `settings` (oba nieobowiązkowe). Po wyborze konta tej sieci okno dodaje pozycje, a wtyczka dostaje zwykłe
  zdarzenie `command` w sesji tego konta; plik wybiera i zapisuje akcjami `open-file` i `save-file`. W starszym programie
  te same polecenia są na stronie dodatku. Przykład: `"impexp": { "import": "import-file", "export": "export-file" }`.
- `location` (od programu 0.9.25; część na najwyższym poziomie `addon.json`, obok `plugin`, wtyczka JS i sieci, API 3) –
  zgoda na pytanie o położenie: `"location": { "reason": "Osoby w pobliżu" }`. `reason` (do 160 znaków) pokazuje
  instalator i okno zgody. Bez tej części `location-get` jest odrzucane. Starszy program ją pomija.
- `send_limits` (od programu 0.9.12; część na najwyższym poziomie `addon.json`, obok `plugin`, tylko wtyczka
  protokołowa API 3) – limity wysyłki w bajtach: `image` (16384–1048576) – obrazek większy program zmniejsza przed
  `send-image`/`send-images` (JPEG z rozszerzeniem `.jpg`), `file` (1024–104857600) – większego pliku program nie
  wysyła formą „Plik”. Bez nich – limity programu (1 MiB, 100 MiB). Starszy program tę część pomija, więc dodatek
  z `send_limits` działa też z nim. Przykład: `"send_limits": { "image": 1048576, "file": 104857600 }`.
- `protocol.features` (API 3) – funkcje sieci, które program ma proponować dla jej kont: `rooms` –
  konferencje (niżej, „Konferencje”), `images` – obrazki w wiadomościach (niżej, „Obrazki”), `files` –
  przesyłanie plików (niżej, „Pliki”), `vcard` – wizytówki (`vcard-get`, zapis własnej `vcard-set`), `avatar` –
  zapis własnego awatara (`avatar-set`, od 0.8.3), `typing` –
  powiadomienia o pisaniu (`chat-state`), `blocking` – blokowanie kontaktów (`block`, `blocklist-get`),
  `invite` (od 0.8.5) – zaproszenie rozmówcy spoza listy: plakietka w oknie rozmowy ma wtedy „Dodaj i zaproś”
  i daje wtyczce zdarzenie `contact-invite` zamiast okna „Dodaj kontakt”; menu kontaktu z listy ma „Zaproś do
  znajomych” (to samo zdarzenie – potwierdzenie pokazuje wtyczka), a okno „Dodaj kontakt” – pole „Wyślij
  zaproszenie” (`contact-add` z `invite: true`), `room-list` (od 0.9.3, wymaga `rooms`) – lista pokoi sieci
  w widoku „Czaty” (niżej, „Lista pokoi”). Od programu 0.9.4: `corrections`, `retraction`, `reactions`,
  `replies` – poprawki, wycofania, reakcje i odpowiedzi w rozmowach, `history` – zaległe wiadomości z serwera
  sieci do archiwum, a od 0.9.6 także starsze przy przewijaniu w górę, `store` – magazyn konta, `calls` – rozmowy głosowe i wideo (niżej, „Od programu 0.9.4”). Od
  programu 0.9.5: `channels` (wymaga `room-list`) – drzewo kanałów w oknie rozmowy (niżej, „Drzewo kanałów”). Od
  programu 0.9.6: `subject` (wymaga `rooms`) – „Zmień temat…” w menu konferencji (zdarzenie `room-subject`). Od
  programu 0.9.8: `formatting` – style w wiadomościach (niżej, „Od programu 0.9.8”). Od programu 0.9.10:
  `image-album` (wymaga `images`) – kilka obrazków wysłanych naraz idzie jednym zdarzeniem `send-images`
  (niżej, „Obrazki”). Bez funkcji
  na liście program jej nie proponuje (menu kontaktu – szare), a sesja odrzuca jej akcje. `typing` i `blocking`
  wtyczki API 1–2 mają bez wpisu; w API 3 trzeba je podać.
- `protocol.suggest` (API 3, od 0.9.8) – znaki podpowiedzi w polu pisania (`@`, `/`, `:`, `#`): wpisany po nim
  fragment trafia do wtyczki (zdarzenie `suggest`, niżej, „Od programu 0.9.8”).
- `protocol.uri` (API 3) – schemat adresów sieci (2–32 znaki: małe litery, cyfry, `+ - .`; nie `xmpp`, `http`
  i inne zarezerwowane), np. `gg`: odnośnik `gg:12345` w rozmowie otwiera rozmowę na pierwszym połączonym koncie
  tej sieci, `gg:12345?add` – okno dodawania kontaktu; login sprawdza program regułami `login`. „Powiązania”
  w ustawieniach rejestrują w systemie (Windows, Linux) także schematy sieci; Android – nie (schemat jest w stałej
  konfiguracji pakietu).
- `protocol.states` (API 3; od programu 0.8.1) – stany, które sieć ma: `available`, `chatty`, `away`,
  `extended_away`, `busy`, `invisible` (ten tylko z `protocol.invisible`), lista musi mieć `available`. Menu
  stanów konta tej sieci (ikona sieci na pasku stanu, arkusz menu na telefonie) pokazuje tylko je
  i „Rozłączony”; bez listy – wszystkie stany programu. Stan spoza listy (np. „Nieobecny” z menu wszystkich kont
  albo autostanu) wtyczka dostaje jak dotąd i sama zamienia na najbliższy stan sieci.
- `protocol.menu` (API 3; od programu 0.8.1) – do 4 identyfikatorów pól ustawień typu `bool` tej wtyczki:
  program pokazuje je w menu ikony sieci jako pozycje zaznaczane (etykieta pola) – zmiana zapisuje ustawienie
  i wysyła wtyczce zdarzenie `settings`, jak okno ustawień. Wzór: „Tylko dla znajomych” w menu stanów GG.
- `protocol.copy` (API 3) – `address` (domyślnie) albo `login`: co kopiuje „Kopiuj → Identyfikator” w menu
  kontaktu (pozycja ma etykietę `login.label`) – adres `login@domena` albo sam login.
- `plugin.headers` (API 3, od programu 0.9.4) – do 8 nazw nagłówków żądań ponad listę programu (np.
  `Authentication` usługi sieci), dozwolonych w `http-request` i `ws-open`; bez zastrzeżonych (`Host`,
  `Cookie`, `Connection`, `Upgrade`, `Sec-*`, `Proxy-*`, `X-Forwarded-*`, `Forwarded`, `Via` i podobnych).
  Instalator pokazuje je przy hostach HTTP.
- `protocol.lan` (API 3, od programu 0.9.2) – do 4 portów (1024–65535) sieci lokalnej dla sieci bez serwera
  (np. EmLan – czat w sieci domowej): wtyczka może na nich otworzyć gniazdo UDP z rozgłaszaniem (`udp-bind`,
  `udp-send`, zdarzenie `udp-data`), nasłuchiwać połączeń TCP (`tcp-listen`, zdarzenie `socket-accepted`) i łączyć
  się `socket-open` bez szyfrowania z adresem IPv4 w sieci lokalnej (`tls: false`, z pominięciem pośrednika
  z ustawień sieci). Dozwolone adresy: prywatne (10/8, 172.16/12, 192.168/16), łącza lokalnego (169.254/16)
  i ten komputer (127/8), w `udp-send` także rozgłoszeniowy `255.255.255.255`; pakiety i połączenia z innych
  adresów program pomija. Wymaga uprawnienia `network` (wtedy `protocol.network` może być pusta); instalator
  i menedżer pokazują porty („sieć lokalna (UDP i TCP bez szyfrowania)”). Android: odbiór rozgłoszeń bywa
  wyłączony przy uśpionym ekranie (oszczędzanie energii Wi-Fi).
- Uprawnienia: API 1 – tylko `network`; API 2 – także `notify`, `storage` i `http` (z listą `plugin.http`, jak
  dla wtyczek JS, także z wpisami `plain`); API 3 – także `news` (od 0.9.3). Polecenia (`commands`) – od API 2; pola ustawień (`settings`) – każda wersja.

### ABI modułu

Moduł eksportuje `memory`, `hejka_alloc(len: i32) -> i32` (bufor na wiadomość od programu) i
`hejka_message(ptr: i32, len: i32)` (wiadomość gotowa w buforze). Jedyny import: `hejka.send(ptr: i32, len: i32)`
– wysłanie wiadomości do programu (wolno wołać wiele razy w trakcie `hejka_message`). Wiadomości to JSON w UTF-8
w tej samej postaci co dla wtyczek JS: program → wtyczka `{api, type: "start" | "event", …}`, wtyczka →
program `{api, type: "action", name, args}` (`api` – wersja z opisu; moduł API 2 może wysyłać akcje także jako
`api: 1`). Wtyczka działa tylko w odpowiedzi na wiadomość – czekanie (na dane, na czas, na odpowiedź HTTP)
to akcje i późniejsze zdarzenia.

Limity na jedno zdarzenie: paliwo `wasmi` – 5 mld jednostek, ok. 1,5 s pracy (pętla bez końca = przerwanie),
pamięć do 64 MiB, do 16 384 akcji (stany całej listy kontaktów naraz), do 6 MiB na wiadomość (od programu 0.8.3; wcześniej 2 MiB); do 4 gniazd
(zwykłych i WebSocket razem), 16 zegarów i 8 żądań HTTP naraz na konto. Przekroczenie, pułapka WebAssembly albo zły JSON – koniec sesji konta
z komunikatem i stan „błąd” w menedżerze. Zła akcja (pole, wartość, brak uprawnienia) nie kończy sesji – trafia
do dziennika programu. Od programu 0.8.4 odrzucone `http-get`, `http-post` i `http-request` dostają od razu
`http-response` z `ok: false` i powodem w `error` (wtyczka nie czeka bez końca), a odrzucone `dialog`, `open`,
`open-url`, `save-file` i `open-file` – także komunikat programu dla użytkownika (kliknął polecenie i powinien
wiedzieć, czemu nic się nie otworzyło).

### Zdarzenia (program → wtyczka)

| Nazwa | API | Dane | Kiedy |
|---|---|---|---|
| `start` (typ `start`) | 1 | `plugin {id, name, version}`, `settings`, `host {api, version, utc_offset}` (najnowsza wersja API i od 0.8.3 wersja programu – wtyczka może sprawdzić, czy program zna nowszą akcję, np. `http-request`; od 0.9.24 `media` – akcje, w których program czyta odnośniki do plików, i `message_media` – czy w `message` także bez treści i z `sent`, niżej „Pliki”; od 0.9.3 `utc_offset` – strefa czasowa systemu w minutach od UTC, do daty i godziny z sieci; od 0.9.24 `styles` – rodzaje zakresów formatowania ponad pierwszy zestaw) | uruchomienie instancji |
| `connect` | 1 | `login`, `password`, `status`, `description`, `server` (`{host, port}` albo `null` – domyślny sieci) | połączenie konta |
| `set-status` | 1 | `status` (`available`, `chatty`, `away`, `extended_away`, `busy`; API 2 także `invisible`), `description` | zmiana własnego stanu |
| `send-message` | 1 | `to` (login kontaktu), `body` (tekst); API 3 także `id` (identyfikator wiadomości – do `message-ack` i `message-error`; litery, cyfry, `-`, `_`, `.`, do 64 znaków; może nie być, np. przy wiadomości do grupy) | wiadomość z okna rozmowy |
| `chat-state` | 1 | `to`, `state` (`composing`, `paused`) | stan pisania |
| `disconnect` | 1 | – | rozłączenie konta (potem instancja jest zamykana) |
| `news-read` | 3 | `source`, `key` | od 0.9.14: wpis „Powiadomień” z `key` (akcja `news-item`) przeczytany w programie; konto rozłączone – zdarzenie nie przychodzi |
| `account-removed` | 3 | – | od 0.9.14: użytkownik usunął konto z programu (nie zwykłe rozłączenie) – wtyczka może wylogować się z sieci, np. unieważnić token (`http-request`); akcje nie trafiają już do okien. Po akcji `connection` ze stanem `closed` albo po 3 s program wysyła `disconnect` i zamyka instancję; starsze API – od razu `disconnect` |
| `socket-open` | 1 | `socket` | gniazdo połączone (TLS gotowe) |
| `socket-data` | 1 | `socket`, `data` (base64) | dane z gniazda (do 64 KiB naraz) |
| `socket-closed` | 1 | `socket`, `error` (tekst albo `null`) | gniazdo zamknięte albo błąd połączenia |
| `timer` | 1 | `timer` | minął czas zegara |
| `contact-add` | 2 | `id`, `name` (albo `null`), `groups`; API 3 z funkcją `invite` – także `invite: true` | dodanie kontaktu w oknie programu; `invite` – zaznaczone „Wyślij zaproszenie” (wtyczka zaprasza po dodaniu) |
| `contact-update` | 2 | `id`, `name`, `groups` | zmiana nazwy albo grup kontaktu |
| `contact-remove` | 2 | `id` | usunięcie kontaktu z listy |
| `contact-block` | 2 | `id`, `block` (`true` – zablokuj, `false` – odblokuj) | blokowanie z menu kontaktu |
| `auth-reply` | 2 | `id`, `grant` | odpowiedź użytkownika na prośbę o dodanie (`auth-request` wtyczki) albo cofnięcie zgody |
| `auth-request` | 2 | `id` | ponowna prośba o zgodę kontaktu |
| `blocklist-get` | 2 | – | program prosi o listę zablokowanych (odpowiedź – akcja `blocklist`) |
| `avatar-get` | 2 | `id`, `hash`, `version` (gdy podpowiedź miała wersję, inaczej `null`) | program nie ma obrazka z `avatar-hint` – odpowiedź `avatar` Od 0.9.6 (API 3) także `kind` (`own` – bez `id`, `room`, `space`) – obrazek z `avatar-hint` tego rodzaju; odpowiedź `avatar` z tym samym `kind` |
| `directory-search` | 2 | `request`, `id`, `first`, `last`, `nick`, `city`, `birth` (tekst albo `null`), `gender` (`female`, `male` albo `null`), `active` | wyszukiwanie w katalogu sieci (`protocol.directory`); jedno naraz – nowe zastępuje poprzednie |
| `command` | 2 | `command`; z menu kontaktu i okna rozmowy także `contact` (login), `account`; od 0.9.6 z okna konferencji tej sieci `room` zamiast `contact`, a z menu wiadomości (miejsce `message`) także `message` (`id` wiadomości z sieci: z `message`/`room-message` albo nadany przez program w `send-message`/`room-send`) i `sent` (`true` – własna) | polecenie wtyczki (do kont tej sieci: z menu Program – do wszystkich połączonych, z kontaktu – do jego konta) |
| `settings` | 2 | wartości pól | użytkownik zmienił ustawienia wtyczki |
| `storage` | 2 | `key`, `value` (tekst albo `null`) | odpowiedź na `storage-get` |
| `http-response` | 2 | `request`, `ok`; przy `ok` – `type` (Content-Type albo `null`), `data` (base64); po `http-request` (API 3) także `status` (kod HTTP) i `headers` (nazwa małymi literami → wartość: `content-type`, `location`, `etag`, `retry-after`, `last-modified` i `x-*`, bez ciasteczek; do 32, wartości do 1024 znaków); inaczej `error` (błąd połączenia, limit, od 0.8.4 także powód odrzucenia żądania); po `http-request` z `save` (od 0.9.14) także `saved` (bajty zapisane do pliku – również przy błędzie w połowie; resztę można pobrać z `Range: bytes=<zapisane>-`) i `complete` (`true` – plik pełny, program zakończył odbiór jak po `file-done`; inaczej transfer czeka na kolejne `save`, `file-data` albo `file-error`); treść kodów spoza 2xx – w `data` jak zwykle | odpowiedź na `http-get`, `http-post` albo `http-request` |
| `attention` | 3 | `to` | użytkownik prosi kontakt o uwagę (menu okna rozmowy) |
| `chat-read` | 3 | `to` | użytkownik przeczytał rozmowę z kontaktem (karta wybrana w aktywnym oknie albo „Oznacz jako przeczytane”, od 0.8.5) – np. potwierdzenie przeczytania na serwerze sieci; wtyczka sama pamięta, do której wiadomości |
| `contact-invite` | 3 | `contact` (login), `name` (nazwa z okna, może być pusta) | „Dodaj i zaproś” na plakietce rozmówcy spoza listy (funkcja `invite`, program 0.8.5) – wtyczka dodaje go do listy i wysyła zaproszenie siecią; „Zaproś do znajomych” w menu kontaktu z listy – wtyczka pyta o potwierdzenie i zaprasza |
| `vcard-get` | 3 | `id` (login kontaktu; własna wizytówka – login konta); od 0.9.14 `room` – konferencja (w której sesja jest), z której otwarto wizytówkę uczestnika – wtyczka może dodać w karcie `roles` | okno „Wizytówka” prosi o dane (`vcard`) – odpowiedź akcją `vcard` |
| `vcard-set` | 3 | `card` (pola jak w akcji `vcard`, oczyszczone); od 0.9.21 `extra` – `[{id, value}]` pól `editable` z akcji `vcard` | użytkownik zapisał własną wizytówkę (`vcard`) – po zapisie w sieci akcja `vcard-saved` |
| `avatar-set` | 3 | `data` (base64), `type` (`image/png`, `image/jpeg`, `image/gif` albo `image/webp`), `width`, `height` (piksele, 0 – nieznane); albo `data: null` – usunięcie | użytkownik ustawił albo usunął własny awatar (`avatar`, od 0.8.3); obrazek sprawdzony przez program (rodzaj z sygnatury, do 100 KiB) – po zapisie w sieci akcja `avatar-saved` |
| `hook` | 3 | `name`, `data`, `from` (identyfikator wtyczki nadawcy) | wiadomość innej wtyczki na zaczep zgłoszony akcją `hook-register` – jak u wtyczek JS |
| `dialog-reply` | 3 | `request`, `button`, `values` (nazwa pola → tekst) | użytkownik odpowiedział w oknie wtyczki; zamknięcie okna (✕, Escape) – `cancel` z pustymi polami |
| `save-file-reply` | 3 | `request`, `saved` (`false` – użytkownik zrezygnował), przy błędzie `error` | wynik akcji `save-file` |
| `location-reply` | 3 | `request` i `lat`, `lon` (stopnie, 2 miejsca po przecinku) albo `refused: true` (użytkownik odmówił), albo `error` | wynik akcji `location-get` (od 0.9.25) |
| `open-file-reply` | 3 | `request`, `name` (nazwa pliku, oczyszczona) i `text` (plik w UTF-8, bez BOM) albo `data` (base64 – inne kodowanie); bez nich – rezygnacja; przy błędzie `error` | wynik akcji `open-file` |
| `send-image` | 3 | `to`, `name` (nazwa pliku od użytkownika, oczyszczona), `type` (`image/png`, `image/jpeg`, `image/gif`, `image/webp` – po treści), `data` (base64, do 1 MiB) | obrazek z okna rozmowy (forma „Obrazek”; `images`) |
| `send-images` | 3 | `to` (albo `room`), `images` – 2 do 10 obrazków `{ name, type, data }` (pola jak w `send-image`, razem do 4 MiB) | kilka obrazków wysłanych naraz z okna rozmowy – do wysłania jedną wiadomością sieci (od 0.9.10, funkcja `image-album`) |
| `file-accept` / `file-reject` | 3 | `transfer` | użytkownik przyjął / odrzucił plik z `file-offer` (`files`) |
| `file-send` | 3 | `transfer` (numer programu, od 2³¹), `to`, `name` (oczyszczona), `size`; `voice: true` (program po 0.8.7) – wiadomość głosowa nagrana w oknie rozmowy (`<czas>.m4a` – AAC w MP4, gdy system go nagrywa, inaczej `.ogg`/`.webm` z Opus; do 10 min) | plik z okna rozmowy – wtyczka pobiera go porcjami akcją `file-next`; nagranie sieć może wysłać jako głosówkę (GG – znacznik nagrania w Dysku GG) |
| `file-read` | 3 | `transfer`, `data` (base64, do 64 KiB), `eof` | porcja wysyłanego pliku – odpowiedź na `file-next` |
| `file-cancel` | 3 | `transfer` | użytkownik przerwał transfer (Transfery plików) albo program nie mógł zapisać danych |
| `room-create` | 3 | `participants` (loginy, 1–100, bez loginu konta) | użytkownik zakłada konferencję z kontaktami (`rooms`) – odpowiedź `room-joined` z identyfikatorem nadanym przez sieć |
| `room-send` | 3 | `room`, `body`, `id` (od 0.9.6), `reply_to` (od 0.9.14, sieć z `replies` – odpowiedź z okna pokoju) | wiadomość do konferencji (program pokazuje ją od razu jako własną); `id` – identyfikator wiersza nadany przez program (jak `id` w `send-message`) – wtyczka wiąże go z identyfikatorem sieci do poprawek, wycofań i reakcji |
| `room-invite` | 3 | `room`, `id` | zaproszenie kontaktu do konferencji (okno pokoju) |
| `room-leave` | 3 | `room` | użytkownik wyszedł z konferencji (zamknięcie karty) |
| `room-invite-reply` | 3 | `room`, `accept` | odpowiedź użytkownika na `room-invitation` |
| `room-subject` | 3 | `room`, `subject` (do 1024 znaków, pusty – bez tematu) | użytkownik zmienia temat konferencji (od 0.9.6, funkcja `subject`); nowy temat pokazuje dopiero akcja `room-subject` sieci |
| `room-read` | 3 | `room` | użytkownik przeczytał konferencję, w której jest (jak `chat-read`) |
| `room-list` | 3 | `request` (numer), `folder` (identyfikator folderu albo `null` – początek listy) | widok „Czaty” pyta o pozycje listy pokoi (`room-list`, od 0.9.3) – odpowiedź akcją `room-list` |
| `room-join` | 3 | `room` | użytkownik wybrał pokój z listy w widoku „Czaty” (`room-list`) – odpowiedź `room-joined` (albo `room-left` z powodem) |
| `keypair` | 3 | `request`, `key` (numer klucza w sesji), `kind`, `public_key` (klucz publiczny SPKI DER, base64); albo `request`, `error` | klucz z `keypair-create` gotowy (od programu 0.9.2; niżej, „Pary kluczy”) |
| `keypair-decrypted` | 3 | `request`, `key`, `data` (tekst jawny, base64); albo `request`, `key`, `error` (szyfrogram nie pasuje do klucza) | wynik `keypair-decrypt` |
| `udp-data` | 3 | `port` (własny port z `udp-bind`), `from` (adres IPv4), `data` (base64, do 65 507 B) | pakiet UDP z sieci lokalnej (`protocol.lan`) |
| `socket-accepted` | 3 | `socket` (numer nadany przez program, od 2³¹), `from` (adres IPv4), `port` | połączenie przychodzące z sieci lokalnej na port z `tcp-listen` – dalej `socket-data`, `socket-closed`, akcje `socket-send` i `socket-close` jak dla własnych gniazd; najwyżej 8 naraz (ponad – zamykane) |
| `lan-error` | 3 | `port`, `kind` (`udp` albo `tcp`), `error` | gniazdo UDP albo nasłuch nie powstał (np. port zajęty przez inny program) albo przestał działać |

### Akcje (wtyczka → program)

| Nazwa | API | Argumenty | Działanie |
|---|---|---|---|
| `socket-open` | 1 | `socket` (własny numer), `host`, `port`, `tls` | połączenie – tylko z adresem z `protocol.network` (serwer wpisany w koncie: z TLS albo na tym komputerze) albo bez TLS z adresem IPv4 sieci lokalnej na port z `protocol.lan`; numery od 2³¹ – zajęte przez połączenia przychodzące |
| `socket-send` | 1 | `socket`, `data` (base64) | wysłanie danych |
| `socket-close` | 1 | `socket` | zamknięcie |
| `timer-set` / `timer-clear` | 1 | `timer`, `ms` | zegar jednorazowy (ustawienie zastępuje poprzedni o tym numerze) |
| `connection` | 1 | `state`: `connecting`, `online`, `retrying` (`reason`, `retry_in` w s), `auth-failed` (`reason`), `closed` | stan konta w pasku stanu i zasobniku |
| `roster` | 1 | `contacts`: `[{id, name, groups}]` | cała lista kontaktów (zastępuje poprzednią) |
| `presence` | 1 | `id`, `status` (jak w `set-status` albo `unavailable`), `description` | stan kontaktu |
| `message` | 1 | `from`, `body` (tekst); API 2: `time` (sekundy od 1970 UTC – wiadomość zaległa) albo `sent: true` z `to` zamiast `from`; API 3 (`images`): `images` – do 10 obrazków `{name, type, data}` (do 0.9.9 – 4), od 0.9.11 w wiadomości od rozmówcy z `id` także `images_wait` – nazwy obrazków jeszcze w drodze (niżej, „Obrazki”); API 3 (`files`, od 0.8.7): `media` – do 4 odnośników do obrazków i nagrań (niżej, „Pliki”); API 3, od 0.9.21: `kind` – `sms` albo `system` (wiadomość od sieci; oznaczenie w rozmowie) i `reply: false` – na tę rozmowę nie da się odpisać (pole pisania wyłączone), `nick` – nazwa rozmówcy spoza listy kontaktów (kontakt z listy zostaje pod swoją nazwą) | wiadomość do okna rozmowy, archiwum i powiadomień; `sent` – wysłana z innego programu na tym koncie (w oknie i archiwum jako własna) |
| `message-images` | 3 | `from`, `id` (wiadomości z `images_wait`), `images` – obrazki `{name, type, data}` jak w `message` (nazwy z `images_wait`), `missing` – nazwy obrazków, które nie przyjdą (od 0.9.11, `images`; niżej, „Obrazki”) | obrazki doładowane do wiadomości już pokazanej w rozmowie – program podmienia jej znaczniki `{image-wait:…}` w tym samym wierszu i w archiwum |
| `chat-state` | 1 | `from`, `state` | kontakt pisze / przestał |
| `error` | 1 | `text` | komunikat dla użytkownika |
| `log` | 1 | `text` | wpis w dzienniku programu; od 0.9.23 także na karcie „Dziennik” na stronie wtyczki w oknie Dodatki |
| `roster-update` | 2 | `id`, `name`, `groups` | dodany albo zmieniony jeden kontakt (bez wysyłania całej listy) |
| `roster-remove` | 2 | `id` | kontakt usunięty z listy |
| `auth-request` | 2 | `from`, `nick` (podpowiedź nazwy, może nie być) | prośba o dodanie – to samo okno co dla Jabbera; odpowiedź – zdarzenie `auth-reply` |
| `auth-revoked` | 2 | `from` | kontakt cofnął zgodę |
| `blocklist` | 2 | `ids` | lista zablokowanych (cała) |
| `avatar-hint` | 2 | `id`, `hash` (SHA-1, 40 znaków szesnastkowych, albo `null` – bez awatara) albo `version` (do 64 znaków ASCII bez spacji, np. czas zmiany) | kontakt ma awatar o tym skrócie albo w tej wersji; program poprosi o obrazek (`avatar-get`), jeśli go nie ma – przy wersji pamięta obrazek pod nią, więc prosi tylko po jej zmianie Od 0.9.6 (API 3) `kind`: `contact` (domyślny), `own` – własne konto (bez `id`; np. awatar konta z sieci), `room` – konferencja `id` (np. ikona rozmowy grupowej – nagłówek okna pokoju), `space` – przestrzeń `id` drzewa kanałów (ikona na szynie zamiast inicjałów), od 0.9.14 `banner` – obrazek tła wizytówki osoby `id` (pasek nad awatarem w oknie „Wizytówka”, limit jak awatar); obrazki uczestników konferencji to zwykłe `avatar-hint` z ich loginem, także spoza listy kontaktów (wiersze konferencji, gdy skórka ma miejsce „avatar”) |
| `avatar` | 2 | `id`, `data` (base64 albo `null`), `version` (ta z `avatar-hint`, gdy sieć podaje wersje) | obrazek awatara: PNG, JPEG, GIF albo WebP do 256 KiB – sprawdza i skrót (albo klucz wersji) liczy program Od 0.9.6 – `kind` jak w `avatar-hint` |
| `directory-result` | 2 | `request` (z `directory-search`), `items` (do 100: `id`, `nick`, `first`, `last`, `city`, `birth`, `status` – wszystkie poza `id` mogą nie być) albo `error` (tekst) | wyniki katalogu do okna wyszukiwania; odpowiedź na inne niż trwające wyszukiwanie – odrzucona |
| `notify` | 2 | `title`, `text` | powiadomienie (uprawnienie `notify`; najwyżej jedno na sekundę – od programu 0.8.4 częstsze czekają w kolejce do 8, a ponad nią dołączają się do ostatniego czekającego, wcześniej były odrzucane); bez dymka i na ekranie telefonu – pasek komunikatu w oknie głównym (jak `notify` wtyczek JS) |
| `news-source` / `news-item` | 3 | jak dla wtyczek JS (wyżej) – od 0.9.3, uprawnienie `news`; od 0.9.9 w `news-item` także `room` (konferencja tej sieci, identyfikator jak w `room-joined`); od 0.9.14 także `key` (do 64 znaków: litery, cyfry, `.`, `_`, `:`, `-`) – gdy użytkownik przeczyta wpis w programie (klik, „Oznacz jako przeczytane”, „wszystkie”), sesja konta dostaje zdarzenie `news-read` z `source` i `key` (np. odczyt wzmianki w sieci) | źródło i wpis w widoku „Powiadomienia” (np. wzmianki z kanałów sieci, których konto nie śledzi); z `room` klik otwiera tę konferencję w programie na koncie sesji (już otwarta – na wierzch, inaczej `room-join` jak z listy pokoi; wymaga funkcji `rooms`), zamiast `url` – starszy program `room` pomija i otwiera `url` |
| `storage-get` / `storage-set` | 2 | `key`; `value` (tekst albo `null` – usunięcie) | dane wtyczki (uprawnienie `storage`, te same limity co dla wtyczek JS); odczyt – zdarzenie `storage` |
| `http-get` | 2 | `request` (własny numer), `url`, `max` (bajty, domyślnie 256 KiB, do 1 MiB) | pobranie `https://` z hostów `plugin.http` (uprawnienie `http`; `http://` – tylko z hostów `plain`, bez portu), bez przekierowań i adresów lokalnych; wynik – zdarzenie `http-response` |
| `http-post` | 2 | jak `http-get` oraz `body` (tekst, do 64 KiB) i `type` (domyślnie `text/plain; charset=utf-8`) | wysłanie treści żądaniem `POST` – zasady jak w `http-get`; wynik – zdarzenie `http-response` |
| `http-request` | 3 | `request` (własny numer), `method` (`GET`, `POST`, `PUT`, `DELETE`; od 0.9.4 także `PATCH`), od 0.9.4 `cookies: true` – ciasteczka ze słoika sesji (niżej), `url` (jak w `http-get`), `headers` (obiekt, do 16: `Authorization`, `Accept`, `Accept-Language`, `Content-Language`, `Content-Type`, `If-Match`, `If-None-Match`, `User-Agent` (od 0.8.6 – zastępuje domyślny „Hejka IM”, np. usługa sprawdzająca klienta sieci) od 0.9.2 `Origin` i `Referer` (strona logowania sieci), od 0.9.3 `Range` (jeden przedział `bytes=od-[do]` – plik porcjami, odpowiedź niesie `Content-Range`) i `X-*` poza `X-Forwarded-*` i `X-Real-IP`; wartości bez znaków sterujących, do 4 KiB), treść – najwyżej jedno z: `body` (tekst), `form` (obiekt albo lista par `[nazwa, wartość]` – formularz `application/x-www-form-urlencoded`, do 64 pól), `data` (base64) – do 4 MiB, `file` (numer transferu z `file-send`, sieć z `files`; plik do 100 MiB czyta program – wtyczka nie dostaje treści, transfer kończy jej `file-done` albo `file-error`), od 0.9.29 `parts` (treść z porcji `http-part`, do 64 MiB); `max` jak w `http-get`; od 0.9.14 `save` (numer przyjętego odbioru z `file-offer`, sieć z `files`, tylko `GET`) – treść odpowiedzi 2xx program zapisuje wprost do pliku odbioru, bez limitu `max` (do brakującej reszty zgłoszonego rozmiaru), wtyczka nie dostaje jej w `data`; w czasie zapisu `file-data` tego transferu jest odrzucane | żądanie do usługi sieci (np. z tokenem sesji) – zasady adresu jak w `http-get` (hosty `plugin.http`, bez przekierowań i adresów lokalnych); `Authorization` tylko po `https://`; `GET` bez treści; wartości nagłówków nie trafiają do komunikatów ani dziennika. Wynik – `http-response` z kodem i nagłówkami także przy 3xx–5xx |
| `open-url` | 3 | `url` (`https://`, do 2048 znaków, bez odstępów) | strona w przeglądarce systemu (np. zalogowana strona konta sieci) – od programu 0.8.3, **tylko do 60 s po poleceniu użytkownika (`command`) albo jego odpowiedzi w oknie wtyczki (`dialog-reply`) i raz na takie działanie**; inaczej odrzucona |
| `open` | 3 | `window` (`chat` – rozmowa na wierzchu, także z kimś spoza listy; `vcard` – wizytówka; `add-contact` – okno „Dodaj kontakt” z wpisanym adresem, użytkownik zatwierdza sam), `id` (login kontaktu tej sieci); od 0.9.36 `chat` z `room` zamiast `id` – okno konferencji | okno programu dla kontaktu tej sieci – od 0.8.3, zasady jak `open-url` (jedno na działanie użytkownika) |
| `vcard` | 3 | `id`, `card` – pola wizytówki (od 0.9.14 także `roles` – do 20 nazw ról osoby w konferencji z `vcard-get`, do 64 znaków, tylko do odczytu): `full_name`, `nickname`, `given`, `middle`, `family`, `cell_phone`, `url`, `role`, `birthday`, `emails` (lista), `description`, `org_name`, `org_unit`, `title`, `home` i `work` (`street`, `extra`, `locality`, `region`, `postcode`, `country`, `phone`, `fax`); brak `card` – pusta. Od 0.9.21 obok `card` (starszy program pomija): `extra` – do 16 pól własnych sieci `{id, label, value, editable}` (`id` do 32 znaków, `label` do 64; `editable: true` – użytkownik może zmienić we własnej wizytówce) i `gallery` – do 16 zdjęć `{url, label, headers}` (`https://` z hostów `plugin.http`, nagłówki jak w `http-request`, do 4 MiB każde; pobiera je program, niedostępne pomija) | wizytówka do okna „Wizytówka”; nieznane pole – odrzucona; program przycina pola i usuwa znaki sterujące |
| `vcard-saved` | 3 | – | sieć zapisała własną wizytówkę (`vcard-set`) – okno „Wizytówka” się zamyka; błąd – akcja `error` |
| `avatar-saved` | 3 | – | sieć zapisała własny awatar (`avatar-set`, od 0.8.3) – program od razu pokazuje nowy obrazek (albo jego brak); tylko po `avatar-set`, raz; błąd – akcja `error` |
| `message-ack` | 3 | `from` (kontakt; od 0.9.29 albo `room` – konferencja), `id` (z `send-message` albo `room-send`), `state` (`delivered` albo `read`) | znacznik doręczenia albo przeczytania przy wiadomości w oknie rozmowy – jak potwierdzenia XMPP |
| `news-read` | 3 | `source`, `key` (jak w `news-item`), od 0.9.27, uprawnienie `news` | wpis „Powiadomień” tego konta przeczytano poza programem (np. w innym kliencie sieci) – znika z liczby nieprzeczytanych; nieznany albo już przeczytany wpis jest pomijany, a program nie odsyła po tej akcji zdarzenia `news-read` |
| `read-elsewhere` | 3 | `from` (kontakt) albo `room` (konferencja, w której jesteśmy; inna – pominięta), od 0.9.3 | rozmowę przeczytano w innym programie na tym koncie (np. potwierdzenie przeczytania z serwera sieci) – karta i lista ostatnich bez znacznika nieprzeczytanych; program nie odsyła po nim `chat-read`/`room-read` |
| `message-error` | 3 | `to`, `id`, `text` | wiadomość nie została wysłana – na razie komunikat programu (okno rozmowy nie ma jeszcze błędów przy pojedynczych wiadomościach) |
| `attention` | 3 | `from` | kontakt prosi o uwagę – jak „Zwróć uwagę” w XMPP (dźwięk, potrząśnięcie okna według ustawień) |
| `hook-register` / `hook-send` | 3 | `name`; `data` (do 16 KiB) | zaczepy – wiadomości między wtyczkami, zasady jak dla wtyczek JS; zaczep zgłasza się dla wtyczki (wszystkich jej sesji), wiadomość ze zdarzenia `hook` trafia do każdej połączonej sesji |
| `account-password` | 3 | `password` | nowe hasło konta tej sesji do magazynu haseł programu (np. po zmianie hasła w sieci) – tylko hasło, które użytkownik wpisał w polu hasła (`kind: password`) ostatniego okna wtyczki i zatwierdził przyciskiem `ok`, `yes` albo `accept`; inne – odrzucone. Program pokazuje komunikat o zapisaniu. Od programu 0.9.2 (wydanie po 0.9.1) także `source: "network"` – hasło uzyskane z sieci (np. token po logowaniu kodem QR albo e-mailem w oknie wtyczki): tylko do 10 min po odpowiedzi użytkownika w oknie tej sesji przyciskiem `ok`, `yes` albo `accept`, raz na taką odpowiedź, niepuste, do 4 KiB, bez znaków sterujących |
| `dialog` | 3 | `request` (własny numer), `title`, `text`, `buttons`, `fields`, `image`, `table`; od 0.8.4 także `busy`, `keep`, `card` (opis niżej) | okno dialogowe wtyczki w oknie programu; odpowiedź – zdarzenie `dialog-reply` |
| `dialog-close` | 3 | `request` | zamknięcie okna wtyczki bez odpowiedzi |
| `info` | 3 | `rows` – do 12 par `["napis", "wartość"]` (napis do 64 znaków, niepusty; wartość do 200) | stan konta tej sesji w karcie „Stan” strony wtyczki w oknie „Dodatki” (np. połączenie, GG Premium, liczba kontaktów) – od programu 0.8.5; pusta lista usuwa stan; koniec sesji też; program pokazuje ostatnie wiersze pod adresem konta |
| `save-file` | 3 | `request` (własny numer), `name` (proponowana nazwa, do 128 znaków), `text` (do 4 MiB) | zapis tekstu w pliku wybranym przez użytkownika w oknie „Zapisz jako” (np. eksport listy kontaktów); wynik – `save-file-reply`; opis niżej |
| `location-get` | 3 | `request` (własny numer) | położenie użytkownika za jego zgodą (od 0.9.25; `host.location`) – do 60 s po działaniu użytkownika, wynik – `location-reply`; opis: „Położenie użytkownika” |
| `open-file` | 3 | `request`, `title` (tytuł okna, może nie być) | wybór pliku przez użytkownika w oknie „Otwórz” (np. import listy); treść – `open-file-reply`; opis niżej |
| `file-offer` | 3 | `transfer` (własny numer, poniżej 2³¹), `from`, `name`, `size` (1 B – 1 GiB); od 0.9.34 `room` i `nick` – plik z konferencji | kontakt wysyła plik – program pyta użytkownika (`file-accept` / `file-reject`) |
| `file-data` | 3 | `transfer`, `data` (base64, do 64 KiB) | porcja przyjętego pliku (razem nie więcej niż `size`) |
| `file-next` | 3 | `transfer`, `max` (bajty, do 64 KiB; domyślnie 64 KiB) | prośba o porcję wysyłanego pliku – odpowiedź `file-read` |
| `file-done` | 3 | `transfer` | koniec: odbiór – po wszystkich bajtach (wcześniej – błąd), wysyłka – plik dotarł |
| `file-error` | 3 | `transfer`, `text` | transfer nieudany (błąd w oknie Transfery plików) |
| `room-joined` | 3 | `room` (identyfikator jak login), `title` (do 200 znaków, może nie być), `participants` (loginy, do 100); od 0.9.2 `nick` – własny pseudonim w pokoju (bez – login konta) | sesja jest w konferencji – okno pokoju programu; drugi raz – nowi uczestnicy i tytuł |
| `room-participant` | 3 | `room`, `id`, `present`; od 0.9.2 `nick` – nazwa wyświetlana uczestnika (do 64 znaków; powtórzona u innej osoby – z loginem w nawiasie; bez – login); od 0.9.34 `role` | uczestnik doszedł albo wyszedł |
| `room-notice` | 3 | `room` (konferencja, w której jesteśmy), `text` (do 300 znaków), `kind`: `info` (domyślnie), `join`, `leave`, `error`; przy `join` i `leave` opcjonalnie `id` uczestnika – od 0.9.21 | wiersz informacji w oknie konferencji, np. „Ala dodaje: Ola”. Z `id` wyślij go przed `room-participant` – program nie dopisze wtedy własnego wiersza o wejściu albo wyjściu. Wiersze `join` i `leave` podlegają ustawieniu użytkownika. Starszy program odrzuca akcję |
| `room-message` | 3 | `room`, `from`, `body`, `time` jak w `message`; `sent: true` zamiast `from` – własna z innego programu; od 0.9.2 `nick` jak w `room-participant` (nowa nazwa zmienia wpis na liście uczestników); od 0.9.6 `id` jak w `message` – granica starszych wiadomości; od 0.9.24 (`host.media`) `media` jak w `message` (niżej, „Pliki”) | wiadomość w konferencji (okno pokoju, archiwum) |
| `room-left` | 3 | `room`, `reason` (może nie być) | sesja nie jest już w konferencji |
| `room-subject` | 3 | `room`, `subject` (pusty – bez tematu; do 1024 znaków, znaki sterujące – spacja), `from` (login – kto zmienił; bez – sieć) | temat konferencji (od 0.9.6) – pasek „Temat:” okna pokoju; tytuł z `room-joined` to pierwszy temat |
| `room-invitation` | 3 | `room`, `from`, `text` (może nie być) | zaproszenie – program pyta użytkownika (zdarzenie `room-invite-reply`); wtyczka, która wchodzi sama (ustawienie sieci), wysyła od razu `room-joined` |
| `keypair-create` | 3 | `request` (własny numer), `kind` (`rsa-oaep-2048`) | program liczy parę kluczy RSA-2048 (natywnie, losowość systemu) – wynik `keypair`; najwyżej 4 klucze naraz na sesję (od 0.9.2) |
| `keypair-decrypt` | 3 | `request`, `key`, `data` (szyfrogram RSA-OAEP SHA-256, base64, do 512 bajtów) | odszyfrowanie kluczem programu – wynik `keypair-decrypted`; nieznany klucz, zły base64 albo za długi szyfrogram – odrzucone |
| `keypair-drop` | 3 | `key` | usunięcie klucza (nieznany – bez błędu) |
| `room-list` | 3 | `request` (z zdarzenia `room-list`), `items` (do 2000: `id` – jak login, `name` (do 100 znaków), `folder: true` – folder, np. serwer; pokój: `group` – kategoria (nagłówek, do 64 znaków), `count` – liczba osób albo pozycji folderu, `topic` – opis do 200 znaków) albo `error` (powód dla użytkownika) | pozycje listy pokoi (od 0.9.3, `room-list`) |
| `udp-bind` | 3 | `port` (z `protocol.lan`) | gniazdo UDP na wszystkich adresach komputera, z rozgłaszaniem; odbiór – `udp-data`, błąd – `lan-error`; drugi raz – bez zmian |
| `udp-send` | 3 | `port` (własne gniazdo z `udp-bind`), `to` (adres IPv4 w sieci lokalnej albo `255.255.255.255`), `to_port` (z `protocol.lan`), `data` (base64, 1–65 507 B) | pakiet UDP (bez gwarancji doręczenia) |
| `tcp-listen` | 3 | `port` (z `protocol.lan`) | przyjmowanie połączeń TCP z sieci lokalnej – zdarzenia `socket-accepted`; błąd – `lan-error` |

### Okno wtyczki (API 3)

Wtyczka sieci nie ma własnego HTML – okno składa program z danych akcji `dialog` w stylu skórki (np. lista
aktywnych sesji, kod z obrazka, zmiana hasła):

```json
{ "request": 1, "title": "Aktywne sesje", "text": "Konto jest zalogowane także w innych programach.",
  "buttons": ["ok", "cancel"],
  "fields": [{ "name": "kod", "label": "Kod z obrazka:", "max": 6 }],
  "image": "<base64 PNG>",
  "table": { "columns": ["Adres", "Program"], "rows": [["192.0.2.10", "Przekaźnik 1.0"]] } }
```

- `title` (do 120 znaków) i `text` (do 2000 znaków, z podziałem wierszy) – zwykły tekst, wstawiany bez HTML.
- `buttons` – 1–4 z listy stałych: `ok`, `cancel`, `yes`, `no`, `accept`, `reject` (napisy daje program);
  domyślnie `["ok"]`. Enter wybiera pierwszy z `ok`, `yes`, `accept`, Escape i ✕ – `cancel`.
- `labels` (od 0.8.3) – własne napisy przycisków tego okna, np. `{ "ok": "Losuj ponownie" }` (do 30 znaków; odpowiedź
  dalej podaje nazwę przycisku ze stałej listy).
- `fields` – do 8 pól: `name` (litery, cyfry, `_` i `-`, do 32 znaków), `label`, `kind` (`text`, `password` albo – od
  0.8.3 – `choice`: lista rozwijana z `options`, 1–16 napisów), `max` (1–1000 znaków, domyślnie 200), `value`
  (pola tekstowe i wyboru – wybór spoza `options` to pierwsza możliwość; pole hasła zaczyna puste). W odpowiedzi
  pole wyboru ma zawsze jedną z `options`.
  Od 0.8.5: pole wyboru ze `style: "symbols"` i `symbols` (po jednym napisie do 4 znaków na możliwość, np. ♀ ♂)
  to rząd przycisków z dużym symbolem i napisem; `kind: "range"` – przedział na dwóch suwakach jednej osi:
  `min` < `max` (liczby całkowite, ±1 000 000), `value` „od,do”; w odpowiedzi zawsze „od,do” w granicach
  (zła wartość – ta z okna).
- `image` – PNG, JPEG albo GIF do 64 KiB (base64; rodzaj sprawdza program po zawartości); od 0.8.4 także WebP
  i do 256 KiB (jak awatar kontaktu). W oknie z kartą (`card`) obrazek jest awatarem osoby.
- `table` – `columns` (1–8) i `rows` (do 100; komórki – tekst albo liczba, do 200 znaków; brakujące puste).
- `busy` (od 0.8.4) – okno czekające z animacją z puli programu: `wait` – wirujące koło, `draw` – losowanie
  (przewijające się sylwetki osób; od 0.9.22 program pokazuje je jak `wait` – własną animację zrób w widoku). Wtyczka wybiera tylko rodzaj – grafika i ruch są
  programu (w barwach skórki; ruch zatrzymany, gdy system prosi o ograniczenie ruchu albo „Animacja okien”
  jest wyłączona). Okno z `busy` ma tylko tytuł, tekst i przyciski – domyślnie `["cancel"]`; pola, tabela,
  karta i obrazek – odrzucone.
- `keep` (od 0.8.4) – przyciski tego okna (bez `cancel`), po których okno **nie znika**: program wysyła
  `dialog-reply` i czeka z wyłączonymi przyciskami na następną akcję `dialog` wtyczki (dowolny `request` –
  np. okno z animacją albo wynik), która podmienia zawartość w miejscu, płynnym przejściem. Bez niej
  (ani `dialog-close`) w 10 s program zamyka okno. Zamknięcie okna przez użytkownika w tym czasie –
  `dialog-reply` z `cancel` dla tego `request`.
- `card` (od 0.8.4) – karta osoby: `name` (niepusty, do 120 znaków) i `details` – do 12 par `[etykieta,
  wartość]` (etykieta do 40 znaków, wartość – tekst albo liczba do 1000 znaków, z podziałem wierszy; pary
  z pustą wartością program pomija). Awatar to `image`; bez niego – sylwetka programu (kształt awatara ze
  skórki). Wszystko wstawiane jako tekst. Na telefonie karta układa się w kolumnie.

```json
{ "request": 3, "title": "Losowanie", "text": "Szukam osoby…", "busy": "draw" }
{ "request": 3, "title": "Wylosowana osoba", "buttons": ["ok", "yes"], "keep": ["yes"],
  "labels": { "ok": "Rozmawiaj", "yes": "Losuj ponownie" }, "image": "<base64 JPEG>",
  "card": { "name": "Ola", "details": [["Wiek", 27], ["Miasto", "Kraków"], ["O mnie", "Lubię góry."]] } }
```

- Okno musi mieć tytuł, tekst, pola, tabelę albo kartę. Na konto najwyżej jedno okno naraz: następna akcja `dialog`
  z tym samym `request` odświeża okno (np. nowa lista sesji), z innym – jest odrzucana, dopóki pierwsze nie
  dostanie odpowiedzi albo `dialog-close`. Okna kilku kont czekają w kolejce jednego okna programu. Koniec
  sesji konta zamyka jej okno.
- Odpowiedź `dialog-reply` sprawdza rdzeń z opisem okna: tylko przycisk z tego okna (albo `cancel`) i tylko
  jego pola, przycięte do `max`.

### Pliki użytkownika (API 3)

Od programu 0.8.3. Wtyczka nie ma dostępu do plików ani ścieżek: plik wybiera użytkownik w oknie systemu („Zapisz jako”,
„Otwórz”; na Androidzie – okno dokumentów, także Pobrane i dyski w chmurze), a program zapisuje tekst albo
oddaje treść. `save-file` i `open-file` są dozwolone tylko po poleceniu użytkownika (zdarzenie `command`) – do
60 s po nim (wtyczka może najpierw pobrać dane z sieci), jedno okno na polecenie i jedno naraz na konto;
inaczej akcja jest odrzucana (dziennik). Plik do 4 MiB w obie strony; zapis na dysku – atomowy. Odpowiedź
przychodzi tylko na czekającą prośbę (`request`). Komunikat o wyniku („Zapisano…”) pokazuje wtyczka
(`notify`), program – tylko okno wyboru.

#### Położenie użytkownika

Od programu 0.9.25 (`host.location: true` w `start`; w JS – `typeof hejka.location === "function"`). Wtyczka z częścią
`location` w `addon.json` prosi o położenie akcją `location-get`, a program pokazuje okno: kto prosi, po co, położenie
urządzenia (usługa systemu, pomiar od razu) albo pole na współrzędne lub odnośnik z mapy, „Udostępnij” i „Odmów”.

- Prośba jest dozwolona tylko po działaniu użytkownika (polecenie, przycisk w oknie, działanie w widoku – także
  odświeżenie): wtyczka sieci do 60 s, skrypt JS do 5 s. Jedna prośba na działanie i jedno okno naraz.
- Wtyczka dostaje współrzędne zaokrąglone do 0,01° (ok. 1 km) – dokładnych nie dostanie. Zamknięcie okna to odmowa.
- Użytkownik może zaznaczyć „Nie pytaj ponownie”: program przy każdej prośbie mierzy wtedy bieżące położenie urządzenia
  bez okna (pomiar sprzed najwyżej 5 min; do 18 s, inaczej podaje ostatnie znane), a miejsce wpisane ręcznie podaje zawsze to samo. Zgodę cofa się na
  stronie dodatku. Proś więc przy każdym działaniu, które potrzebuje położenia, zamiast je przechowywać.
- Nie zapisuj położenia na stałe i napisz w `reason`, komu je wysyłasz. Dopóki użytkownik tego nie wybierze, działaj
  bez położenia. Przykład: `examples/polozenie`.

### Konferencje (API 3, `rooms`)

Konferencja sieci to dla programu pokój pod adresem `<room>@rooms.<domena>` (np. `k1@rooms.gg`): to samo okno
pokoju z listą uczestników (loginy), archiwum i powiadomienia co dla pokojów Jabbera. Polecenie „Konferencja
<sieć>…” jest w menu kontaktu i w menu kilku kontaktów zaznaczonych Ctrl+klikiem (kontakty jednego konta tej
sieci) – program wysyła `room-create`, okno pokoju otwiera się po `room-joined`. Zaproszenie (`room-invitation`)
program pokazuje jako pytanie „Czy chcesz dołączyć?” bez okna dołączania (sieć nie zna pseudonimów ani haseł
pokojów). Do konferencji, z której się wyszło, wraca się tylko z nowego zaproszenia. Temat, konfiguracja,
uprawnienia i zniszczenie pokoju – w konferencjach sieci wtyczki ich nie ma (komunikat w oknie pokoju). Limity:
do 128 konferencji (przed programem 0.9.26 – do 32) i 32 zaproszeń naraz na konto, do 100 uczestników w akcji; akcje z konferencji, w której sesji
nie ma, są odrzucane.

### Lista pokoi (API 3, `room-list`, od 0.9.3)

Widok „Czaty – pokoje rozmów” okna głównego to jeden wzór dla serwerów Jabbera i sieci dodatków: lista „Pokoje
rozmów na:” ma osobną grupę „Sieci dodatków” z jednym wpisem na połączone konto sieci z funkcją `room-list`
(np. „Discord – ola@example.org”). Sesja wtyczki udaje usługę pokoi `rooms.<domena>`: widok pyta o pozycje
(zdarzenie `room-list` z `folder: null`), wtyczka odpowiada akcją `room-list`. Folder (`folder: true`, np. serwer
Discorda, grupa kanałów) widok pokazuje na górze listy – wejście (dwuklik, Enter, „Otwórz”, dotknięcie) to
kolejne `room-list` z `folder` = jego identyfikator; „⬑”, Backspace i systemowe „wstecz” wracają folder wyżej.
Pokoje idą w kolejności z odpowiedzi, z nagłówkami kategorii (`group`) i liczbą osób (`count`). Wybór pokoju
(„Dołącz”, dwuklik, dotknięcie) wysyła `room-join` bez okna dołączania – okno pokoju otwiera się po
`room-joined`, karta ma tytuł z `room-joined`. „Utwórz” jest wyłączony (konferencje sieci zakłada się
z kontaktów). Odpowiedź na inne niż trwające zapytanie jest odrzucana; `error` – komunikat w widoku.
Pod spodem to zwykłe zapytania usług (disco#items z węzłem = folder, disco#info pokoju z polami
`muc#roominfo_occupants`, `muc#roominfo_description`, `x-hejka#group`), więc węzły-foldery działają też
w usługach pokoi serwerów Jabbera.

### Drzewo kanałów (API 3, `channels`, od 0.9.5)

Sieci z przestrzeniami i kanałami (np. serwery Discorda) podają programowi **dane**, nie HTML: okno rozmowy
pokazuje z nich szynę przestrzeni, drzewo kategorii i kanałów z nieprzeczytanymi, wzmiankami i wyciszeniami
(komputer – kolumna obok rozmowy, telefon – szuflada „☰”). Wymaga funkcji `channels` (a ta – `room-list`
i `rooms`). Co sieć umie ponad kanały, mówi `protocol.conversation` – lista zdolności:

| Zdolność | Co daje w oknie |
|---|---|
| `spaces` | węzły `space` – przestrzenie na szynie z lewej |
| `threads` | węzły `thread` pod kanałem – wątki (wejście jak do pokoju) |
| `voice` | węzły `voice` – kanały głosowe (widoczne, bez wejścia z okna rozmowy) |
| `mentions` | liczba wzmianek (`mentions`) – czerwona plakietka |
| `mute` | wyciszone kanały (`muted`) – przyciemnione, bez plakietki nieprzeczytanych |

Akcja `channels` `{ items }` podaje **całe** drzewo (zastępuje poprzednie; `[]` – brak drzewa). Węzeł:
`{ id, kind, name, parent?, unread?, mentions?, muted? }` – `id` 1–64 znaki (litery i cyfry ASCII, `. _ -`;
dla `channel` i `thread` to identyfikator pokoju sieci – wybór wysyła `room-join` jak lista pokoi), `kind` –
`space`, `category`, `channel`, `thread`, `voice`, od 0.9.14 `folder` (folder przestrzeni na szynie – np. foldery
serwerów Discorda; tylko bez rodzica, wymaga zdolności `spaces`; starszy program odrzuca całą listę z folderem –
wysyłaj go według `host.version`), `name` do 100 znaków (znaki sterujące – spacja), `parent` –
węzeł **wcześniej** na liście: `space` bez rodzica albo (od 0.9.14) w `folder`, `category` – bez rodzica albo w `space`, `channel`
i `voice` – bez rodzica, w `space` albo `category`, `thread` – w `channel`. Liczniki przycięte do 9999. Do 5000
węzłów (przed programem 0.9.26 – do 2000, dłuższa lista odrzucona w całości). Rodzaj bez zdolności, zły rodzic, powtórzony `id` – cała lista odrzucona (błąd akcji), poprzednie
drzewo zostaje. `mentions` i `muted` bez zdolności program pomija. Po rozłączeniu drzewa nie ma – wtyczka
wysyła je po połączeniu i przy każdej zmianie (nowa wiadomość w kanale, wyciszenie).

```json
"protocol": { "features": ["rooms", "room-list", "channels"], "conversation": ["spaces", "threads", "mentions"] }
```

Dane akcji `channels`:

```json
{ "items": [
  { "id": "g1", "kind": "space", "name": "Hejka IM" },
  { "id": "k1", "kind": "category", "parent": "g1", "name": "Rozmowy" },
  { "id": "c1", "kind": "channel", "parent": "k1", "name": "wydania", "unread": 3, "mentions": 1 },
  { "id": "t1", "kind": "thread", "parent": "c1", "name": "błąd logowania" }
] }
```

### Obrazki (API 3, `images`)

Akcja `message` (także `room-message`) może nieść `images`: do 10 obrazków (program do 0.9.9 – do 4) `{ "name": "kot.png", "type":
"image/png", "data": "<base64>" }` – PNG, JPEG, GIF albo WebP do 1 MiB (rodzaj sprawdza program po zawartości;
`type` – gdy podany – musi się zgadzać), `name` – litery, cyfry, `.`, `_`, `-` (do 64 znaków), różne w jednej
wiadomości. W treści wtyczka stawia znaczniki `{image:kot.png}` w miejscach obrazków; obrazek bez znacznika
program dopisuje na końcu. Program zapisuje obrazek w swoim katalogu danych pod nazwą z jego skrótu SHA-1
(`obrazki/<sha1>.png` – ten sam obrazek drugi raz nie zajmuje miejsca) i zamienia znacznik na tę nazwę; okno
rozmowy pokazuje w jego miejscu obrazek (archiwum zachowuje znacznik). Znacznik bez obrazka – także wpisany przez
rozmówcę – staje się tekstem `[obrazek …]`. Zły obrazek odrzuca całą wiadomość (wpis w dzienniku).
W drugą stronę: w oknie rozmowy z kontaktem tej sieci „Wyślij plik”, wklejony albo upuszczony obrazek otwiera
okno „Forma doręczenia” z formą „Obrazek” (plik i URL – tylko z funkcją `files`, adresów sieć wtyczki nie ma);
program wysyła zdarzenie `send-image` i pokazuje obrazek w rozmowie jako własny.

Od programu 0.9.10 sieć, która umie wysłać kilka obrazków jedną wiadomością (np. album), deklaruje funkcję
`image-album` (razem z `images`). Gdy użytkownik wysyła naraz 2–10 obrazków formą „Obrazek” do kontaktu albo
konferencji takiej sieci, program zamiast kilku zdarzeń `send-image` wysyła jedno `send-images`:
`{ "to": "<kontakt>" | "room": "<konferencja>", "images": [ { "name", "type", "data" }, … ] }` – każdy obrazek
sprawdzony jak w `send-image` (PNG, JPEG, GIF, WebP do 1 MiB, rodzaj po treści). W rozmowie program pokazuje
jedną wiadomość z galerią tych obrazków. Sieć bez `image-album` albo pojedynczy obrazek – jak dotąd osobne
`send-image`. Odebrana wiadomość z kilkoma obrazkami (`images` w akcji `message`, sama treść ze znacznikami) też
pokazuje się jako galeria.

Cała akcja wtyczki ma najwyżej 6 MiB (JSON, obrazki w base64 – ok. 4/3 rozmiaru), więc wiadomość z większą
liczbą albo rozmiarem obrazków wtyczka dzieli na kolejne akcje `message` tej samej rozmowy (np. po 10 obrazków
i 4 MiB) – kolejne wiersze z samymi obrazkami okno łączy w jedną galerię. W `send-images` obrazki mają razem
najwyżej 4 MiB; większą partię program dzieli na kolejne albumy i wysyła je po kolei.

**Obrazki doładowywane** (od programu 0.9.11). Sieć, w której obrazki przychodzą po wiadomości (GG: najpierw
wiadomość z zapowiedziami, dane każdego obrazka osobno), nie musi wstrzymywać wiadomości. Akcja `message` od
rozmówcy z `id` może nieść `images_wait` – nazwy obrazków w drodze (do 256, nazwy jak w `images`, różne od nazw
w `images`); w treści wtyczka stawia znaczniki `{image-wait:<nazwa>}` (brakujące program dopisuje na końcu).
Okno rozmowy od razu pokazuje wiadomość, a w miejscu każdego znacznika – zastępnik ładowania (kroplę). Gdy obrazek
przyjdzie, wtyczka wysyła akcję `message-images`: `{ "from": "<kontakt>", "id": "<id wiadomości>", "images": [
{ "name", "type", "data" } ] }` (do 10 obrazków na akcję – najlepiej po jednym, gdy tylko przyjdzie); obrazek
sprawdzony jak w `message`. Obrazki, które nie przyjdą (np. minął czas), – `"missing": ["<nazwa>", …]`.
Program podmienia znaczniki w tym samym wierszu rozmowy i w archiwum: obrazek albo napis „[obrazek
niedostępny]” (to nie poprawka – wiersz nie dostaje znaku „poprawiona”); kilka obrazków w wierszu – galeria.
Znacznik `{image-wait:…}` spoza `images_wait` (np. wpisany przez rozmówcę) staje się tekstem `[obrazek …]`;
`images_wait` bez `id` albo w wiadomości własnej (`sent`) odrzuca wiadomość. Wtyczka powinna zawsze domknąć
każdy znacznik (`images` albo `missing`) – wiersz z nierozstrzygniętym znacznikiem starszy niż 5 minut okno
pokazuje jako „[obrazek niedostępny]”. Starszy program pomija `images_wait` (znaczniki zostają tekstem) i odrzuca `message-images` – wtyczka
sprawdza `host.version` (od 0.9.11) i inaczej wstrzymuje wiadomość do nadejścia obrazków, jak dotąd.

### Własne emoji sieci (API 3)

Od programu 0.9.23; bez wpisu w opisie wtyczki – sprawdź `host.version` i starszemu programowi wysyłaj `:nazwa:`.
Emoji to stały identyfikator (`a-z`, `0-9`, `_`, `-`, do 32 znaków; obrazek pod nim się nie zmienia) i nazwa
(`A-Z`, `a-z`, `0-9`, `_`, `-`, `~`, do 32).

- **Treść:** znacznik `{emoji:<id>:<nazwa>}` w `body` akcji `message`, `room-message`, `message-correct`,
  `history-message` i pozycji `history-page`, a obok `emojis` – identyfikatory użytych emoji (do 200). Znacznik spoza
  tej listy (np. wpisany przez rozmówcę) staje się tekstem `:nazwa:`; zły identyfikator na liście odrzuca wiadomość.
  Przykład: `{ "from": "ola", "body": "Hej {emoji:9:kot}", "emojis": ["9"] }`. W powiadomieniach, archiwum, podglądach
  i przy kopiowaniu program pokazuje `:nazwa:`. Zakresy `styles` liczą się po znakach treści ze znacznikami.
- **Reakcje:** ten sam znacznik na liście `reactions` (`message-react`, `history-page`; cała reakcja do 64 bajtów).
  Reakcja wybrana w programie wraca tak samo w zdarzeniu `react`.
- **Wysyłanie:** w polu pisania emoji ma postać `:nazwa:` i tak trafia do wtyczki; program pokazuje obrazek we własnym
  wierszu, gdy zna nazwę z `emoji-set`.

| Akcja / zdarzenie | Argumenty | Opis |
| --- | --- | --- |
| akcja `emoji-set` | `set` (identyfikator jak kontaktu), `name` (do 100 znaków), `items` – do 500: `{ "id", "name" }` | zestaw do okna wyboru reakcji, zastępuje poprzedni o tym `set`; pusta lista – usuwa. `set` równy identyfikatorowi przestrzeni (`channels`, `kind: "space"`) – zestaw otwartej przestrzeni jest pierwszy. Do 200 zestawów i 20 000 emoji na konto; zestawy żyją do zamknięcia programu – wysyłaj je po połączeniu |
| zdarzenie `emoji-get` | `id` | program chce pokazać emoji, a nie ma obrazka w pamięci |
| akcja `emoji-image` | `id`, `data` – base64 (PNG, GIF albo WebP do 256 KiB; rodzaj po zawartości) albo `null` – brak | tylko po `emoji-get`. Program może poprosić o wiele obrazków naraz – wtyczka sama ogranicza liczbę pobrań |

Podpowiedź pola pisania (`suggestions`) może mieć `emoji` – identyfikator obrazka przed etykietą.

### Naklejki sieci (API 3)

Bez wpisu w opisie wtyczki – program z naklejkami podaje w `start` pole `host.stickers`:
`{ "formats": ["png", "apng", "gif", "webp", "lottie"], "max": 1048576 }`. Gdy pola nie ma, wysyłaj naklejkę jako tekst
(np. `[naklejka: kot]`): starszy program pomija `stickers` i odrzuca `sticker-set`. Naklejka to stały identyfikator
(`a-z`, `0-9`, `_`, `-`, do 64 znaków; plik pod nim się nie zmienia) i nazwa – dowolny tekst do 64 znaków.

- **Odbiór:** pole `stickers` – do 4 pozycji `{ "id", "name" }` – w akcjach `message`, `room-message`, `message-correct`,
  `history-message` i w pozycji `history-page`. `body` nadal musi być, ale może być puste. Znacznik w treści stawia
  sam program; taki tekst wpisany przez rozmówcę zostaje zwykłym tekstem.
  Przykład: `{ "from": "ola", "body": "", "stickers": [{ "id": "55", "name": "kot" }] }`. W powiadomieniach, cytatach
  i przy kopiowaniu program pokazuje `[naklejka: nazwa]`.
- **Wysyłanie:** naklejka wybrana w oknie przychodzi w zwykłym `send-message` albo `room-send` z polem `sticker`
  (identyfikator) i pustym `body`; `id`, `reply_to` i `message-error` działają jak przy tekście. Program wysyła tylko naklejki
  z zestawów podanych przez wtyczkę.

| Akcja / zdarzenie | Argumenty | Opis |
| --- | --- | --- |
| akcja `sticker-set` | `set` (identyfikator jak kontaktu), `name` (do 100 znaków), `items` – do 500: `{ "id", "name", "tags"? }` (`tags` – słowa do szukania, do 200 znaków), `favorites: true` – zestaw ulubionych konta | zestaw do zakładki „Naklejki” okna wyboru, zastępuje poprzedni o tym `set`; pusta lista – usuwa (ulubione zostają puste). Do 200 zestawów i 20 000 naklejek na konto; zestawy żyją do zamknięcia programu – wysyłaj je po połączeniu |
| zdarzenie `sticker-get` | `id` | program chce pokazać naklejkę, a nie ma jej pliku w pamięci |
| akcja `sticker-image` | `id`, `data` – base64 (PNG, APNG, GIF, WebP albo Lottie w JSON, do 1 MiB; rodzaj po zawartości) albo `null` – brak | tylko po `sticker-get`. Program może poprosić o wiele plików naraz – wtyczka sama ogranicza liczbę pobrań. Lottie bez zasobów z sieci i czcionek |
| zdarzenie `sticker-favorite` | `id`, `on` | „Dodaj/Usuń z ulubionych” w menu naklejki, gdy wtyczka podała zestaw z `favorites`; odpowiedz nowym `sticker-set` |

### GIF-y (API 3)

Bez wpisu w opisie wtyczki – program z GIF-ami podaje w `start` pole `host.gifs`:
`{ "formats": ["gif", "webp", "png", "jpeg"], "max": 2097152 }`. Zakładka „GIF-y” pojawia się po akcji `gif-support`.
Wybrany GIF program wysyła jako zwykłą wiadomość, której treścią jest jego `url`.

| Akcja / zdarzenie | Argumenty | Opis |
| --- | --- | --- |
| akcja `gif-support` | `name` (do pola szukania, do 64 znaków), `favorites: true` – konto ma też ulubione | wysyłaj po połączeniu |
| zdarzenie `gif-search` | `request`, `list` (`trending`, `search`, `favorites`), `query` (do 100 znaków, przy `search`) | program czeka 15 s; liczy się odpowiedź na ostatnią prośbę |
| akcja `gif-results` | `request`, `items` – do 50: `{ "id", "url", "name", "width", "height" }` (`id` jak naklejki, `url` – `https://`) albo `error` – powód dla użytkownika | złe pozycje są pomijane |
| zdarzenie `gif-get` | `id` | podgląd pozycji z wyników, gdy ją widać |
| akcja `gif-image` | `id`, `data` – base64 (GIF, WebP, PNG albo JPEG do 2 MiB) albo `null` – brak (zostaje nazwa) | tylko po `gif-get` |
| zdarzenie `gif-favorite` | `id`, `on` | menu GIF-a, gdy `favorites: true` |

**Obrazek dosłany później:** w programie z `host.gifs` akcja `message-correct` z pustym `body` i polem `media` (jak w `message`)
zastępuje treść wiadomości pierwszym plikiem – po pobraniu i bez znaku „poprawiona”. Gdy pobranie się nie uda albo wiadomość
już poprawiono, treść zostaje. Z niepustym `body` pole `media` jest pomijane.

### Pary kluczy (API 3)

Od programu 0.9.2. Interpreter WASM liczy klucz RSA-2048 kilkanaście sekund, a moduł nie ma
źródła losowości – dlatego klucz może policzyć program: `keypair-create` → zdarzenie `keypair`
z kluczem publicznym (SPKI DER, base64) do wysłania sieci, a odszyfrowanie danych od sieci –
`keypair-decrypt` → `keypair-decrypted`. **Klucz prywatny nie trafia do wtyczki** ani na dysk:
jest w pamięci sesji programu do `keypair-drop` albo do końca sesji. Jedyny rodzaj to
`rsa-oaep-2048` (RSA 2048 bitów, OAEP z SHA-256); najwyżej 4 klucze naraz na sesję (gotowe
i liczone). Wtyczka rozpozna program z tą funkcją po `host.version` w `start` (0.9.2 i nowsze);
na starszym liczy klucz sama. Wzór: logowanie kodem QR w sieci Discord.

### Pliki (API 3, `files`)

Odbiór: `file-offer` → program dodaje plik do okna „Transfery plików” (Negocjacja) i pyta w oknie głównym
„Przyjęcie pliku” (Przyjmij / Odrzuć) → `file-accept` albo `file-reject` → wtyczka przysyła porcje `file-data`
(program dopisuje je do pliku tymczasowego w swoim katalogu danych) i `file-done` → program przenosi plik do
folderu odebranych (wolna nazwa, na telefonie – Pobrane), gra dźwięk końca transferu i dodaje zdarzenie
„Odebrano plik” w widoku „Powiadomienia”. Wysyłka: „Wyślij plik”, wklejony albo upuszczony plik (forma „Plik”)
→ `file-send` → wtyczka prosi o porcje `file-next` i dostaje `file-read` (ostatnia z `eof: true`), na końcu
`file-done`; wtyczka nie zna ścieżki pliku. Od programu 0.9.4 plik i obrazek (`send-image`) można wysłać też do
konferencji – zdarzenie ma wtedy `room` zamiast `to`. Przerwanie w oknie transferów wysyła `file-cancel`. Limity: do 8
transferów naraz na konto, plik do 1 GiB, porcja do 64 KiB; numery transferów wtyczki – poniżej 2³¹ (wyżej
numeruje program); koniec sesji kończy trwające transfery błędem.

Odebrany plik, który jest obrazkiem (PNG, JPEG, GIF, WebP) albo nagraniem (M4A, MP3, Ogg, WAV, AAC) do 16 MiB –
rodzaj program rozpoznaje po zawartości – pojawia się też w oknie rozmowy: obrazek albo odtwarzacz (kopia
w pamięci programu, plik zostaje w folderze odebranych). Od programu 0.9.34 tak samo film (MP4, MOV, WebM z obrazem VP8,
VP9 albo AV1) do 32 MiB; film bez dźwięku do 30 s okno odtwarza w pętli jak GIF.

Od programu 0.8.7 akcja `message` może nieść `media`: do 4 odnośników `{ "url": "https://…", "name":
"glos.m4a", "user_agent": "…" }` (`name` i `user_agent` – nieobowiązkowe) do obrazka albo nagrania na serwerze
sieci (np. bezpośredni odnośnik z załącznika). Program pobiera plik sam – tylko `https://` z hostów
`plugin.http`, bez przekierowań, do 16 MiB – i, gdy to obrazek albo nagranie, pokazuje go w rozmowie pod
wiadomością. Zły odnośnik nie gubi wiadomości (tylko wpis w dzienniku); starszy program pole pomija.
Od programu 0.8.9 odnośnik może mieć też `"cookie": "nazwa=wartość"` – jedną parę ze znaków tokenu, do
256 bajtów – wysyłaną nagłówkiem `Cookie` (np. Dysk GG wydaje plik tylko z ciasteczkiem strony pliku).
Od programu 0.9.34 `media` przyjmuje też film (jak wyżej, z tego pola do 16 MiB) – bez nowych pól. Starszy program film
pomija, a w miejscu pliku z historii daje „[obrazek niedostępny]”, więc przed wysłaniem filmu sprawdź `host.version`.

Od programu 0.9.24 `media` działa też w `room-message` (bieżącej i z `time`) i w pozycjach `history-page`, z tymi
samymi ograniczeniami. **Sprawdź listę `host.media` w zdarzeniu `start`** – akcje, w których program czyta to pole:
`["message", "room-message", "history-page"]`; starszy program jej nie przysyła i zna `media` tylko w `message`. Dla
niego zostaw adres w treści, bo wiadomość z samym obrazkiem i pustym `body` pomija. Zasady:

- **Miejsce:** plik to osobny wiersz pod swoją wiadomością, od jej nadawcy i z jej czasem. Przy pustym `body` pierwszy
  plik jest wierszem wiadomości i ma jej `id` (reakcje, odpowiedzi, wycofanie).
- **Pobieranie:** wiadomość bieżąca – od razu; z `time` i z `history-page` – dopiero, gdy wiersz widać w oknie. Naraz
  trwają 3 pobrania konta, a adres raz pobrany program ma w pamięci. Odnośnik powinien więc działać jeszcze jakiś czas po
  wysłaniu strony.
- **Powiadomienia:** obrazek z `time` albo z historii nie daje dźwięku, powiadomienia ani licznika.
- **Błąd:** zły odnośnik nie gubi wiadomości. Gdy nie ma ona treści albo plik się nie pobrał, w miejscu pliku jest napis
  „[obrazek niedostępny]” „[nagranie niedostępne]” albo „[film niedostępny]” (o rodzaju napisu decyduje rozszerzenie w `name`).
- **`message`** z treścią od rozmówcy działa jak dotąd (plik osobno, po pobraniu). Od 0.9.24 `media` działa w niej także
  z pustym `body` i razem z `sent: true` – **sprawdź listę `host.message_media`** (`["empty", "sent"]`); starszy program
  wiadomość z pustym `body` pomija w całości, a przy `sent: true` pola nie czyta, więc zostaw mu adres w treści. Program
  pobiera te pliki od razu, także z `time`. Powiadomienie i lista rozmów pokazują „[obrazek]” albo „[nagranie]”, nie adres.
  Z `time` i `sent: true` – bez dźwięku i powiadomienia. Sam obrazek z `id`, które rozmowa już ma, drugi raz się nie pokaże;
  tak jak przy tekście nie odsyłaj wiadomości wysłanych z tego programu.

Certyfikat serwera, który nie przeszedł weryfikacji, kończy połączenie oknem „Weryfikacja certyfikatu” jak dla
XMPP. Hasło konta trafia do wtyczki tylko w `connect` i nie jest zapisywane w logach. Identyfikatory kontaktów
(`id`, `from`, `to`) to litery, cyfry, `.`, `_` i `-` (do 64 znaków); nazwy, grupy, opisy i treści program
oczyszcza i przycina, a czas wiadomości spoza rozsądnego zakresu (przed 2000 rokiem albo z przyszłości) pomija.

### Od programu 0.9.4: losowość, czas, WebSocket, ciasteczka, magazyn, zmiany wiadomości

Dodatki do API 3 dla sieci, które ich potrzebują (Steam, Teams, Telegram, WhatsApp, Discord). Wtyczka rozpozna
program po `host.version` w `start`; starszy program pól nie przysyła, a nowych akcji nie zna (dziennik).

**Losowość i czas.** Moduł WASM nie ma źródła losowości ani zegara. Program przysyła 32 losowe bajty (base64)
w `start` i w `connect` (pole `entropy`), a więcej – na prośbę: akcja `random-get` `{request, len}` (1–256
bajtów) → zdarzenie `random` `{request, data}`. Każda wiadomość programu API 3 ma pole `time`: `utc` –
milisekundy od 1970 r. (zegar systemu), `mono` – milisekundy od początku sesji (zegar monotoniczny – do
odliczania czasu).

**WebSocket.** Program prowadzi połączenie (powitanie, ramki, maski, ping/pong – wtyczka nie jest budzona na
ping serwera):

| Akcja / zdarzenie | Pola | Działanie |
|---|---|---|
| akcja `ws-open` | `socket` (własny numer), `url` (`wss://…`; `ws://` – tylko cel `plain`), `headers` (jak w `http-request` i `plugin.headers`, także `Origin`; bez `Range`), `protocols` (1–4 podprotokoły), `cookies` (`true` – słoik sesji) | połączenie z hostem i portem z `protocol.network` albo serwerem konta – zasady jak `socket-open`, wspólny limit 4 gniazd |
| zdarzenie `ws-open` | `socket`, `protocol` (wybrany przez serwer albo `null`) | połączono |
| akcja `ws-send` | `socket`, `text` albo `data` (base64), do 4 MiB | wiadomość tekstowa albo binarna |
| zdarzenie `ws-message` | `socket`, `text` albo `data` (base64), do 4 MiB | wiadomość serwera (większa kończy połączenie) |
| akcja `ws-close` | `socket`, `code` (1000 albo 3000–4999, domyślnie 1000), `reason` | zamknięcie – bez zdarzenia `ws-closed` |
| zdarzenie `ws-closed` | `socket`, `code`, `reason` (z ramki serwera albo `null`/pusty), `error` (błąd połączenia, odmowa) | koniec połączenia; odrzucone `ws-open` – od razu z `error` |

**Ciasteczka.** `cookies: true` w `http-request` i `ws-open` dołącza ciasteczka ze słoika sesji konta i zapisuje
w nim ciasteczka z odpowiedzi (`Set-Cookie`). Wtyczka ich nie widzi (nagłówek `Cookie` dalej jest zakazany,
`Set-Cookie` nie trafia do `headers`); słoik jest tylko w pamięci sesji – do 64 ciasteczek po 4 KiB.

**Magazyn konta** (funkcja `store`): dane jednego konta, trwałe między sesjami, usuwane razem z kontem – np.
klucze szyfrowania rozmów. `store-get` `{key}` → zdarzenie `store` `{key, value}`; `store-set` `{key, value}`
(`null` – usunięcie); `store-keys` `{prefix}` → zdarzenie `store-keys` `{prefix, keys}`. Klucz: litery, cyfry
i `. _ - : /`, do 128 znaków; wartość – tekst do 256 KiB; razem do 4096 kluczy i 4 MiB. Program zapisuje plik
co najwyżej raz na 2 s i na końcu sesji; uszkodzonego pliku nie nadpisuje (akcje kończą się błędem).
Od 0.9.29 o zapis można poprosić od razu i poczekać na potwierdzenie (`store-sync`, „Od programu 0.9.29”). Program
0.9.4–0.9.28 z powodu błędu zapisywał ten plik dopiero na końcu sesji.

**Identyfikatory wiadomości.** Akcja `message` może mieć `id` (identyfikator w sieci: litery, cyfry i `. _ -`, do
64 znaków) – program pamięta go przy wierszu rozmowy i podaje w poprawkach,
wycofaniach, reakcjach i odpowiedziach. Wiadomości wysłane z programu mają identyfikator programu z
`send-message` (`id`) – wtyczka sama wiąże go z identyfikatorem sieci. `message` może mieć też `silent: true`
– wiersz w rozmowie i archiwum bez dźwięku, dymka i otwierania okna (np. wyciszona rozmowa).

**Poprawki, wycofania, reakcje, odpowiedzi** (funkcje `corrections`, `retraction`, `reactions`, `replies`;
rozmowy, a od programu 0.9.6 także konferencje sieci wtyczki z funkcją `rooms` – odpowiedzi w konferencjach od 0.9.14;
w pokojach Jabbera ich nie ma):

| Akcja (sieć → program) | Pola | Zdarzenie (program → sieć) | Pola |
|---|---|---|---|
| `message-correct` | `from` (albo `to` z `sent: true` – własna z innego programu), `id`, `body` | `correct-message` | `to`, `id` (poprawiana), `body` |
| `message-retract` | `from` / `to` + `sent`, `id` | `retract-message` | `to`, `id` |
| `message-react` | `from` / `to` + `sent`, `id`, `reactions` (cały zestaw osoby, pusty – wycofane; emoji, do 20) | `react` | `to`, `id`, `reactions` (cały własny zestaw) |
| `message` z `reply_to` | `reply_to` – `id` wiadomości, na którą to odpowiedź | `send-message` z `reply_to` | `reply_to` – `id` wiadomości |
| `room-message` z `reply_to` (od 0.9.14) | jak wyżej, w konferencji | `room-send` z `reply_to` (od 0.9.14) | jak wyżej – odpowiedź z okna pokoju |
| `history-message` i pozycja `history-page` z `reply_to` (od 0.9.26) | jak wyżej, w historii z serwera sieci | – | – |

Cytat pokazuje treść wskazanej wiadomości z okna rozmowy, a od 0.9.26 także z archiwum programu; kliknięcie przechodzi
do niej, w razie potrzeby po wczytaniu starszych (`history-request`). Gdy program jej nie zna, bierze początek z pierwszego
wiersza treści `↪ kto: początek`, jeśli wtyczka go dołącza – ten wiersz znika wtedy z treści. Zły `reply_to` jest pomijany,
wiadomość zostaje. Starszy program pomija pole w historii, więc wtyczka może je wysyłać bez sprawdzania wersji.

W konferencji (od 0.9.6) zamiast `from`/`to` jest `room` – konferencja, w której sesja jest (inna – akcja
odrzucona): bez `sent` – wiadomość uczestnika (`id` z `room-message`), z `sent: true` – własna (`id` z `room-send`
albo z `room-message` od własnego loginu). Zdarzenia z okna pokoju też niosą `room` zamiast `to`. Reakcje w
konferencji to jeden zestaw uczestników: `message-react` bez `sent` podaje **wszystkie** reakcje innych osób na
wiadomość (np. zsumowane z sieci), z `sent: true` – własne. Odpowiedzi z okna pokoju program nie wysyła; poprawka
w konferencji przy wyłączonych poprawkach jest pomijana.

Funkcja wyłączona w Ustawieniach → Rozmowy działa jak w XMPP: poprawka przychodzi jako zwykła wiadomość,
wycofanie i reakcja są pomijane. Bez funkcji w opisie program nie wysyła zdarzeń (komunikat dla użytkownika),
a odpowiedź idzie jako zwykłe `send-message`.

**Historia z serwera sieci** (funkcja `history`): po połączeniu (gdy archiwum programu jest włączone) zdarzenie
`history-sync` `{after}` – punkt z ostatniej synchronizacji (`null` – pierwsza). Wtyczka przysyła wiadomości
`history-message` `{from | to, body, time, id}`, od 0.9.26 także `reply_to` (sieć z `replies`) (program dopisuje do archiwum te, których nie ma – po `id`, a od
0.9.21 własne także po treści i czasie z dokładnością do 120 s; starszy zapisze własną drugi raz, gdy sieć zna ją
pod innym `id`). Można je przysłać także poza synchronizacją, np. po poleceniu użytkownika. Na
końcu `history-done` `{last, ok}` – nowy punkt (do 256 znaków ASCII bez spacji), `ok: false` – serwer odmówił.
Wtyczka, która zaległe dostarcza sama, odpowiada od razu `history-done` `{last: null, ok: true}`.

**Starsze wiadomości przy przewijaniu w górę** (ta sama funkcja `history`, od programu 0.9.6): gdy użytkownik
przewinie rozmowę albo konferencję sieci na samą górę, program wysyła `history-request`, a wtyczka odpowiada jedną
akcją `history-page` z tym samym `request`. Okno czeka do 20 s. Starszy program zdarzenia nie wysyła – wtyczka
nie musi sprawdzać wersji.

| Zdarzenie / akcja | Pola | Działanie |
|---|---|---|
| zdarzenie `history-request` | `request`, `to` (kontakt) albo `room` (konferencja), `before` (`{time, id}` najstarszego pokazanego wiersza – `time` w sekundach, `id` albo `null`; `null` – rozmowa bez wierszy), `limit` (50) | prośba o najwyżej `limit` wiadomości starszych niż `before` |
| akcja `history-page` | `request`, `items` (do 100, od najstarszej: `from` albo `sent: true`, `body`, `time`, `id`; w konferencji `nick`; obrazki jak w `message`; od 0.9.24 (`host.media`) `media` jak w `room-message`; od 0.9.15 – z funkcją `reactions` – `reactions: {their: [...], mine: [...]}`: reakcje innych i własne, starszy program pole pomija; od 0.9.26 – z funkcją `replies` – `reply_to`), `more` (`true` – są jeszcze starsze) albo `error` (powód dla użytkownika) | wiersze nad pokazanymi; `more: false` – „Początek rozmowy” |

`id` własnej wiadomości wysłanej z programu to identyfikator programu z `send-message` – w `before` może przyjść
każdy z nich, a w `items` wtyczka podaje identyfikator programu, gdy go zna (program pomija wiadomości już
pokazane – po `id`, a własne i bez `id` także po treści i czasie). Zła pozycja jest pomijana, odpowiedź na nieznaną
prośbę – odrzucana. Karta mieści 500 wierszy, po kliknięciu cytatu dawnej wiadomości – 1500. Do programu 0.9.33 strona była tylko w oknie; od 0.9.34 brakujące wiadomości trafiają też do archiwum programu (gdy jest włączone).

Od programu 0.9.34 otwarta konferencja pokazuje od razu wiersze z archiwum, a program prosi w tle o najnowszą stronę:
`history-request` z `before: null` przychodzi więc także wtedy, gdy karta ma już wiersze – raz na otwarcie i po ponownym
wejściu. Odpowiedz najnowszymi wiadomościami. Po `id` program odsiewa powtórzenia i przejmuje zmienioną treść oraz reakcje.

**Stan własny z sieci.** Akcja `own-status` `{status, description}` – stan konta zmieniony w innym programie
(np. w kliencie WWW sieci): program pokazuje go jako stan tego konta i nie odsyła go do sieci; `unavailable`
odrzucony (rozłączenie – akcja `connection`), „Niewidoczny” – tylko w sieci z `protocol.invisible`.

**Rozmowy głosowe i wideo** (funkcja `calls`): wtyczka przenosi tylko sygnalizację – opis sesji WebRTC (SDP)
i kandydatów ICE – a okno rozmowy, urządzenia i media prowadzi program, jak dla rozmów Jabbera (przycisk
„Zadzwoń” w oknie rozmowy, „Rozmowa głosowa/wideo” w menu kontaktu). Jedna rozmowa naraz w programie; do 4
rozmów w sesji. Numery rozmów: wychodzące nadaje program (od 2³¹), przychodzące – wtyczka (poniżej 2³¹).

| Zdarzenie (program → wtyczka) | Pola | Kiedy |
|---|---|---|
| `call-start` | `call`, `to`, `video` | użytkownik dzwoni – wtyczka zaprasza rozmówcę |
| `call-accept` | `call` | użytkownik odebrał rozmowę z `call-incoming` |
| `call-hangup` | `call`, `reject` (`true` – odrzucenie przed odebraniem) | koniec rozmowy w programie (także brak odbioru po minucie) |
| `call-sdp` | `call`, `sdp` | opis sesji programu: oferta po `call-proceed` albo odpowiedź na ofertę rozmówcy |
| `call-candidate` | `call`, `mid`, `candidate` | kandydat ICE programu |
| `call-servers` | `call` | prośba o serwery STUN/TURN – odpowiedź akcją `call-servers` w 3 s (inaczej pusta lista) |

| Akcja (wtyczka → program) | Pola | Działanie |
|---|---|---|
| `call-incoming` | `call`, `from`, `video` | rozmówca dzwoni – pytanie o odbiór (kolejna rozmowa w trakcie innej – odrzucona sama) |
| `call-proceed` | `call` | rozmówca odebrał – program tworzy ofertę (`call-sdp`) |
| `call-sdp` | `call`, `sdp` (`v=0…`, do 64 KiB), `offer` | opis sesji rozmówcy: oferta (`offer: true`) albo odpowiedź |
| `call-candidate` | `call`, `mid`, `candidate` (`candidate:…`, do 1 KiB) | kandydat ICE rozmówcy |
| `call-servers` | `call`, `servers` (do 8: `kind` – `stun`/`turn`/`turns`, `host`, `port`, `transport` – `udp`/`tcp`, `username`, `password`) | serwery dla WebRTC |
| `call-ended` | `call`, `reason` | rozmowa skończona po stronie sieci (powód w oknie rozmowy) |

Koniec sesji konta kończy jej rozmowy. Bez funkcji `calls` program nie proponuje rozmów, a akcje są odrzucane.


### Od programu 0.9.8: formatowanie, uczestnicy, podpowiedzi, widoki

Nowe pola i akcje działają od programu 0.9.8 (`host.version` w zdarzeniu `start`); starszy program je pomija
albo odrzuca opis z nową funkcją przy instalacji.

**Formatowanie wiadomości** (funkcja `formatting` w `protocol.features`). Pole `styles` – lista zakresów (do 256):

```json
"styles": [{ "start": 0, "end": 3, "bold": true }, { "start": 7, "end": 11, "italic": true, "color": "#00aa00" }]
```

Pozycje liczone w znakach Unicode treści (`start` włącznie, `end` wyłącznie); flagi `bold`, `italic`,
`underline`, `strike`, kolor `#rrggbb`. Wtyczka podaje `styles` w `message`, `room-message` i pozycjach
`history-page` (w `history-message` są tylko sprawdzane – archiwum programu trzyma sam tekst). Program podaje
`styles` w `send-message`, `room-send` i `correct-message`: użytkownik pisze znaczniki `**pogrubienie**`,
`_kursywa_`, `__podkreślenie__`, `~~przekreślenie~~`, `{#rrggbb}kolor{/}` (skróty Ctrl+B/I/U/S), a program
zamienia je na zakresy – `body` przychodzi bez znaczników. Zakresy poza treścią są przycinane, zły zakres
odrzuca całą akcję; wiadomość, w której obrazki zmieniły treść, idzie bez stylów. Sieć bez `formatting`
z polem `styles` – akcja odrzucona.

Od programu 0.9.24 (następne wydanie po 0.9.23) zakres może mieć także:

| Pole | Wartość | Wygląd |
| --- | --- | --- |
| `code` | `true` | kod w wierszu: stała szerokość, bez emotikonów i odnośników w środku |
| `spoiler` | `true` | treść zakryta do kliknięcia; zakryta także w powiadomieniach i cytatach |
| `link` | adres `http(s)://`, do 2048 znaków, bez odstępów, `<`, `>`, `"` | zakres jest napisem odnośnika; gdy udaje inny adres, program dopisuje prawdziwą domenę |
| `block` | `code`, `quote`, `h1`, `h2`, `h3`, `small` | osobny akapit: blok kodu, cytat, nagłówek, drobny tekst (podaj cały wiersz albo wiersze) |
| `room` (od 0.9.27) | identyfikator konferencji tej sieci jak w `room-joined`: 1–64 znaki – litery, cyfry, `.`, `_`, `-` | zakres jest odnośnikiem do konferencji; wymaga funkcji `rooms` |

```json
"styles": [{ "start": 0, "end": 6, "link": "https://example.org" }, { "start": 7, "end": 20, "block": "quote" }]
```

**Odnośnik do konferencji (`room`)** służy każdej sieci, w której rozmówcy wskazują sobie pokoje: `#kanał` w IRC,
kanał albo wątek serwera, zaproszenie do pokoju. Kliknięcie przechodzi do otwartej konferencji, a gdy nie jest
otwarta – wysyła `room-join` z tym identyfikatorem, więc podawaj tylko pokoje, do których wtyczka umie wejść;
odmowę zgłasza `room-left` z `reason`. Nieobowiązkowe `message` (`id` wiadomości w tej konferencji, znaki jak
w `room`) i `time` (jej czas, sekundy od 1970 r.) prowadzą do konkretnej wiadomości, także starszej, jeśli wtyczka
obsługuje historię. Bez `room` te dwa pola to błąd akcji. W `body` zostaw zwykłą nazwę – widać ją w powiadomieniach.
Program zapamiętuje te odnośniki w archiwum (pozostałych stylów nie) i pokazuje je także w cytatach.

```json
{ "from": "ala", "body": "Zapraszam na #kuchnia",
  "styles": [{ "start": 13, "end": 21, "room": "kuchnia", "message": "m-81", "time": 1798106400 }] }
```

Zakresy mogą się zagnieżdżać. **Sprawdź listę `host.styles` w zdarzeniu `start`** (np. `["code", "spoiler", "link",
"block", "room"]`): starszy program nie podaje jej i takie zakresy po cichu pomija – spoiler byłby odkryty, a adres odnośnika
zginąłby – więc bez wpisu na liście zostaw w treści zwykły tekst. Od 0.9.24 `styles` działa też w `message-correct`,
a w wiadomości z obrazkami dopisanymi na końcu style zostają. Pole pisania nowych stylów nie zna: `` ` ``, `||`
i `[napis](adres)` przychodzą w `body` tak, jak je wpisano.

**`silent` w `room-message`** – jak w `message`: bez dźwięku, otwierania okna i licznika wzmianek (np. wyciszony
kanał).

**Konferencja tylko do odczytu** – `readonly` w `room-joined`: `true`, powód (napis, do 300 znaków) albo `false`
(znów można pisać); bez pola – bez zmian. Można wysłać `room-joined` ponownie, gdy uprawnienia się zmienią.
Okno wyłącza pole pisania z powodem w podpowiedzi, a program nie wysyła `room-send`.

**Polecenia w menu uczestnika** – miejsce `participant` (tylko wtyczki sieci, API 3): pozycja menu uczestnika na
liście konferencji tej sieci. Zdarzenie `command` niesie `room`, `participant` (login sieci uczestnika) i `nick`.

**Obrazki w oknie `dialog`** – pole `{ "name": "z1", "kind": "image", "label": "…", "data": "<base64>" }`:
PNG, JPEG, GIF albo WebP do 256 KiB, najwyżej 6 w oknie (razem 1 MiB). Tylko do oglądania (galeria) – nie ma
wartości w `dialog-reply`.

**Podpowiedzi w polu pisania** – `protocol.suggest`: znaki z `@`, `/`, `:`, `#` (np. `["@", ":"]`). Gdy
użytkownik pisze słowo zaczynające się od takiego znaku, wtyczka dostaje:

| Zdarzenie | Pola |
|---|---|
| `suggest` | `to` (rozmowa) albo `room`, `trigger`, `text` (fragment po znaku, do 64 znaków), `request` |

i odpowiada akcją `suggestions` z tym samym `request`:

| Akcja | Pola |
|---|---|
| `suggestions` | `request`, `items` – do 20: `label` (do 64 znaków), `insert` (tekst w miejsce wpisanego fragmentu razem ze znakiem, do 256), `description` (opcjonalny, do 120); od 0.9.23 `emoji` – identyfikator emoji sieci („Własne emoji sieci”) |

Liczy się tylko odpowiedź na ostatnią prośbę – kolejna litera wysyła nowe `suggest`, a spóźnioną odpowiedź
program pomija. Pusta lista zamyka podpowiedzi.

**Widoki wtyczki** (wtyczki JS – od 0.9.20) – gdy `dialog` nie wystarcza: kilka widoków naraz (do 4 na konto albo skrypt), bez czekania na odpowiedź.
Program pokazuje je w oknie z zakładkami (na telefonie – widok) i składa sam z bloków – bez HTML ani skryptów
wtyczki.

| Akcja | Pola | Działanie |
|---|---|---|
| `view-open` | `view` (identyfikator: litery, cyfry, `_`, `-`, do 32), `title` (do 80), `blocks` (do 24; od 0.9.15 do 64, od 0.9.21 do 128 – starszy program odrzuci większy widok, sprawdź `host.version`) | otwiera widok albo podmienia treść widoku o tym `view` |
| `view-patch` (od 0.9.20) | `view`, `blocks` – bloki z `id` | podmienia w otwartym widoku tylko bloki o tych `id` (także w zakładkach); reszta, przewinięcie i wpisany tekst zostają. Nieznane `id` – odmowa całej zmiany; zamknięty widok – pomijana |
| `view-close` | `view` | zamyka widok |

| Zdarzenie | Pola | Kiedy |
|---|---|---|
| `view-event` | `view`, `action` (przycisk) albo `block` i `item` (element listy, wiersz tabeli), od 0.9.15 albo `field` (pole z `send` zmienione w oknie), od 0.9.20 albo `action: "save"` (pasek zapisu), `block` + `item` + `value` (przełącznik w wierszu), `block` + `item` + `action` (numer pozycji menu „⋮”), `block` + `order` (nowa kolejność), `action: "back"` („‹” podstrony), `tab` (numer wybranej zakładki), `section` (numer otwartego działu), `file`/`remove` przy `field` albo `action` (plik użytkownika); `values` (pola widoku) | działanie użytkownika |
| `view-closed` | `view` | użytkownik zamknął widok (zakładkę albo okno) |

Bloki (`kind`):

- `text` – `text` (do 4000 znaków, wiele wierszy), `style`: `normal`, `heading`, `dim`;
- `list` – `id`, `items` (do 200): `id`, `label`, `description`, `image` (base64) – kliknięcie daje `view-event`
  z `block` i `item`;
- `table` – `id`, `columns` (do 8), `rows` (do 500): lista komórek albo `{ "id", "cells" }` – wiersz z `id` można
  wybrać;
- `images` – `images` (do 16): `data` (base64), `label`;
- `fields` – `fields` (do 8): `name`, `label`, `value`, `max` (do 2000), `multiline` – wartości przychodzą w `values`
  każdego `view-event`;
- `buttons` – `buttons` (do 8): `id`, `label`; od 0.9.15 `danger: true` – przycisk ostrzegawczy (np. „Opuść”).

Od 0.9.15 (starszy program odrzuca cały widok z blokiem `section` – sprawdź `host.version`):

- `section` – `title` (do 120): następne bloki należą do tej sekcji; okno pokazuje jedną sekcję naraz
  z nawigacją z boku (na telefonie – zakładki u góry); bloki przed pierwszą sekcją są zawsze widoczne;
- pole w `fields`: `options` (1–50 × `{ "value", "label" }`) – wybór z listy, `value` musi być jedną z pozycji;
  `check: true` – przełącznik, wartość `"1"` albo `""`; `send: true` – zmiana od razu wysyła `view-event`
  z `field` (pole tekstowe – po opuszczeniu pola); `description` (do 300) – opis pod polem. Razem w widoku
  najwyżej 32 pola. Program nie przepuści wartości spoza `options`/`check`.

Od 0.9.20 („Widoki dodatków 2”; nowe pola są opcjonalne – starszy program je pomija, nowe bloki wysyłaj tylko
programowi, który je zna – sprawdź `host.version`):

- otwarcie działu wysyła `section` – numer od 0, liczony po blokach `section` widoku; można wtedy dociągnąć jego
  dane. Pierwszy dział jest otwarty od początku, więc jego zdarzenia nie ma, dopóki użytkownik nie przejdzie do innego;
- `section`: `group` (nagłówek grupy działów w nawigacji, do 40 znaków), `icon` (jeden znak albo emoji), `badge`
  (licznik do 8 znaków, np. `"5"`, `"18/50"`), `danger: true` (dział na czerwono, np. „Usuń serwer”). Na telefonie
  (nowy interfejs) widok zaczyna się listą działów w grupach, dział otwiera się jako poziom z „‹”;
- `fields`: `commit: "bar"` – zmiany pól bez `send` zbiera okno i pokazuje pasek „Masz niezapisane zmiany (N) –
  Cofnij / Zapisz zmiany” (zmienione pole ma żółtą kreskę z lewej). „Zapisz” wysyła `view-event`
  z `action: "save"` i `values` **tylko zmienionych** pól; „Cofnij” działa w oknie. Zamknięcie widoku
  z niezapisanymi zmianami pyta użytkownika. Pasek znika, gdy wtyczka przyśle widok z nowymi wartościami;
- element `list`: `color` (`#rrggbb` – kropka), `icon` (jeden znak), `badge` (do 8 znaków), `indent` (0–3),
  `header: true` (nagłówek kategorii – bez wyboru), `toggle` (`"1"` albo `""` – przełącznik w wierszu; zmiana od
  razu: `view-event` z `block`, `item`, `value`), `selected: true` (wyróżniony), `menu` (1–8 napisów do 40 znaków –
  menu „⋮”, na telefonie arkusz; wybór: `view-event` z `block`, `item` i `action` = **numer** pozycji od 0),
  `open: true` (strzałka „›” – element otwiera szczegóły);
- blok `list`: `filter` (podpowiedź pola szukania – filtruje okno, bez wtyczki), `reorder: true` (przeciąganie za
  uchwyt „⠿”, Alt+↑/↓; po upuszczeniu `view-event` z `block` i `order` – identyfikatory **wszystkich** elementów
  bloku w nowej kolejności; program sprawdza, że to permutacja), `empty` (tekst pustej listy);
- przycisk: `primary: true` – przycisk główny (kolor akcentu, na telefonie na całą szerokość);
- `view-open`: `back` (do 40 znaków) i `tabs` (1–8 × `{ "title", "blocks" }`) – **podstrona**, np. jedna rola: wyślij
  ją z tym samym `view`, `title` to nazwa podstrony, `back` – napis powrotu („‹ Role”). Bloki wszystkich zakładek
  liczą się do limitu bloków widoku, identyfikatory są wspólne, w zakładkach nie ma `section`; `blocks` obok `tabs` jest
  opcjonalne (stałe bloki nad zakładkami). „‹” wysyła `action: "back"` – odpowiedz widokiem strony głównej (okno samo
  wraca do działu i przewinięcia). Zakładki przełącza okno; `tab` (od 0) przychodzi, żeby można było dociągnąć dane;
- `view-open`: `refresh: true` (od programu 0.9.25, starszy pomija) – **odświeżanie widoku**. Na telefonie pociągnięcie
  treści w dół, na komputerze F5 albo Ctrl+R, a w obu przycisk „Odśwież”. Przychodzi zwykłe `view-event`
  z `action: "refresh"` i `values`; okno pokazuje czekanie do następnego `view-open` albo `view-patch` tego widoku
  (najwyżej 30 s), więc odpowiedz także wtedy, gdy nic się nie zmieniło. Pole dotyczy tej treści – przy następnym
  `view-open` podaj je znowu, a pomiń tam, gdzie odświeżanie nie ma sensu (np. formularz). Własny przycisk
  o identyfikatorze `refresh` ma tę samą obsługę;
- blok `perms` – uprawnienia: `id`, `mode` (`"toggle"` – wartość `"1"`/`""`, domyślny; `"tri"` – `"allow"`,
  `"inherit"`, `"deny"`), `filter`, `groups` (do 20 × `{ "title", "items" }`), element: `id`, `label`, `description`,
  `value` (wymagana). Zmiana od razu: `view-event` z `block`, `item`, `value`. Do 100 pozycji w widoku, poza limitem
  pól;
- rodzaje pól (jeden naraz, `value` wymagana i sprawdzana): `color: true` – `"#rrggbb"`, opcjonalnie `palette` (do 20
  kolorów); `number: { "min", "max", "step" }` – liczba całkowita (granice do ±1 000 000); `range: true` z `min`
  i `max` – dwa suwaki, wartość `"od,do"`;
- pole z `options`: `choice: "cards"` – karty z `description` możliwości (do 120 znaków) albo `style: "symbols"`
  i `symbols` (tyle, ile `options`, do 6; symbol do 4 znaków) – duże przyciski;
- `table`: `rowMenu` (1–8 napisów) – wspólne menu „⋮” wierszy z `id`, zdarzenie jak menu elementu listy; `image`
  w wierszu-obiekcie – obrazek w pierwszej kolumnie (liczy się do obrazków widoku);
- blok `notice` – ostrzeżenie: `tone` (`info`, `warn`, `error`), `text`, `buttons` (do 2, jak w `buttons`);
- pole obrazka: `image` (`"round"`, `"banner"`, `"square"` – kształt podglądu), `value` – obecny obrazek w base64 albo
  brak, `max_bytes` (do 4 MiB). „Wybierz plik…” wysyła od razu `view-event` z `field` i `file: { "name", "type",
  "data" }` (base64; PNG, JPEG, GIF, WebP – typ po zawartości), „Usuń” – `field` i `remove: true`; pola nie ma
  w `values`;
- przycisk z `file: "image"` albo `"audio"` (OGG, MP3) i `max_bytes` – najpierw wybór pliku, potem `view-event`
  z `action` i `file`;
- `busy: "wait"` przy bloku – koło zamiast treści (np. do przyjścia listy), przy przycisku – po kliknięciu czeka
  zablokowany, aż przyślesz `view-open` albo `view-patch` tego widoku (najwyżej 30 s);
- **szkielety okna** – `layout` w `view-open` (nieznany – `sections`); do każdego można dodać `header`
  (`{ "title", "subtitle", "image" }`, od programu 0.9.29 także `banner` i pola wyglądu):
  - `sections` – domyślny: działy z bloków `section`;
  - `settings` – działy z nagłówkiem nad nimi (ustawienia serwera, konta), podstrony i pasek zapisu;
  - `form` – jedna kolumna (ustawienia dodatku, profil);
  - `master-detail` – `blocks` to lista po lewej, `detail: { "title", "blocks" }` – szczegóły wybranego elementu;
    na wybór odpowiedz tym samym widokiem z nowym `detail`. Telefon: lista, potem szczegóły; „‹” obsługuje okno;
  - `wizard` – `steps` (1–10 tytułów) i `step` (od 0); przyciski rysuje program i wysyła `action`: `"next"`,
    `"back"` albo `"finish"` (ostatni krok) z `values` – odpowiedz widokiem następnego kroku.
  `master-detail` i `wizard` nie łączą się z `section`, `tabs` i `back`;
- **bloki układu** (do 2 poziomów zagnieżdżenia; bloki w środku liczą się do limitu): `row` – `blocks` (2–3 obok
  siebie, na telefonie pod sobą), `card` – `title`, `button` (jeden przycisk w nagłówku), `blocks`; `collapse` –
  `title`, `open`, `blocks`; `divider`;
- `fields`: `inline: true` – pola obok siebie; pole: `width` (`"s"`, `"m"`, `"l"`), `placeholder` (pole tekstowe),
  `required: true` – okno nie wyśle „Zapisz” ani „Dalej” z pustym polem (i tak sprawdź wartość u siebie);
- każdy blok może mieć `id` (niepowtarzalne w widoku) – potrzebne do `view-patch`;
- piąty widok nie jest odrzucany: zamyka się najstarszy, a wtyczka dostaje jego `view-closed`;
- **osobne okno** – `window: { "mode": "own", "width", "height", "icon" }` w `view-open`: widok dostaje na komputerze
  własne okno zamiast zakładki. Rozmiar (320–1600 × 240–1200, poza granicami – przycięty) to podpowiedź dla pierwszego
  otwarcia, potem program pamięta rozmiar i położenie; `icon` – nazwa obrazka PNG z `plugin.icons`. Okno ustala się
  przy otwarciu widoku – późniejsza zmiana `window` go nie przeniesie. Na Androidzie – jak bez `window`;
- **okno od razu po kliknięciu** – sekcja `opens` w `addon.json`, **obok** `plugin` (starszy program ją pomija):
  `"opens": { "<polecenie>": "<widok>" }` albo `{ "view": "<widok>", "window": { … } }`. Program pokazuje widok
  z kołem czekania i nazwą polecenia, a wtyczka dostaje zwykłe `command` i wypełnia go przez `view-open` (albo
  zamyka przez `view-close`). Jeśli widok ma `window`, podaj to samo w `opens`. Otwarty już widok wychodzi na wierzch.
  Polecenia menu Program z `opens` mają też przycisk „Otwórz: …” na stronie dodatku. Wtyczka JS potrzebuje
  `ui.windows`;
- **polecenia w menu serwera** (od programu 0.9.24) – sekcja `space_commands` w `addon.json`, **obok** `plugin`
  (starszy program ją pomija), tylko wtyczka sieci z funkcją `channels`:
  `"space_commands": [{ "id": "space-settings", "label": "Ustawienia serwera…", "icon": "advanced", "opens": { "view": "server" } }]`.
  Do 16 poleceń; `id` nie może powtarzać `plugin.commands`, `icon` i `opens` (jak wyżej, ale wpisane w poleceniu) można
  pominąć. Trafiają do menu przestrzeni na szynie okna rozmowy, a zdarzenie `command` niesie `space` – `id` węzła
  `space` z akcji `channels` – i `account`;
- blok `person` – karta osoby: `name`, `image` (bez niego – sylwetka), `details` (do 12 par `["etykieta", "wartość"]`).

```json
{ "kind": "list", "id": "roles", "filter": "Szukaj ról", "reorder": true, "items": [
  { "id": "red", "label": "Redakcja", "color": "#3498db", "badge": "7", "open": true, "menu": ["Edytuj", "Usuń"] },
  { "id": "spam", "label": "Blokuj spam", "toggle": "1" } ] }
```

Obrazki: PNG, JPEG, GIF albo WebP do 256 KiB, w widoku najwyżej 16 (razem 2 MiB). Program przyjmuje z okna tylko
przyciski i elementy z treści otwartego widoku. Koniec sesji konta zamyka jej widoki. Działanie w widoku liczy się
jak działanie użytkownika (np. `open-url` zaraz potem).

```json
{ "api": 3, "type": "action", "name": "view-open", "args": { "view": "przypiete", "title": "Przypięte – #ogólny",
  "blocks": [
    { "kind": "list", "id": "lista", "items": [{ "id": "m1", "label": "Ala: zebranie o 10", "description": "wczoraj" }] },
    { "kind": "buttons", "buttons": [{ "id": "odswiez", "label": "Odśwież" }] }
  ] } }
```

### Od programu 0.9.26: powody błędów, ankiety, pisanie w pokoju, przejście do wiadomości, plik do wysłania, forum

Bez nowych nazw w `protocol.features` – wtyczka rozpoznaje te możliwości po `host.version` w zdarzeniu `start`;
starszy program odrzuca nieznane akcje albo pomija nieznane pola.

| Co | Pola | Działanie |
|---|---|---|
| akcja `message-error` | `id`, `to` albo `room`, `text` | powód przy niewysłanej wiadomości (pod jej treścią w oknie rozmowy, także w konferencji); bez `id` – jak dotąd komunikat programu |
| akcja `message-encrypted` | `id`, `to` albo `room` | własna wiadomość poszła zaszyfrowana – kłódka przy wierszu |
| pole `encrypted` (`true`) | w `message`, `room-message` i pozycji `history-page` | wiadomość przyszła zaszyfrowana |
| pole `poll` | w `message`, `room-message` i pozycji `history-page` | ankieta: `{ question, answers: [{ id, text, votes?, mine? }], multi?, closed?, ends? }` |
| akcja `poll-update` | `from` / `room` / `to` + `sent`, `id`, `poll` | nowy stan ankiety wiadomości `id` (adres jak w `message-correct`) |
| zdarzenie `poll-vote` | `to` albo `room`, `id`, `answers` | głos z okna: numery odpowiedzi, pusta lista – wycofanie głosu |
| akcja `chat-state` z `room` | `room`, `from`, `state`, `nick?` | uczestnik konferencji pisze albo przestał („pisze…” w pokoju); własny stan jest pomijany |
| zdarzenie `chat-state` z `room` | `room`, `state` | własny stan pisania; tylko gdy `room-joined` miało `typing: true` |
| akcja `open` z `window: "message"` | `id` albo `room`, `message`, `time?` | przejście do wiadomości w rozmowie albo konferencji (w razie potrzeby po wczytaniu starszych) |
| akcja `open-file` z `transfer: true` | `request`, `title`, `to` albo `room` | wybór pliku do wysłania (wymaga funkcji `files`) |

Ankieta: pytanie do 300 znaków, od 1 do 25 odpowiedzi do 100 znaków, `id` odpowiedzi – liczba całkowita
bez powtórzeń, liczniki głosów do 9 999 999, `ends` – sekundy od 1970 (UTC). Treść wiadomości zostaje zwykłym tekstem
(archiwum, powiadomienia), okno rysuje w jej miejscu kartę. Zła ankieta nie gubi wiadomości – zostaje treść,
a powód trafia do dziennika wtyczki; w `poll-update` zła ankieta odrzuca akcję. Głos bez `multi` – najwyżej jedna
odpowiedź; program zaznacza własny głos od razu, a nowy stan i tak przychodzi z `poll-update`.

`open-file` z `transfer` zostawia plik w programie: odpowiedź `open-file-reply` to `{ request, transfer, name, size }`
(`transfer` – numer wysyłki, użyteczny w `http-request` jako `file`), `{ request }` – anulowano albo
`{ request, error }`. Obowiązują te same zasady co przy zwykłym `open-file`: okno wolno otworzyć tylko do 60 s po poleceniu
użytkownika i raz na polecenie – nie poluzowano tego (ochrona przed wtyczkami), więc wtyczka powinna zapytać
o plik przed dalszymi pytaniami użytkownika i przed poleceniem bota.

Drzewo kanałów: rodzaj węzła `forum` (kanał z samymi wątkami; wątki mogą być w nim jak w `channel`). Kliknięcie
wysyła `room-join` z numerem forum; odpowiedź `room-left` bez `reason` oznacza, że wejście było ciche. Forum nie
wymaga nowej zdolności, więc starszy program odrzuci całą listę z takim węzłem – wysyłaj go według `host.version`.

### Od programu 0.9.29: kłódka rozmowy, rozmowy grupowe, język, nagłówek widoku

Wtyczka sieci rozpoznaje te możliwości po `host.version` albo polu `host.chat_encryption` w zdarzeniu `start`;
starszy program odrzuca nieznaną akcję.

| Co | Pola | Działanie |
|---|---|---|
| akcja `chat-encryption` | `to` albo `room`, `state`: `on` / `off` / `untrusted` / `none`, `text?` (do 200 znaków) | kłódka na pasku rozmowy: `on` – szyfrowana, `off` – jawna, choć sieć ma szyfrowanie, `untrusted` – klucz budzi wątpliwości (np. zmienił się), `none` – bez kłódki. `text` – podpowiedź; bez niej tekst programu |
| zdarzenie `chat-encryption` | `to` albo `room` | użytkownik kliknął kłódkę – pokaż np. okno z numerem do porównania (`dialog`, `view-open`) |
| pole `host.group_calls` | w `start` | najwięcej osób w rozmowie grupowej (niżej) |
| pole `host.language` | w `start` | kod języka programu (`pl`, `en`) |
| pole `texts` | w `start` | katalog tłumaczeń dodatku w tym języku („Tłumaczenia dodatku”) |

Stan obowiązuje do końca sesji: po ponownym połączeniu podaj go od nowa. Wystarczy przy zmianie – program pamięta
ostatni. Kłódka opisuje rozmowę, a nie wiadomości: te oznacza dalej `message-encrypted` i pole `encrypted`.

**Rozmowy grupowe** w konferencjach. Każdy uczestnik łączy się z każdym, najwyżej 4 osoby. Wtyczka wie, kto jest
w rozmowie, i przenosi sygnalizację; okno, urządzenia i media prowadzi program. Sekcja opisu **obok** `plugin`
(starszy program ją pomija), dla sieci z funkcjami `calls` i `rooms`:

```json
"group_calls": { "max": 4 }
```

`max` – najwięcej osób razem z użytkownikiem, od 3 do 4. Program ma tę możliwość, gdy w `start` jest `host.group_calls`.

| Zdarzenie (program → wtyczka) | Pola | Kiedy |
|---|---|---|
| `group-call-start` | `room`, `video` | użytkownik zaczyna rozmowę w konferencji |
| `group-call-join` | `room`, `video` | użytkownik wchodzi do trwającej (z paska „Trwa grupowa rozmowa” albo po odebraniu zaproszenia) |
| `group-call-leave` | `room` | użytkownik wyszedł; jej łącza już nie istnieją (bez `call-hangup`) |

| Akcja (wtyczka → program) | Pola | Działanie |
|---|---|---|
| `group-call` | `room`, `active`, `video`, `participants` (identyfikatory osób w rozmowie **bez** użytkownika), `ring?` (identyfikator) | stan rozmowy w konferencji, także gdy użytkownika w niej nie ma. Wyślij przy każdej zmianie; `active: false` – już nie trwa. `ring` – ta osoba właśnie zaprasza: program dzwoni raz, więc podaj je tylko na początku rozmowy |
| `group-call-peer` | `room`, `call` (poniżej 2³¹), `id`, `offer` | nowe łącze z uczestnikiem, gdy użytkownik jest w rozmowie. `offer: true` – ofertę tworzy program |
| `group-call-ended` | `room`, `reason` | sieć zakończyła udział użytkownika (np. rozmowa jest pełna) albo odmówiła wejścia |

Łącze działa dalej jak zwykła rozmowa o numerze `call`: `call-servers`, `call-sdp`, `call-candidate` w obie strony,
`call-ended` od wtyczki, gdy osoba wyszła, i `call-hangup` od programu, gdy nie udało się z nią połączyć. Nie ma tu
`call-incoming`, `call-accept` ani `call-proceed`: oferta idzie od razu po `group-call-peer`. Dokładnie jedna strona łącza
dostaje `offer: true`, np. ta z mniejszym identyfikatorem. Jedna rozmowa grupowa sesji naraz; wyjście z konferencji
i koniec sesji kończą udział.

`header` widoku przyjmuje też `banner` (obraz tła nagłówka, `data:`, jak `image`) oraz `part`, `state`, `vars`, `hook`
i `markers` – jak zwykły blok, więc skórka może ułożyć nagłówek po swojemu.

### Od programu 0.9.29: potwierdzony zapis, nagranie z treści, wysyłka w porcjach, znaczniki w konferencji

Możliwości dla sieci, które same szyfrują rozmowy i pliki (np. WhatsApp). Każdą rozpoznasz po polu `host` w zdarzeniu
`start`; starszy program pola nie przysyła i odrzuca nieznaną akcję.

| Pole `host` | Co daje |
|---|---|
| `store_sync: true` | akcja `store-sync` `{request}` → zdarzenie `store-saved` `{request, ok, error?}` |
| `media_data` (bajty) | pozycja `media` z `data` zamiast `url` |
| `http_parts` (bajty) | akcja `http-part` i pole `parts` w `http-request` |
| `room_acks: true` | `message-ack` z `room` |

**Potwierdzony zapis magazynu.** `store-set` zmienia dane w pamięci programu, a plik powstaje później. Gdy utrata
zmiany psuje rozmowę (np. cofnięty klucz szyfrowania), po `store-set` wyślij `store-sync` i zaczekaj na `store-saved`:
`ok: true` oznacza, że na dysku jest wszystko, co zapisano przed prośbą. Pierwszy zapis idzie od razu, następne
co najmniej 200 ms później, a prośby z tego czasu program łączy w jeden zapis. Naraz czeka do 64 próśb. Nie czekaj po
kolei na każdą wiadomość: odkładaj ramki na listę i zwalniaj je razem po potwierdzeniu. Przy `ok: false` (np. pełny dysk)
zmiany zostają w pamięci i program spróbuje ponownie.

**Plik `media` podany treścią.** Zamiast adresu `{ "name": "glos.ogg", "data": "<base64>" }`, do 4 MiB – dla plików,
których program sam nie odszyfruje. Działa wszędzie tam, gdzie `media` (`message`, `room-message`, `history-page`,
`message-correct`), z tymi samymi limitami i rozpoznaniem po zawartości. Nagranie dostaje odtwarzacz w rozmowie od razu,
bez pytania o przyjęcie pliku. `url` i `data` razem to błąd; zła treść nie gubi wiadomości.

**Treść żądania w porcjach.** `http-part` `{parts, data}` dokłada bajty (base64) do treści o numerze `parts`, a
`http-request` z tym samym `parts` ją wysyła. Służy plikom, które wtyczka zmienia po drodze (szyfruje), więc
`file` nie wystarcza. Granice: 64 MiB razem i 2 treści naraz na sesję. Po żądaniu treść zostaje, żeby można było je
ponowić na innym serwerze – usuń ją `{parts, drop: true}`. Zła porcja albo przekroczony limit usuwa całą treść, więc
żądanie skończy się błędem zamiast wysłać część pliku.

**Znaczniki w konferencji.** `message-ack` z `room` i `id` z `room-send` stawia przy własnej wiadomości ✓ (`delivered`)
albo ✓✓ (`read`). Program nie liczy osób: kiedy uznać wiadomość za doręczoną, decyduje wtyczka (np. gdy mają ją
wszyscy). `read` obejmuje też wcześniejsze własne wiadomości, jak w rozmowie prywatnej.

### Od programu 0.9.30: własne okna konta

Wtyczka sieci może zastąpić okna programu dotyczące konta własnymi, z takimi polami, jakich potrzebuje jej sieć. Sekcja
opisu **obok** `plugin` (starszy program ją pomija i pokazuje swoje okna):

```json
"account": { "windows": ["add", "register", "edit", "password", "remove"] }
```

Podaj tylko okna, które wtyczka naprawdę pokazuje – pozostałe zostają programu.

| Okno | Zastępuje |
|---|---|
| `add` | formularz nowego konta tej sieci w „Dodaj konto” |
| `register` | „Załóż nowe konto…” (także gdy sieć nie podaje strony rejestracji) |
| `edit` | „Edycja” konta |
| `password` | „Zmień hasło” i „Zmień hasło na serwerze…” |
| `remove` | okno „Usuń” |

Możliwość rozpoznasz po polu `host.account_windows` w `start` (lista rodzajów okien, które zna program).

**Przebieg.** Użytkownik otwiera okno, a wtyczka dostaje zdarzenie `account-window` i odpowiada zwykłym `view-open`
z widokiem o identyfikatorze `account` („Okno wtyczki”, „Widoki – przewodnik”). Do tego czasu program pokazuje okno
z informacją o czekaniu. Gdy wtyczka nie pokaże widoku w 10 s albo zawiedzie, program zaproponuje własne okno.

| Zdarzenie (program → wtyczka) | Pola | Kiedy |
|---|---|---|
| `account-window` | `window`, `view` (`"account"`), `account`: `null` (nowe konto) albo `{ login, password, server, auto_connect }` | użytkownik otworzył okno konta. `password` – `null`, gdy nie jest zapamiętane; `server` – `{ host, port }` albo `null` |
| `account-saved` | `ok`, `error?` | wynik `account-save` |
| `account-deleted` | `ok`, `refused?`, `error?` | wynik `account-delete`; `refused: true` – użytkownik odmówił w pytaniu programu |

| Akcja (wtyczka → program) | Pola | Działanie |
|---|---|---|
| `account-save` | `login`, `password?`, `server?` (`{ host, port }` albo `null` – domyślny), `auto_connect?`, `connect?` | zapisuje konto. Nowe konto wymaga `login`; w istniejącym brak pola oznacza „bez zmian”. `connect` – połączyć (`true`) albo rozłączyć (`false`) po zamknięciu okna; bez niego nowe konto łączy się zgodnie z `auto_connect` |
| `account-delete` | – | usuwa konto z programu. Program zawsze pyta jeszcze sam |

**Sesja konfiguracji.** Połączone konto dostaje `account-window` w swojej sesji. Gdy konta jeszcze nie ma albo nie jest
połączone, program uruchamia osobną sesję modułu: `start`, a po nim `account-window` **zamiast** `connect`. Działają
w niej sieć, HTTP, WebSocket, zegary, okna i magazyn (`store-*`) – według uprawnień dodatku. Nie działają rozmowy,
kontakty, konferencje ani `connection`. To, co wtyczka zapisze w magazynie (np. klucze z parowania), przechodzi na konto po
`account-save`, a bez zapisu znika. Zamknięcie okna kończy tę sesję, dlatego konto łączy się dopiero potem, w nowej.

**Zasady.**

- `account-save` i `account-delete` działają tylko po przycisku, który użytkownik kliknął w tym oknie – raz na
  kliknięcie, najpóźniej 10 minut po nim. Gdy czekasz na serwer dłużej, pokaż przycisk „Zakończ”.
- Wtyczka zapisuje tylko konta własnej sieci. `login` sprawdza program według `protocol.login`.
- Po `account-saved` z `ok: true` zamknij okno (`view-close`); przy `ok: false` pokaż `error` i zostaw dane.
- Konto bez zapamiętanego hasła się nie łączy, chyba że sieć ma w opisie `password` (od 0.9.36, niżej). Dla starszego
  programu sieć bez haseł zapisuje w `password` dowolny niepusty znacznik (np. `"-"`).

**Pole hasła.** Pole widoku z `password: true` jest zamaskowane, zawsze puste na początku (`value` jest pomijane), a jego
wartość przychodzi bez przycinania i nie trafia do dziennika. Nie łączy się z `send`, `multiline`, `options` i innymi
rodzajami pól. Działa w każdym widoku, nie tylko w oknie konta.

Przykład: `examples/przekaznik/`. Budowniczy w Ruście: `Field::password`, `ACCOUNT_VIEW`, `account_save`,
`account_delete`.

### Od programu 0.9.34: stany rozmów, znikające wiadomości, plik w konferencji, role

Rozpoznasz po polach `host` w zdarzeniu `start` (starszy program ich nie przysyła, pomija nowe sekcje opisu, a nieznaną
akcję odrzuca):

| Pole `host` | Co daje |
|---|---|
| `chat_state` (lista nazw) | sekcja opisu `chat_state`, zdarzenia i akcje `message-hide`, `chat-mute`, `chat-pin`, `chat-archive` |
| `expires` (lista miejsc) | pole `expires` w `message`, `room-message`, `history-message` i pozycji `history-page`; `message-expires` na liście – także akcja o tej nazwie |
| `file_rooms: true` | `file-offer` z `room` i `nick` |
| `roles` (lista ról) | pole `role` w `room-participant` i sekcja opisu `command_roles` |

**Stany rozmów wspólne z siecią.** Sieć, która uzgadnia stany między urządzeniami użytkownika, wymienia je w opisie
**obok** `plugin` (tylko API 3 z `protocol`). Podaj tylko te, które naprawdę obsługujesz: program pokazuje pozycje
„Usuń u mnie”, „Wycisz” i „Ukryj” wyłącznie w kontach takiej sieci.

```json
"chat_state": ["hide", "mute", "pin", "archive"]
```

Nazwy i pola są te same w obie strony: **zdarzenie**, gdy stan zmienił użytkownik w programie, **akcja**, gdy zrobił to
w innym kliencie sieci. Na akcję nie wraca zdarzenie, więc nie powstanie pętla. Rozmowę wskazuje `to` (osoba) albo
`room` (konferencja).

| Nazwa | Stan | Pola | Znaczenie |
|---|---|---|---|
| `message-hide` | `hide` | `to` albo `room`, `id`, `sent` (`true` – własna) | wiadomość usunięta tylko u użytkownika, bez śladu w rozmowie; znika z okna i archiwum. W konferencji – tylko gdy sesja w niej jest |
| `chat-mute` | `mute` | `to` albo `room`, `until`: sekundy od 1970, `0` – wyłączone, `-1` – na stałe | rozmowa bez dźwięku, powiadomień i otwierania okna; rozmowy głosowe nadal dzwonią. Miniona chwila = wyłączone, najdalej 10 lat naprzód |
| `chat-pin` | `pin` | `to` albo `room`, `pinned` | przypięcie rozmowy. Przypięcia z sieci ponad limit programu są pomijane |
| `chat-archive` | `archive` | `to` albo `room`, `archived` | rozmowa ukryta na liście do nowej wiadomości |

- `chat-mute`, `chat-pin` i `chat-archive` wolno wysłać, zanim sesja wejdzie do konferencji, np. zaraz po połączeniu.
- Nowa albo wysłana wiadomość sama przywraca ukrytą rozmowę i program **nie wysyła** wtedy zdarzenia: jeśli twoja sieć
  tego nie robi, odnotuj to u siebie. Wiadomości z historii rozmowy nie przywracają.
- Bez połączenia użytkownik nie wyciszy, nie ukryje rozmowy ani nie usunie wiadomości u siebie. Przypięcie działa też
  wtedy, ale zostaje tylko w programie – zdarzenia nie będzie po połączeniu.

**Znikające wiadomości.** `expires` (sekundy od 1970, do 10 lat naprzód) to chwila, w której program usunie wiadomość
z okna i archiwum. Dokładność to kilka sekund, a gdy program był wyłączony – przy następnym uruchomieniu. Wiadomości,
której termin już minął, program nie pokaże i nie zapisze. Zła wartość to błąd akcji. Pliki i obrazki zapisane na dysku
zostają.

Wiadomości, która już jest w rozmowie, termin nadaje akcja `message-expires`: `to` albo `room` (konferencja, w której sesja
jest), `id`, `expires` i `sent` (bez pola albo `true` – własna, `false` – cudza). Wyślij ją po przyjęciu przez sieć
wiadomości wysłanej z programu, z `id` ze zdarzenia `send-message` albo `room-send`. Termin obejmuje też wiersze plików tej
wiadomości. Miniony usuwa ją od razu, a nowy zastępuje poprzedni. Nieznany `id` jest pomijany bez błędu.

```json
{"action": "message-expires", "args": {"to": "ala", "id": "m17", "expires": 1767225600}}
```

**Plik w konferencji.** `file-offer` z `room` (konferencja, w której sesja jest) i opcjonalnym `nick` (jak
w `room-message`): pytanie o przyjęcie i „Transfery plików” podają nadawcę i konferencję, a odebrany obrazek trafia do niej,
nie do rozmowy prywatnej. `from` jest nadal wymagane.

**Role.** `role` w `room-participant`: `owner`, `admin`, `member`; `null` – brak roli, bez pola – bez zmian. Własną rolę
podajesz wpisem z loginem konta. Sekcja opisu **obok** `plugin` (sieć z funkcją `rooms`) ogranicza polecenia z miejsc
`participant`, `message` i `chat` do użytkowników, którzy mają w konferencji jedną z podanych ról:

```json
"command_roles": { "wyrzuc": ["owner", "admin"] }
```

Program ukrywa wtedy polecenie i sam odmawia jego wykonania. Starszy program pokazuje je wszystkim, więc błąd serwera
obsłuż tak jak dotąd.

### Od programu 0.9.36: okno konferencji i konto bez hasła

**Okno konferencji.** Gdy użytkownik wybierze konferencję w oknie albo poleceniu wtyczki (np. „Wejdź na kanał…”), po
wejściu do niej (`room-joined`) poproś program o jej okno:

```json
{"action": "open", "args": {"window": "chat", "room": "hejka"}}
```

- Rozpoznasz po polu `open_rooms: true` w `host` zdarzenia `start`. Starszy program akcję odrzuca.
- Tylko konferencja, w której sesja jest. `room` i `id` naraz to błąd.
- Zasady jak przy pozostałych oknach: jedno okno na polecenie, odpowiedź w oknie albo działanie w widoku, do 60 sekund po
  nim. Wiadomość wpisana w rozmowie (np. `/join`) nie jest takim działaniem.
- Nie otwieraj okien konferencji, do których wracasz sam po połączeniu.

**Konto bez hasła.** Program nie łączy konta, dla którego nie ma zapamiętanego hasła. Sieć, która go nie wymaga, mówi
o tym w opisie **obok** `plugin` (tylko API 3 z `protocol`; starszy program sekcję pomija i nadal wymaga hasła):

```json
"password": "optional"
```

| Wartość | Znaczenie |
|---|---|
| bez sekcji | hasło jest potrzebne |
| `optional` | pole hasła może zostać puste; konto łączy się z pustym `password` w `connect` (np. IRC bez zarejestrowanego nicku) |
| `none` | sieć nie zna haseł: okna konta nie pokazują pola, a `password` w `connect` jest puste |

Gdy program nie odczytał magazynu haseł, konto `optional` się nie łączy, bo hasło mogło być zapamiętane.

### Widoki – przewodnik (od programu 0.9.20)

**Okno czy widok?** `dialog` – jedno pytanie, na które wtyczka czeka (potwierdzenie, hasło, kod); jedno naraz. Widok –
wszystko, co użytkownik ma otwarte dłużej: listy, ustawienia, panele. Kilka pól ustawień dodatku bez własnej logiki
nie potrzebuje żadnego z nich – wystarczy `plugin.settings`.

**Który szkielet?**

| Chcesz pokazać | `layout` | Przykład |
|---|---|---|
| kilka pól, opcje dodatku | `form` | `examples/notatnik` (widok „opcje”) |
| listę, z której wybiera się element | `master-detail` | `examples/notatnik` (widok „notatki”) |
| wiele działów, role, uprawnienia | `settings` + podstrony (`back`, `tabs`) | `examples/panel` |
| kroki po kolei | `wizard` | `examples/kreator` |

**Zapis.** Pola tekstowe i powiązane ze sobą – `commit: "bar"`: dostajesz jedno `save` tylko ze zmienionymi
wartościami. Przełączniki, kolejność i uprawnienia – od razu (`send`, `toggle`, `reorder`, `perms`). Nie mieszaj obu
sposobów w jednym bloku `fields`.

**Rysowanie.** Trzymaj stan u siebie i po każdej zmianie wyślij cały widok od nowa (`view-open` z tym samym `view`) –
okno zostawia przewinięcie, wybrany dział i niezapisany tekst. `view-patch` jest dla dużych widoków, w których zmienia
się jeden blok. Na wolne dane wyślij najpierw blok z `busy`, potem jego treść.

**Zawsze sprawdzaj wartości u siebie** – `required` i granice pól pilnuje okno i program, ale reguły twojej usługi
(zajęta nazwa, uprawnienia) znasz tylko ty; błąd pokaż blokiem `notice` nad polami.

**Budowniczowie** zamiast ręcznego JSON-a – liczą bloki, pola i identyfikatory, zanim widok trafi do programu:

- JS – `js/hejka-ui.js`: `ui.view("Opcje", [ui.fields([ui.text("nick", "Pseudonim", "Ola")])])`, a `ui.on(widok,
  { save, back, "button:usun", "item:lista", "menu:lista", … })` rozdziela `view-event`. Wtyczka JS to jeden plik,
  więc skrypt wstawia się przed nią przy pakowaniu: plik `.prepend` w katalogu dodatku ze ścieżką do `hejka-ui.js`
  (względem tego katalogu) – robi to `tools/pack-addon.py`;
- Rust – skrzynka `rust/hejka-ui`: `View`, `Block`, `Field`, `Item`, `patch`, `close` i `Event::parse`.

**Własny wygląd i skórki – kontrakt okien.** Okno bez kontraktu wygląda jak reszta programu i to zwykle wystarcza. Gdy
wtyczka ma własne elementy albo chcesz pozwolić skórkom je zmieniać, dodaj sekcję `ui` **obok** `plugin` (API 3; starszy
program ją pomija). Pola widoku z tego rozdziału działają od programu 0.9.20 – sprawdź `host.version`:

```json
"ui": { "contract": "ui-contract.json", "css": "ui/default.css", "templates": { "role-row": "ui/role-row.html" } }
```

```json
{ "version": 1,
  "variables": { "role-gap": { "type": "length", "default": "8px", "description": "Odstęp w wierszu roli" },
                 "role-color": { "type": "color", "default": "var(--hk-accent)", "runtime": true } },
  "parts": { "role": "Wiersz roli" }, "states": { "full": "Wszystkie uprawnienia" },
  "hooks": { "role-row": { "markers": { "name": "Nazwa roli" }, "slots": { "menu": "Menu „⋮”" },
                           "actions": { "select": "Otwiera rolę" }, "required": ["name"] } } }
```

- Nazwy są krótkie (małe litery, cyfry, `-`), pełne składa program: `--px-<wtyczka>-role-gap`,
  `data-hk-part="<wtyczka>.role"`. Do 64 zmiennych, 64 części, 32 stanów i 32 hooków. Zmienne: `color`, `length`,
  `number`, `font`, `image` (plik z paczki albo `none`).
- **W widoku**: `part`, `state` (do 4, rozdzielone odstępem) i `vars` (tylko zmienne z `runtime`) – w bloku, elemencie
  listy, wierszu tabeli i przycisku; `hook` i `markers` (tekst) – w bloku z `id` i elemencie listy. Znaczniki o nazwach
  pól elementu (`label`, `badge`…) program wypełnia sam. Nazwa spoza kontraktu – widok odrzucony.
- **Hook** to miejsce na szablon: ze skórki, potem z `ui.templates`, a gdy nie ma żadnego – zwykły wygląd programu.
  Miejsca `<hk-slot name="…">` na części programu: `content` (cały blok), `image`, `toggle`, `menu`, `handle`; akcje
  `data-hk-action`: `select`, `menu`, `toggle`, `open`. HTML jak w szablonach skórek (`docs/DODATKI.md` programu), własne
  klasy zaczynaj od `px-`.
- **Czekanie** `busy: "<hook>"` zamiast `"wait"` – własna animacja; tylko w `[data-hk-busy]` wolno `infinite`.
- **CSS**: każdy selektor ma część (`[data-hk-part]`), widok (`[data-hk-view]`) albo klasę `px-…` – sam stan nie
  wystarczy; `url()` tylko do plików paczki; bez `!important`, identyfikatorów, `all`,
  `contain` i `position: fixed`; `@keyframes` o nazwie `<wtyczka>-…`, animacje do 10 s i 20 powtórzeń. Błąd – paczka
  odrzucona z wierszem.
- **Co wystawiać**: kolory i odstępy własnych elementów – zawsze (domyślnie `var(--hk-…)`, wtedy okno pasuje do każdej
  skórki); elementy w kształcie awatarów – `var(--hk-avatar-radius, 8px)`: program ustawia `50%`, gdy skórka ma okrągłe
  awatary, a przy kwadratowych zmiennej nie ma i działa wartość po przecinku; hooki – dla powtarzalnych wierszy i nagłówków, nie dla całych okien. `required` tylko dla tego, bez czego okna
  nie da się używać.
- **Wersja kontraktu**: dodanie zmiennej, części, stanu, hooka albo znacznika jej nie zmienia. Podnieś ją, gdy coś usuwasz,
  zmieniasz nazwę albo znaczenie – skórki dla starej wersji dalej działają tam, gdzie nazwy się zgadzają.
- Nazwy w kodzie: JS – `ui.contract({ parts, states, variables, hooks }).look({ part, state, vars, hook, markers })`; Rust –
  `.part()`, `.state()`, `.var()`, `.hook()`, `.busy_hook()` i test `Contract::parse(include_str!(…))?.check(&widok)`.

Przykład: `examples/panel`.

**Sprawdzanie i podgląd** bez instalowania dodatku:

```bash
# walidator programu – te same komunikaty błędów, które trafiłyby do dziennika wtyczki
cargo install --git https://github.com/sdorpl/Hejka-IM hejka-view-check
hejka-view-check widok.json                 # argumenty view-open albo ich lista
hejka-view-check --ui moj-dodatek widok.json   # także kontrakt okien i nazwy, których używa widok

# prawdziwe okno programu na komputerze i telefonie obok siebie, z dziennikiem zdarzeń
hejka-view-check --json widok.json > tools/view-preview/view.json
python3 -m http.server -b 127.0.0.1 -d tools/view-preview 8020   # http://localhost:8020/?file=view.json
tools/view-preview/shot.sh widok.json zrzut.png phone            # zrzut przez Chrome
UI=moj-dodatek SKIN=skorka tools/view-preview/shot.sh widok.json zrzut.png   # z kontraktem okien i w skórce
hejka-view-check --style --ui moj-dodatek --skin skorka > tools/view-preview/style.json
#   → http://localhost:8020/?file=view.json&style=style.json&plugin=<identyfikator> (przełącznik „Ze skórką”)

node tools/check-views.mjs                  # widoki wszystkich przykładów SDK
```
