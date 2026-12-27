// Wspólne dla okien: wywołania rdzenia, zdarzenia, budowanie DOM bez innerHTML, okna dialogowe.
// Dane z rdzenia (nazwy, opisy, treść wiadomości) pochodzą z sieci – tylko textContent.
"use strict";

// WebKitGTK 2.54: zamknięcie okna, gdy pole tekstowe ma fokus, wywraca wspólny proces stron wszystkich
// okien (zadanie metody wprowadzania po utracie fokusu trafia na zamkniętą już stronę – czarne okna).
// Przed zamknięciem zdejmujemy fokus i dajemy temu zadaniu się wykonać.
(() => {
  const W = window.__TAURI__ && window.__TAURI__.window && window.__TAURI__.window.Window;
  if (!W || W.prototype.close.blurFirst) return;
  const wrap = (orig) => {
    const f = async function (...args) {
      const el = document.activeElement;
      if (el && el !== document.body && el.blur) {
        el.blur();
        await new Promise((r) => setTimeout(r, 30));
      }
      return orig.apply(this, args);
    };
    f.blurFirst = true;
    return f;
  };
  W.prototype.close = wrap(W.prototype.close);
  if (W.prototype.destroy) W.prototype.destroy = wrap(W.prototype.destroy);
})();

// Android: okna programu są widokami – ramkami w oknie głównym; API Tauri ramki podmienia views.js (`HejkaView`).

/** Ekran dotykowy telefonu (Android) – układ jednego okna z widokami. W teście okna na komputerze
 *  tryb telefonu włącza rdzeń (`platform::test_phone`, znacznik przed skryptami strony). */
if (/Android/i.test(navigator.userAgent) || window.__HEJKA_TEST_PHONE__ === true) {
  document.documentElement.classList.add("mobile");
}

// Dopisek przy poprawionej wiadomości jest treścią `::after` (chat.css) – przetłumaczony tekst idzie zmienną.
document.documentElement.style.setProperty("--msg-edited", JSON.stringify(` ${tr("(poprawiona)")}`));

const Hejka = (() => {
  const invoke = (cmd, args, opts) => window.__TAURI__.core.invoke(cmd, args, opts);
  const listen = (name, fn) => window.__TAURI__.event.listen(name, (ev) => fn(ev.payload));
  const $ = (sel, root = document) => root.querySelector(sel);
  /** Zdarzenie „otwarcia” elementu listy: dwuklik na komputerze, na telefonie pojedyncze dotknięcie
   *  (podwójnego dotknięcia nikt nie zna – wybór i otwarcie to jedno). W `h()` i `fragment()` – `onopen` / `open`. */
  const openEvent = () => (document.documentElement.classList.contains("mobile") ? "click" : "dblclick");

  /** Element z atrybutami i dziećmi; tekst zawsze jako węzeł tekstowy. */
  function h(tag, attrs = {}, ...children) {
    const el = document.createElement(tag);
    for (const [k, v] of Object.entries(attrs)) {
      if (v === undefined || v === null || v === false) continue;
      if (k === "class") el.className = v;
      else if (k === "dataset") Object.assign(el.dataset, v);
      else if (k === "onopen") el.addEventListener(openEvent(), v);
      else if (k.startsWith("on")) el.addEventListener(k.slice(2), v);
      else el.setAttribute(k, v === true ? "" : String(v));
    }
    for (const c of children.flat()) {
      if (c === undefined || c === null || c === false) continue;
      el.append(c instanceof Node ? c : document.createTextNode(String(c)));
    }
    return el;
  }

  // Szablony Lit wspólnych części. `html` to w tym pliku element <html>, więc znacznik szablonu nazywa się `view`;
  // `Lit` czytany dopiero przy użyciu – okna bez lit.js (dymek) tych części nie budują.
  const view = (strings, ...values) => Lit.html(strings, ...values);
  /** Element z szablonu z jednym korzeniem, rysowany raz (menu, arkusz, okno pytania). */
  function node(template) {
    const box = document.createDocumentFragment();
    Lit.render(template, box);
    return box.firstElementChild;
  }

  /** Stany – kolejność i nazwy jak w menu stanów. */
  const STATES = [
    ["available", tr("Połączony")],
    ["chatty", tr("Wolny")],
    null,
    ["away", tr("Oddalony")],
    ["extended_away", tr("Nieobecny")],
    ["busy", tr("Nie przeszkadzać")],
    null,
    ["unavailable", tr("Rozłączony")],
  ];
  // „Niewidoczny” – tylko w menu konta sieci z wtyczki, która go ma (`protocol.invisible`).
  const stateName = (s) => s === "invisible" ? tr("Niewidoczny")
    : (STATES.find((x) => x && x[0] === s) || [s, tr("Rozłączony")])[1];

  const CHAT_STATES = {
    active: tr("Aktywny"),
    composing: tr("Pisze…"),
    paused: tr("Przestał pisać"),
    inactive: tr("Nieaktywny"),
    gone: tr("Zamknął rozmowę"),
  };

  /** Gdzie trafiają komunikaty okna: okno główne – widok „Powiadomienia” ([`setNoticeSink`]). */
  let noticeSink = null;
  function setNoticeSink(fn) { noticeSink = fn; }

  /**
   * Położenie urządzenia `{lat, lon}`; błąd to kod z `GeolocationPositionError` (1 – brak zgody, 2 – nieznane, 3 – za długo).
   * Najpierw szybki pomiar z sieci, a gdy usługi nie ma (telefon bez położenia sieciowego) – GPS.
   */
  function position({ precise = false, timeout = 20000 } = {}) {
    if (!navigator.geolocation) return Promise.reject(2);
    const once = (enableHighAccuracy, ms) => new Promise((done, fail) => {
      // Własny zegar: WebView bez usługi położenia potrafi nie odpowiedzieć wcale. Zapas na pytanie systemu o zgodę,
      // którego limit pomiaru nie obejmuje.
      const timer = setTimeout(() => fail(3), ms + 60000);
      navigator.geolocation.getCurrentPosition(({ coords }) => {
        clearTimeout(timer);
        done({ lat: coords.latitude, lon: coords.longitude });
      }, (e) => { clearTimeout(timer); fail(e.code); }, { timeout: ms, maximumAge: 300000, enableHighAccuracy });
    });
    const quick = Math.min(5000, timeout / 3);
    return precise ? once(true, timeout) : once(false, quick).catch((code) => {
      if (code === 1) throw code;
      return once(true, timeout - quick);
    });
  }

  function notice(text) {
    if (noticeSink) {
      noticeSink(String(text));
      return;
    }
    noticeBar(text);
  }

  /** Pasek komunikatu nad zawartością okna. */
  let bars = [];
  function noticeBar(text) {
    const box = $("#notices");
    if (!box) return;
    text = String(text);
    // Ten sam komunikat jeszcze widoczny (np. powtarzany błąd okna) – licznik zamiast kolejnego paska.
    const old = bars.find((b) => b.text === text);
    bars = [...bars.filter((b) => b !== old), old || { text, count: 0 }].slice(-5);
    bars[bars.length - 1].count += 1;
    drawBars(box);
  }
  function drawBars(box) {
    const close = (b) => { bars = bars.filter((x) => x !== b); drawBars(box); };
    Lit.render(Lit.repeat(bars, (b) => b.text, (b) => view`<div class="notice" data-icon="notice-info">${b.count > 1
      ? `${b.text} (×${b.count})` : b.text}<button type="button" title=${tr("Zamknij")} @click=${() => close(b)}>×</button></div>`), box);
  }

  /**
   * Formularz pytania (pola, błąd, OK/Anuluj) – wspólny dla okna dialogowego (`ask`) i arkusza pytania
   * nowego interfejsu telefonu (`Hejka.m.ask`, mobile.js). `finish(values|null)` – wynik; zwraca formularz.
   * Pole `choices` – lista gotowych wartości do dotknięcia (`onpick(value, form)`; na telefonie zamiast listy
   * rozwijanej). `init(form, finish)` – dostęp do gotowego formularza (np. zmiana napisu przycisku, zamknięcie
   * pytania z zewnątrz).
   */
  function askForm({ title, text, fields = [], ok = tr("OK"), cancel = tr("Anuluj"), validate, init }, finish) {
    const { nothing } = Lit;
    let error = "";
    const field = (f) => {
      // Odnośnik (np. strona sieci) – przycisk bez wysyłania formularza.
      if (f.type === "link") return view`<button type="button" class="link-button" @click=${f.onclick}>${f.label}</button>`;
      if (f.type === "choices") {
        return f.options.length ? view`<div class="ask-choices" role="group" aria-label=${f.label}><div
          class="ask-choices-label">${f.label}</div>${f.options.map(([v, label]) => view`<button type="button" class="ask-choice"
          @click=${(ev) => f.onpick(v, ev.currentTarget.form)}>${label}</button>`)}</div>` : nothing;
      }
      if (f.type === "checkbox") {
        return view`<label class="check"><input name=${f.name} type="checkbox" ?checked=${!!f.value}> ${f.label}</label>`;
      }
      if (f.type === "select") {
        return view`<label>${f.label}<select name=${f.name} @change=${(ev) => f.onchange && f.onchange(ev.currentTarget.value, ev.currentTarget.form)}
          >${f.options.map(([v, label]) => view`<option value=${v} ?selected=${String(v) === String(f.value)}>${label}</option>`)}</select></label>`;
      }
      if (f.type === "textarea") {
        return view`<label>${f.label}<textarea name=${f.name} rows="5" maxlength=${f.max || 65536} .value=${f.value || ""}></textarea></label>`;
      }
      return view`<label>${f.label}<input name=${f.name} type=${f.type || "text"} maxlength=${f.max || 1024}
        placeholder=${f.placeholder ?? nothing} autocomplete="off" .value=${f.value || ""}></label>`;
    };
    const submit = async (ev) => {
      ev.preventDefault();
      const values = {};
      for (const el of form.elements) {
        if (!el.name) continue;
        values[el.name] = el.type === "checkbox" ? el.checked : el.value;
      }
      const msg = validate ? await validate(values) : null;
      if (msg) {
        error = String(msg);
        draw();
        return;
      }
      finish(values);
    };
    // Formularz trafia do okna dialogowego albo arkusza; ponowne rysowanie zmienia tylko tekst błędu.
    const box = document.createDocumentFragment();
    const draw = () => Lit.render(view`<form method="dialog" novalidate @submit=${submit}>
      <h1>${title}</h1>${[].concat(text || []).map((t) => view`<p class="text">${t}</p>`)}
      ${fields.map(field)}
      <p class="error" role="alert">${error}</p>
      <div class="buttons"><button type="submit" class="button" value="ok">${ok}</button>${cancel
        ? view`<button type="button" class="button" @click=${() => finish(null)}>${cancel}</button>` : nothing}</div>
    </form>`, box);
    draw();
    const form = box.firstElementChild;
    if (init) init(form, finish);
    return form;
  }

  /**
   * Nowy interfejs telefonu (etap 12d R1, arkusz pytania K5): to samo pytanie jako arkusz od dołu – wszystkie
   * okna pytań programu (`ask`, `confirm`). Wstecz, tło i przeciągnięcie uchwytu = Anuluj. Wygląd – mobile.css.
   */
  function askSheet(opts) {
    return new Promise((resolve) => {
      let done = false;
      let sh = null;
      const finish = (v) => {
        if (done) return;
        done = true;
        if (sh) sh.close("done");
        resolve(v);
      };
      const form = askForm(opts, finish);
      sh = sheet({ cls: "m-ask", label: opts.title || "", parts: [form], onClose: () => finish(null) });
      // Pole do pisania dostaje fokus (klawiatura) tylko przy jednym polu tekstowym – przy kilku użytkownik
      // wybiera sam.
      const typed = form.querySelectorAll("input:not([type=checkbox]), textarea");
      if (typed.length === 1) focusField(typed[0], true);
    });
  }

  /**
   * Fokus pola z klawiaturą ekranową (arkusz pytania, formularz i wybór kontaktu na telefonie). Klawiatura
   * pokazuje się także w widoku-ramce Androida (sprawdzone na emulatorze, etap 12d R1).
   */
  function focusField(input, select = false) {
    input.focus();
    if (select && input.select) input.select();
  }

  /** Okno dialogowe z polami; zwraca obiekt wartości albo null (Anuluj). */
  function ask(opts) {
    if (touch.modern()) return askSheet(opts);
    return new Promise((resolve) => {
      let done = false;
      const finish = (v) => {
        if (done) return;
        done = true;
        dlg.close();
        dlg.remove();
        resolve(v);
      };
      const form = askForm(opts, finish);
      const dlg = node(view`<dialog class="ask" @cancel=${(ev) => { ev.preventDefault(); finish(null); }}>${form}</dialog>`);
      document.body.append(dlg);
      dlg.showModal();
      const first = form.querySelector("input:not([type=checkbox]), textarea, select");
      if (first) { first.focus(); if (first.select) first.select(); }
    });
  }

  const confirm = (title, text, ok = tr("Tak"), cancel = tr("Nie")) =>
    ask({ title, text, ok, cancel }).then((v) => v !== null);

  /** Pozycja menu i arkusza akcji: ikona z zestawu (`icon`; zaznaczana ma w tym miejscu „✓”), z pliku (`img`, np.
   *  polecenie wtyczki) albo stanu (`state`, np. zasób kontaktu) i napis. */
  function menuButton(it, run) {
    const { nothing, classMap } = Lit;
    return view`<button type="button" role="menuitem" ?disabled=${!!it.disabled} data-icon=${it.icon && !("checked" in it) ? it.icon : nothing}
      class=${classMap({ bold: !!it.bold, "has-sub": !!it.sub, checked: !!it.checked, danger: !!it.danger })} @click=${run}>${it.img
      ? view`<img class="menu-img" src=${iconUrl(it.img)} alt="">` : nothing}${it.state
      ? view`<span class="status-dot menu-state" data-status=${it.state}></span>` : nothing}${it.label}</button>`;
  }
  /** Szybki wybór nad menu (np. reakcja). */
  function chipButton(c, run) {
    return view`<button type="button" class=${c.checked ? "active" : Lit.nothing} aria-pressed=${String(!!c.checked)}
      title=${c.title || Lit.nothing} @click=${(ev) => run(ev, c)}>${c.label}</button>`;
  }

  /**
   * Menu kontekstowe z pozycji: {label, action, disabled, bold, img, state, sub:[…]} albo null (separator). Nowy interfejs
   * telefonu – arkusz akcji od dołu (`actionSheet`); `opts` działa tylko tam: `head` – nagłówek obiektu
   * {jid, name, state, sub, desc}, `chips` – rząd szybkich wyborów (np. reakcje) {label, checked, title, action} – także w menu komputera;
   * pozycje z `quick` (najwyżej 4, `quickLabel` – krótszy napis) idą do siatki szybkich poleceń, `danger` –
   * w kolorze ostrzeżenia.
   */
  function popup(items, x, y, opts = {}) {
    closePopups();
    if (touch.modern()) {
      actionSheet(items, opts);
      return;
    }
    const phone = html.classList.contains("mobile");
    const pick = (ev, it) => { ev.stopPropagation(); closePopups(); if (it.action) it.action(); };
    // Podmenu – telefon: pod pozycją, rozwijane dotknięciem (najechania nie ma; klik nie zamyka menu). Komputer:
    // otwiera najechanie z opóźnieniem, a przejście ukośne nad sąsiednimi pozycjami do otwartego podmenu go nie
    // zamyka („korytarz”, `hoverItem`); klawiatura – `menuKey`.
    const unfold = (ev) => {
      ev.stopPropagation();
      const wrap = ev.currentTarget.parentElement;
      if (phone) wrap.classList.toggle("open");
      else openSub(wrap);
    };
    const enter = (ev) => { if (!phone) holdSub(ev.currentTarget.parentElement); };
    const item = (it) => {
      if (!it) return view`<hr>`;
      if (!it.sub) return menuButton(it, (ev) => pick(ev, it));
      return view`<div class="sub-wrap">${menuButton(it, unfold)}<div class="popup sub" role="menu"
        @mouseenter=${enter}>${it.sub.map(item)}</div></div>`;
    };
    const over = (ev) => {
      const b = !phone && ev.target instanceof Element ? ev.target.closest("button[role=menuitem]") : null;
      if (b) hoverItem(b);
    };
    // Nad pozycjami: na telefonie (zwykłe menu) nagłówek obiektu – podpowiedzi (najechania) tam nie ma – i rząd
    // szybkich wyborów (np. reakcje), także na komputerze.
    let head = null;
    if (opts.head && phone) {
      head = objectHead(opts.head);
      head.classList.add("popup-head");
      head.addEventListener("click", (ev) => ev.stopPropagation());
    }
    const menu = node(view`<div class="popup root" role="menu" tabindex="-1" @mouseover=${over}>${head}${opts.chips && opts.chips.length
      ? view`<div class="popup-chips" role="group">${opts.chips.map((c) => chipButton(c, pick))}</div>` : Lit.nothing}${items.map(item)}</div>`);
    document.body.append(menu);
    const r = menu.getBoundingClientRect();
    menu.style.left = `${Math.max(0, Math.min(x, innerWidth - r.width - 2))}px`;
    menu.style.top = `${Math.max(0, Math.min(y, innerHeight - r.height - 2))}px`;
    // Fokus w menu (bez zaznaczenia pozycji – strzałki zaznaczają), Tab nie wychodzi do okna pod spodem.
    menu.focus({ preventScroll: true });
  }

  // ---------------------------------------------------------------- podmenu i klawiatura menu (etap 12a)
  const SUB_OPEN_MS = 120; // najechanie – otwarcie podmenu
  const SUB_SWITCH_MS = 300; // inne podmenu albo pozycja przy otwartym – „korytarz” do podmenu
  let subTimer = 0;

  /** Podmenu w lewo albo wyżej, gdy z prawej (u dołu) brakuje miejsca w oknie. */
  function placeSub(wrap) {
    const sub = wrap.querySelector(":scope > .popup.sub");
    if (!sub) return;
    sub.classList.remove("left");
    sub.style.top = "";
    sub.style.left = "";
    const w = wrap.getBoundingClientRect();
    const r = sub.getBoundingClientRect();
    if (w.right + r.width > innerWidth) {
      // W lewo, a gdy i tam brak miejsca – pod pozycją (wąskie okno): podmenu nie zakrywa napisu pozycji.
      if (w.left - r.width >= 0) sub.classList.add("left");
      else {
        sub.style.left = `${Math.max(-w.left, innerWidth - r.width - w.left - 2)}px`;
        sub.style.top = `${w.height}px`;
      }
    }
    const top = parseFloat(sub.style.top) || 0;
    const bottom = w.top + (sub.style.top ? top : r.top - w.top) + r.height;
    if (bottom > innerHeight) sub.style.top = `${Math.max(-w.top, innerHeight - r.height - w.top - 4)}px`;
  }
  /** Otwiera podmenu pozycji (zamyka inne na tym poziomie i ich podmenu). */
  function openSub(wrap) {
    clearTimeout(subTimer);
    const level = wrap.parentElement;
    level.querySelectorAll(":scope > .sub-wrap.open").forEach((w) => { if (w !== wrap) closeSub(w); });
    if (wrap.classList.contains("open")) return;
    wrap.classList.add("open");
    placeSub(wrap);
  }
  function closeSub(wrap) {
    wrap.querySelectorAll(".sub-wrap.open").forEach((w) => w.classList.remove("open"));
    wrap.classList.remove("open");
  }
  /** Wskaźnik wszedł w otwarte podmenu – oczekująca zmiana (korytarz) przepada. */
  function holdSub(wrap) {
    clearTimeout(subTimer);
    if (!wrap.classList.contains("open")) openSub(wrap);
  }
  /** Najechanie na pozycję: jej podmenu po chwili, a przy otwartym innym – zmiana dopiero po korytarzu. */
  function hoverItem(btn) {
    const level = btn.closest(".popup");
    const wrap = btn.parentElement.classList.contains("sub-wrap") ? btn.parentElement : null;
    const open = level.querySelector(":scope > .sub-wrap.open");
    clearTimeout(subTimer);
    if (open === wrap && wrap) return;
    subTimer = setTimeout(() => {
      if (open) closeSub(open);
      if (wrap) openSub(wrap);
    }, open ? SUB_SWITCH_MS : SUB_OPEN_MS);
  }

  /** Pozycje poziomu menu (bez wyłączonych). */
  const levelItems = (level) => [...level.querySelectorAll(":scope > button[role=menuitem], :scope > .sub-wrap > button[role=menuitem]")]
    .filter((b) => !b.disabled);
  /**
   * Klawiatura w menu podręcznym (komputer): ↑/↓ – pozycje (w kółko), → / Enter na pozycji z podmenu – podmenu,
   * ← i Esc w podmenu – poziom wyżej, Esc w menu – zamknięcie, litera – następna pozycja na tę literę.
   */
  function menuKey(ev) {
    const root = document.querySelector(".popup.root");
    if (!root || html.classList.contains("mobile") || ev.ctrlKey || ev.altKey || ev.metaKey) return false;
    const focused = root.contains(document.activeElement) ? document.activeElement : null;
    const level = focused && focused.matches("button[role=menuitem]") ? focused.closest(".popup") : root;
    const items = levelItems(level);
    const at = items.indexOf(focused);
    const focus = (b) => { if (b) { b.focus({ preventScroll: false }); hoverItem(b); clearTimeout(subTimer); } };
    const subOf = (b) => (b && b.classList.contains("has-sub") ? b.parentElement : null);
    switch (ev.key) {
      case "ArrowDown": focus(items[(at + 1) % items.length]); break;
      case "ArrowUp": focus(items[(at - 1 + items.length) % items.length]); break;
      case "Home": focus(items[0]); break;
      case "End": focus(items[items.length - 1]); break;
      case "ArrowRight":
      case "Enter":
      case " ": {
        const wrap = subOf(focused);
        if (!wrap) {
          if (ev.key === "ArrowRight") break;
          return false; // Enter na zwykłej pozycji – kliknięcie przycisku
        }
        openSub(wrap);
        focus(levelItems(wrap.querySelector(":scope > .popup.sub"))[0]);
        break;
      }
      case "ArrowLeft":
      case "Escape": {
        const wrap = level !== root ? level.parentElement : null;
        if (wrap) {
          closeSub(wrap);
          wrap.querySelector(":scope > button").focus();
        } else if (ev.key === "Escape") closePopups();
        break;
      }
      default: {
        if (ev.key.length !== 1 || !/\S/.test(ev.key)) return false;
        const k = ev.key.toLocaleLowerCase(I18n.language);
        const order = [...items.slice(at + 1), ...items.slice(0, at + 1)];
        const hit = order.find((b) => b.textContent.trim().toLocaleLowerCase(I18n.language).startsWith(k));
        if (!hit) return false;
        focus(hit);
      }
    }
    ev.preventDefault();
    ev.stopImmediatePropagation();
    return true;
  }
  document.addEventListener("keydown", menuKey, true);
  /**
   * Telefon: przycisk „⋮” w wierszu (`into` – miejsce w wierszu, domyślnie sam wiersz) – widoczny odpowiednik
   * przytrzymania i prawego przycisku: wysyła do wiersza `contextmenu` w miejscu przycisku, więc otwiera to samo
   * menu (zasada „każdy gest ma widoczny odpowiednik”). Na komputerze nic nie dokłada. Zwraca wiersz.
   */
  function moreButton(row, into = row, label = tr("Więcej poleceń")) {
    if (!html.classList.contains("mobile") || !row || !into) return row;
    into.append(node(view`<button type="button" class="row-more" title=${label} aria-label=${label}
      @click=${(ev) => moreFire(ev, row)} @dblclick=${(ev) => ev.stopPropagation()}>⋮</button>`));
    return row;
  }
  /** Kliknięcie „⋮” (też z szablonów Lit: `@click=${(ev) => Hejka.moreFire(ev, wiersz)}`): `contextmenu` w wierszu. */
  function moreFire(ev, row) {
    ev.stopPropagation(); // ani wybór wiersza, ani zamknięcie otwieranego menu kliknięciem na dokumencie
    ev.preventDefault();
    const r = ev.currentTarget.getBoundingClientRect();
    const e = new MouseEvent("contextmenu", { bubbles: true, cancelable: true, clientX: r.left, clientY: r.bottom, button: 2 });
    e.hejkaHold = true;
    row.dispatchEvent(e);
  }
  function closePopups() {
    document.querySelectorAll(".popup.root").forEach((m) => m.remove());
    if (openSheet && openSheet.el.classList.contains("action-sheet")) closeSheet("popups");
  }

  /** Nagłówek obiektu w arkuszu akcji: awatar z ikoną stanu, nazwa, stan/adres, opis albo treść. */
  function objectHead({ jid = "", name = "", state = null, sub = "", desc = "" }) {
    const { nothing } = Lit;
    return touch.still(node(view`<div class="sheet-head object-head">${jid || state ? view`<span class="sheet-avatar-box">${avatarNode(jid, "avatar sheet-avatar")}${state
      ? stateDot(state, jid) : nothing}</span>` : nothing}<div class="sheet-title"><div class="sheet-name">${String(name)}</div>${sub
      ? view`<div class="sheet-sub">${String(sub)}</div>` : nothing}${desc
      ? view`<div class="sheet-desc">${String(desc).slice(0, 200)}</div>` : nothing}</div></div>`));
  }

  /**
   * Arkusz akcji (nowy interfejs telefonu, etap 13 C): te same pozycje co menu kontekstowe, podmenu rozwijane
   * w miejscu; nad listą nagłówek obiektu, rząd szybkich wyborów i siatka szybkich poleceń.
   */
  function actionSheet(items, { head, chips } = {}) {
    const quick = items.filter((it) => it && it.quick && !it.disabled && !it.sub).slice(0, 4);
    const list = [];
    for (const it of items) {
      if (quick.includes(it)) continue;
      if (!it && (!list.length || !list[list.length - 1])) continue; // bez kresek na początku i podwójnych
      list.push(it);
    }
    while (list.length && !list[list.length - 1]) list.pop();
    let sh = null;
    const run = (ev, it) => {
      ev.stopPropagation();
      if (sh) sh.close("pick");
      if (it.action) it.action();
    };
    const unfold = (ev) => { ev.stopPropagation(); ev.currentTarget.parentElement.classList.toggle("open"); };
    const item = (it) => {
      if (!it) return view`<hr>`;
      if (!it.sub) return menuButton(it, (ev) => run(ev, it));
      return view`<div class="sub-wrap">${menuButton(it, unfold)}<div class="menu-items sheet-list sub" role="menu">${it.sub.map(item)}</div></div>`;
    };
    // Szerokości kolumn przez właściwość – CSP nie dopuszcza atrybutu style.
    const columns = Lit.ref((el) => { if (el) el.style.gridTemplateColumns = `repeat(${Math.max(3, quick.length)}, 1fr)`; });
    const parts = view`${head ? objectHead(head) : Lit.nothing}
      ${chips && chips.length ? view`<div class="sheet-chips" role="group">${chips.map((c) => chipButton(c, run))}</div>` : Lit.nothing}
      ${quick.length ? view`<div class="sheet-quick" ${columns}>${quick.map((it) => view`<button type="button" @click=${(ev) => run(ev, it)}><span
        class="quick-icon" data-icon=${it.icon || Lit.nothing} aria-hidden="true"></span><span class="quick-label">${it.quickLabel || it.label}</span></button>`)}</div>` : Lit.nothing}
      ${list.length ? view`<div class="menu-items sheet-list" role="menu">${list.map(item)}</div>` : Lit.nothing}`;
    sh = sheet({ cls: "action-sheet", label: head && head.name ? String(head.name) : tr("Menu"), parts });
  }
  // Klik w arkuszu akcji (poza pozycją) go nie zamyka – zamyka tło albo wybór.
  document.addEventListener("click", (ev) => {
    if (!(ev.target instanceof Element && ev.target.closest(".touch-sheet"))) closePopups();
  });
  // Esc jak Wstecz: menu i każdy arkusz, także pytanie (= Anuluj).
  document.addEventListener("keydown", (ev) => {
    if (ev.key !== "Escape") return;
    closePopups();
    if (!ev.defaultPrevented) closeSheet("back");
  });
  window.addEventListener("blur", closePopups);

  // Arkusz od dołu (nowy interfejs telefonu, etap 13 B/C): przyciemnione tło, uchwyt, treść do ~85 % ekranu
  // z przewijaniem. Zamknięcie: dotknięcie tła, przeciągnięcie uchwytu w dół, Wstecz (najpierw rozwinięta
  // sekcja, potem arkusz), wybór pozycji. Jeden arkusz naraz. Buduje go tylko nowy interfejs (`touch-modern`).
  let openSheet = null;
  /**
   * `parts` – treść: elementy albo szablon Lit (nagłówek, rzędy, lista); `onClose(how)` – po zamknięciu; `cls` – klasa arkusza
   * (np. `menu-sheet`, `action-sheet`). Zwraca { el, close }.
   */
  function sheet({ cls = "", label = "", parts = [], onClose } = {}) {
    if (openSheet) openSheet.close("replaced");
    const layer = node(view`<div class="sheet-layer"><div class="sheet-scrim" aria-hidden="true"></div><div
      class=${`touch-sheet ${cls}`.trim()} role="dialog" aria-modal="true" aria-label=${label || Lit.nothing}><div class="sheet-handle"
      aria-hidden="true"></div><div class="sheet-body">${parts}</div></div></div>`);
    const [scrim, el] = layer.children;
    const [grip, body] = el.children;
    const me = { el, layer, close: null };
    let closed = false;
    me.close = (how = "close") => {
      if (closed) return;
      closed = true;
      if (openSheet === me) openSheet = null;
      const done = () => {
        layer.remove();
        if (onClose) onClose(how);
      };
      if (touch.reduced() || how === "replaced") done();
      else {
        layer.classList.add("closing");
        setTimeout(done, 160);
      }
    };
    scrim.addEventListener("click", (ev) => { ev.stopPropagation(); me.close("scrim"); });
    // Puste miejsca arkusza (nagłówek, zakładki, nagłówki sekcji) nie zamykają go; pozycje i polecenia – tak.
    el.addEventListener("click", (ev) => {
      if (!(ev.target instanceof Element) || !ev.target.closest("[data-action], [role=menuitem]:not(.has-sub)")) ev.stopPropagation();
    });
    // Przeciągnięcie w dół za uchwyt (albo nagłówek) zamyka arkusz.
    let height = 0;
    let scroll = null; // nagłówek przy przewiniętej treści albo ruchu w górę – zwykłe przewijanie
    const dragging = {
      move: (dy) => {
        if (!height) {
          height = el.offsetHeight || 1;
          el.getAnimations?.().forEach((a) => a.finish()); // wsuwanie arkusza nie nadpisuje położenia palca
        }
        const y = Math.max(0, dy);
        el.style.transform = `translateY(${y}px)`;
        scrim.style.opacity = String(Math.max(0, 1 - y / height));
      },
      end: (dy, v) => {
        const limit = Math.min(120, height / 3);
        const y = Math.max(0, dy);
        height = 0;
        if (v > 0.6 || (dy > limit && v > -0.3)) { me.close("drag"); return; }
        el.style.transform = "";
        scrim.style.opacity = "";
        if (y) touch.glide(el, `translateY(${y}px)`, "translateY(0)", { ms: 260, easing: "cubic-bezier(0.3, 1.3, 0.5, 1)" });
      },
    };
    touch.drag(grip, dragging);
    touch.drag(body, {
      from: ".sheet-head",
      move: (dy) => {
        if (scroll === null) scroll = dy < 0 || body.scrollTop > 0 ? body.scrollTop : -1;
        if (scroll >= 0) body.scrollTop = scroll - dy;
        else dragging.move(dy);
      },
      end: (dy, v) => {
        const sheetMoved = scroll !== null && scroll < 0;
        scroll = null;
        if (sheetMoved) dragging.end(dy, v);
      },
    });
    document.body.append(layer);
    openSheet = me;
    return me;
  }
  /** Zamyka otwarty arkusz; `true` – był otwarty. */
  function closeSheet(how = "close") {
    if (!openSheet) return false;
    openSheet.close(how);
    return true;
  }

  // Własne warstwy okna (np. panel uczestników rozmowy na telefonie): `fn()` zwraca `true`, gdy coś zamknęło.
  const backHandlers = [];
  const onBack = (fn) => { backHandlers.push(fn); };
  /** Wstecz (Android): zamyka menu, okno dialogowe albo warstwę strony; `false` – nie było czego. */
  function back() {
    // Arkusz: najpierw rozwinięta sekcja (podmenu w miejscu), potem cały arkusz.
    if (openSheet) {
      const subs = openSheet.el.querySelectorAll(".sub-menu.open, .sub-wrap.open");
      if (subs.length) subs[subs.length - 1].classList.remove("open");
      else closeSheet("back");
      return true;
    }
    const layer = document.querySelector(".popup.root, .menu.open, dialog[open]");
    if (!layer) return backHandlers.some((fn) => { try { return fn() === true; } catch { return false; } });
    if (layer.matches("dialog")) {
      // Nowy interfejs (etap 12d R1): Wstecz jak Esc – okno samo decyduje (pytanie = Anuluj, kreator – krok
      // wstecz); bez obsługi – zamknięcie.
      if (!touch.modern() || layer.dispatchEvent(new Event("cancel", { cancelable: true }))) layer.close();
    }
    else if (layer.matches(".menu")) {
      layer.classList.remove("open");
      const items = layer.querySelector(".menu-items");
      if (items) items.hidden = true;
    } else {
      // Zwykłe menu na telefonie: najpierw rozwinięte podmenu, potem menu.
      const subs = layer.querySelectorAll(".sub-wrap.open");
      if (subs.length) subs[subs.length - 1].classList.remove("open");
      else closePopups();
    }
    return true;
  }

  const pad = (n) => String(n).padStart(2, "0");
  const time = (secs) => {
    const d = new Date(secs * 1000);
    return `${pad(d.getHours())}:${pad(d.getMinutes())}:${pad(d.getSeconds())}`;
  };
  /** „Dzisiaj”, „Wczoraj” albo dd.mm.rrrr (na podstawie AQQ-RS app/src/lib.rs `when`, MIT). */
  const smartDate = (secs) => {
    const d = new Date(secs * 1000);
    const day = (x) => new Date(x.getFullYear(), x.getMonth(), x.getDate()).getTime();
    const days = Math.round((day(new Date()) - day(d)) / 86400000);
    if (days === 0) return tr("Dzisiaj");
    if (days === 1) return tr("Wczoraj");
    return `${pad(d.getDate())}.${pad(d.getMonth() + 1)}.${d.getFullYear()}`;
  };

  // Błąd skryptu okna – komunikat zamiast cichej awarii (okno działa dalej).
  window.addEventListener("error", (ev) => {
    // Komunikat przeglądarki, nie błąd: obserwator rozmiaru (np. lista rysująca porcje wierszy) zmienił
    // układ i część powiadomień przeszła na następną klatkę.
    if (/^ResizeObserver loop/.test(ev.message || "")) return;
    notice(tr("Błąd okna: {message}", { message: ev.message }));
  });
  window.addEventListener("unhandledrejection", (ev) => notice(tr("Błąd okna: {error}", { error: ev.reason })));

  // ---------------------------------------------------------------- skórka
  // Zmienne `--hk-*` na :root i arkusz konstruowany (CSP okien nie pozwala na <style>).
  // Rdzeń sprawdził skórkę: nazwy i wartości zmiennych, arkusz bez @import i adresów z sieci.
  // Wygląd systemowy: arkusz system.css działa tylko przy <html data-hk-appearance="system">; ostatni stan
  // zapamiętany w localStorage, żeby okno nie mignęło skórką przed odpowiedzią rdzenia.
  const html = document.documentElement;
  const systemLink = document.createElement("link");
  systemLink.rel = "stylesheet";
  systemLink.href = "system.css";
  document.head.append(systemLink);
  const FLUENT = ["mica", "acrylic", "mica-alt", "blur"]; // blur – rozmycie tła na Linuksie
  function setAppearance(system, fluent) {
    if (system) html.dataset.hkAppearance = "system"; else delete html.dataset.hkAppearance;
    if (system && FLUENT.includes(fluent)) html.dataset.hkFluent = fluent; else delete html.dataset.hkFluent;
  }
  // Barwy systemu (rdzeń: `system_colors.rs`) jako zmienne `--sys-*` na <html>: używa ich system.css i podgląd
  // w Ustawieniach. Paletę wybiera motyw systemu; `scheme` – motyw podanych teł, gdy system zna tylko bieżący.
  const SYS_COLORS = ["accent", "accent_fg", "accent_text", "bg", "bar", "fg", "border"];
  const darkQuery = matchMedia("(prefers-color-scheme: dark)");
  const forcedQuery = matchMedia("(forced-colors: active)");
  let sysColors = null;
  let sysStyle = "";
  const SYS_STYLES = ["breeze", "adwaita", "fluent", "material"];
  /** Rozmiar czcionki systemu względem 12 px programu (`--hk-fs`); `font: menu` podaje silnik okna. */
  function systemFontScale() {
    const probe = document.createElement("span");
    probe.hidden = true;
    probe.style.font = "menu";
    html.append(probe);
    const px = parseFloat(getComputedStyle(probe).fontSize);
    probe.remove();
    return px > 0 ? Math.min(1.4, Math.max(0.9, px / 12)) : 1;
  }
  function applySystemColors() {
    const c = sysColors || {};
    // Duży kontrast – tylko kolory systemowe CSS.
    const p = (!forcedQuery.matches && (darkQuery.matches ? c.dark : c.light)) || {};
    for (const key of SYS_COLORS) {
      const name = `--sys-${key.replace("_", "-")}`;
      if (/^#[0-9a-f]{6}$/.test(p[key] || "")) html.style.setProperty(name, p[key]);
      else html.style.removeProperty(name);
    }
    const system = html.dataset.hkAppearance === "system";
    html.toggleAttribute("data-hk-syspalette", system && !!p.bg);
    html.toggleAttribute("data-hk-sysaccent", system && !!p.accent);
    // Styl kontrolek systemu; przy dużym kontraście zostają natywne.
    if (system && !forcedQuery.matches && SYS_STYLES.includes(sysStyle)) html.dataset.hkStyle = sysStyle;
    else delete html.dataset.hkStyle;
    // Telefon powiększa tekst sam (textZoom WebView).
    if (system && !html.classList.contains("mobile")) html.style.setProperty("--hk-fs", String(systemFontScale()));
    else html.style.removeProperty("--hk-fs");
    html.style.colorScheme = system && p.bg && ["light", "dark"].includes(c.scheme) ? c.scheme : "";
  }
  for (const q of [darkQuery, forcedQuery]) q.addEventListener("change", applySystemColors);
  // Nowy interfejs telefonu (etap 13, eksperyment – `settings.touch`): klasa `touch-modern` na <html> tylko
  // na telefonie (`mobile`) przy włączonej opcji; pasek widoków na dole albo u góry, gesty przesuwania.
  // Wyłączony – telefon wygląda i działa jak przed etapem 13; na komputerze klasy nie ma nigdy.
  function applyTouch(t) {
    const on = html.classList.contains("mobile") && !!t && t.modern === true;
    html.classList.toggle("touch-modern", on);
    if (on) {
      html.dataset.hkTouchBar = t.bottom_bar === false ? "top" : "bottom";
      html.dataset.hkSwipes = t.swipes === false ? "off" : "on";
    } else {
      delete html.dataset.hkTouchBar;
      delete html.dataset.hkSwipes;
    }
  }
  // Telefon: niski ekran (klawiatura przy dzielonym ekranie albo poziomo) – `data-hk-low` na <html>; okna chowają
  // wtedy paski (tytuł widoku, zakładki, narzędzia), żeby pole pisania i „Wyślij” zostały nad klawiaturą.
  const LOW_PX = 320;
  function checkLow() {
    const hgt = window.visualViewport ? window.visualViewport.height : innerHeight;
    if (hgt > 0 && hgt < LOW_PX) html.dataset.hkLow = "";
    else delete html.dataset.hkLow;
  }
  if (html.classList.contains("mobile")) {
    addEventListener("resize", checkLow);
    if (window.visualViewport) window.visualViewport.addEventListener("resize", checkLow);
    checkLow();
  }
  try {
    const saved = JSON.parse(localStorage.getItem("hk-appearance") || "null");
    if (saved) setAppearance(saved.system === true, saved.fluent);
    if (saved && saved.main_style === "compact") html.dataset.hkMainStyle = "compact";
    if (saved) applyTouch(saved.touch);
  } catch { /* brak zapisu – skórka */ }

  let skinSheet = null;
  let skinVars = [];
  let iconSheet = null;
  let iconVars = [];
  /** Stan (`data-status`) → ikona stanu z kontraktu. */
  const STATE_ICONS = {
    available: "state-available", chatty: "state-chatty", away: "state-away",
    extended_away: "state-extended-away", busy: "state-busy", unavailable: "state-unavailable",
    invisible: "state-unavailable",
    unknown: "state-unknown", connecting: "state-connecting", unread: "state-unread",
  };
  const ICON_NAME = /^[a-z0-9-]{1,48}$/;
  const ICON_URL = /^data:image\/(png|gif|svg\+xml);base64,[A-Za-z0-9+/=]+$/;
  // Ikony GIF ze skórki: przy wyłączonych animacjach (opcja albo ustawienie systemu) – pierwsza klatka.
  let iconStills = {};
  const lessMotion = typeof matchMedia === "function" ? matchMedia("(prefers-reduced-motion: reduce)") : null;
  /** Adres obrazka ikony (programu albo dodatku) do pokazania: ruchomy GIF albo jego pierwsza klatka. */
  function iconUrl(url) {
    if (!url || !url.startsWith("data:image/gif")) return url;
    const still = html.dataset.hkOptAnimations === "off" || (lessMotion && lessMotion.matches);
    return still && Object.hasOwn(iconStills, url) ? iconStills[url] : url;
  }

  // Ikony (wbudowane albo ze skórki; rdzeń sprawdził pliki): zmienne --hk-icon-<nazwa> i reguły –
  // element z atrybutem data-icon dostaje ikonę w ::before (kolorowe – obrazek, jednobarwne – maska w kolorze
  // tekstu), kropka stanu – ikonę stanu. Z atrybutem data-glyph (kolorowe tło) i w kółkach rozmowy: jednobarwny
  // znak `--hk-glyph-<nazwa>` jako maska, a gdy go nie ma (ikona skórki) – ikona. Nazwa i adres jeszcze raz
  // sprawdzane, bo trafiają do tekstu arkusza.
  // Duży PNG skórki ma też wersję `small` – do 150% skali; po zmianie skali ekranu ikony wybierane są ponownie.
  let iconList = [];
  const denseScreen = typeof matchMedia === "function" ? matchMedia("(min-resolution: 1.6dppx)") : null;
  denseScreen?.addEventListener?.("change", () => { if (iconList.some((i) => i.small)) applyIcons(iconList); });
  function applyIcons(icons) {
    iconList = icons;
    const small = (i) => (i.small && denseScreen && !denseScreen.matches ? i.small : i.url);
    const root = document.documentElement.style;
    for (const name of iconVars) root.removeProperty(name);
    iconVars = [];
    const rules = [];
    const have = new Set();
    icons = icons.map((i) => ({ ...i, url: iconUrl(small(i)) })).filter((i) => ICON_NAME.test(i.name) && ICON_URL.test(i.url));
    for (const i of icons) {
      const v = `--hk-icon-${i.name}`;
      root.setProperty(v, `url("${i.url}")`);
      iconVars.push(v);
      have.add(i.name);
      const sel = `[data-icon="${i.name}"]::before`;
      rules.push(i.mask
        ? `${sel} { background-color: currentColor; -webkit-mask-image: var(${v}); mask-image: var(${v}); }`
        : `${sel} { background-image: var(${v}); }`);
      if (i.mask) {
        rules.push(`img.icon-mask[data-hk-icon="${i.name}"] { background-color: currentColor; `
          + `-webkit-mask: var(${v}) center / contain no-repeat; mask: var(${v}) center / contain no-repeat; }`);
      }
      const glyph = ICON_URL.test(i.glyph || "") ? i.glyph : null;
      const g = `--hk-glyph-${i.name}`;
      root.setProperty(g, `url("${glyph || i.url}")`);
      iconVars.push(g);
      if (glyph) {
        rules.push(`[data-glyph]${sel} { background: currentColor; -webkit-mask-image: var(${g}); mask-image: var(${g}); }`);
      }
    }
    for (const [status, name] of Object.entries(STATE_ICONS)) {
      if (!have.has(name)) continue;
      rules.push(`.status-dot[data-status="${status}"] { background: var(--hk-icon-${name}) center / contain no-repeat; `
        + "border: 0; border-radius: 0; box-shadow: none; }");
    }
    iconSheet.replaceSync(rules.join("\n"));
    // Obrazki z data-hk-icon (pasek widoków) – adres z zestawu skórki albo wbudowanego.
    iconUrls = new Map(icons.map((i) => [i.name, i.mask ? "" : i.url]));
    refreshIcons();
  }
  let iconUrls = new Map();
  // Jednobarwna ikona jako <img> byłaby zawsze czarna – pusty obrazek, a rysunek z maski w kolorze tekstu.
  const NO_IMAGE = "data:image/gif;base64,R0lGODlhAQABAIAAAAAAAP///yH5BAEAAAAALAAAAAABAAEAAAIBRAA7";
  /** Obrazki z data-hk-icon (także dobudowane później, np. dolny pasek telefonu) – adres z zestawu. */
  function refreshIcons() {
    for (const img of document.querySelectorAll("img[data-hk-icon]")) {
      const found = iconUrls.get(img.dataset.hkIcon);
      const url = found === "" ? NO_IMAGE : found;
      img.classList.toggle("icon-mask", found === "");
      if (url && img.getAttribute("src") !== url) img.src = url;
    }
  }
  let skinReadyResolve;
  const skinReady = new Promise((r) => { skinReadyResolve = r; });
  // Ostatni styl okna (skórka z rdzenia) w pamięci przeglądarki – nakładany od razu przy wczytaniu strony,
  // zanim rdzeń odpowie; inaczej nowe okno rysowało się przez chwilę bez skórki (pomiar 2026-12-10).
  // Klucz – rodzaj okna (ramka i cień zależą od okna). Odpowiedź rdzenia zawsze wygrywa: inna niż
  // zapamiętana – nakładana i zapisywana. Bardzo duże skórki (obrazki) – bez zapamiętania.
  const SKIN_CACHE = `hk-skin-style:${html.dataset.hkWindow || location.pathname}`;
  const SKIN_CACHE_MAX = 1 << 20;
  let skinCached = null;
  function rememberStyle(json) {
    if (json.length > SKIN_CACHE_MAX) {
      try { localStorage.removeItem(SKIN_CACHE); } catch { /* bez pamięci */ }
      return;
    }
    try {
      localStorage.setItem(SKIN_CACHE, json);
    } catch {
      // Brak miejsca (kilka dużych skórek) – zapamiętane style innych okien odpadają, druga próba.
      try {
        for (const k of Object.keys(localStorage)) if (k.startsWith("hk-skin-style:")) localStorage.removeItem(k);
        localStorage.setItem(SKIN_CACHE, json);
      } catch { /* bez pamięci */ }
    }
  }
  async function applySkin() {
    let style;
    let json;
    try {
      style = await invoke("skin_style");
      json = JSON.stringify(style);
    } catch {
      skinReadyResolve();
      return;
    }
    // Błędy skórki (szablon uszkodzony na dysku – zastąpiony wbudowanym) – komunikat w oknie listy.
    if (html.dataset.hkWindow === "list") for (const p of style.problems || []) notice(p);
    if (json !== skinCached) {
      useStyle(style);
      skinCached = json;
      rememberStyle(json);
    }
    performance.mark("hk-skin"); // pomiar: skórka nałożona (target/perf)
    skinReadyResolve();
    for (const fn of templateListeners) {
      try { fn(); } catch (e) { notice(tr("Błąd okna: {error}", { error: e })); }
    }
  }
  /** Nakłada styl okna (odpowiedź `skin_style`): zmienne, arkusze, ikony, szablony, opcje, ramka. */
  function useStyle(style) {
    tpl.skin = style.templates || {};
    tpl.builtin = style.builtin_templates || {};
    const system = style.system === true;
    const effect = style.blur ? "blur" : style.fluent;
    setAppearance(system, effect);
    sysColors = style.system_colors;
    sysStyle = style.system_style;
    applySystemColors();
    // Styl okna głównego i układ menu kompaktowego (okno listy; arkusze i main.js czytają atrybuty).
    html.dataset.hkMainStyle = style.main_style === "compact" ? "compact" : "normal";
    // (hybrid – niżej, po ramce)
    html.dataset.hkCompactMenu = style.compact_menu === "submenus" ? "submenus" : "tabs";
    // Opcje skórki (skin.options) – data-hk-skin-<id>="on|off|<wybór>"; nazwy i wartości sprawdził rdzeń,
    // tu jeszcze raz (trafiają do nazwy atrybutu).
    for (const a of [...html.attributes]) if (a.name.startsWith("data-hk-skin-")) html.removeAttribute(a.name);
    for (const [id, v] of Object.entries(style.skin_values || {})) {
      if (/^[a-z][a-z0-9-]{0,31}$/.test(id) && /^[a-z][a-z0-9-]{0,31}$/.test(v)) html.setAttribute(`data-hk-skin-${id}`, v);
    }
    // Opcje „Dostosuj wygląd” (lista, okno rozmowy, efekty) – arkusze programu i skórki czytają atrybuty.
    const o = style.options || {};
    // Kształt awatarów: wybór użytkownika albo skórki (skin.avatar); kwadrat albo koło, zawsze 1:1 (main.css).
    const shape = ["square", "circle"].includes(o.avatar_shape) ? o.avatar_shape : "skin";
    html.dataset.hkAvatar = (shape === "skin" ? style.skin_avatar : shape) === "circle" ? "circle" : "square";
    const onOff = (v) => (v === false ? "off" : "on");
    const mode = (on, selectedOnly) => (on === false ? "off" : selectedOnly === false ? "always" : "selected");
    Object.assign(html.dataset, {
      hkOptAvatars: mode(o.avatars, o.avatars_selected_only),
      hkOptEmptyAvatars: o.hide_empty_avatars ? "hide" : "show",
      hkOptAvatarShape: shape,
      hkOptJid: mode(o.jid, o.jid_selected_only),
      hkOptHeader: onOff(o.account_header),
      hkOptContactsButton: onOff(o.contacts_button),
      hkOptChatStatusbar: onOff(o.chat_statusbar),
      hkOptChatTabList: onOff(o.chat_tab_list),
      hkOptEffects: onOff(o.effects),
      hkOptGlow: onOff(o.glow),
      hkOptAnimations: onOff(o.animations),
    });
    applyTouch(style.touch);
    try {
      localStorage.setItem("hk-appearance", JSON.stringify({ system, fluent: effect,
        main_style: style.main_style, touch: style.touch }));
    } catch { /* bez zapamiętania */ }
    const root = document.documentElement.style;
    for (const name of skinVars) root.removeProperty(name);
    skinVars = style.variables.map(([name]) => name);
    // Margines cienia ustawia program (rozmiar okna liczy rdzeń) – skórka go nie nadpisze.
    for (const [name, value] of style.variables) if (!["--hk-sh", "--hk-frame-shadow", "--hk-fs"].includes(name)) root.setProperty(name, value);
    if (!skinSheet) {
      // Ikony przed arkuszem skórki – skórka może nadpisać ich reguły.
      iconSheet = new CSSStyleSheet();
      skinSheet = new CSSStyleSheet();
      document.adoptedStyleSheets = [...document.adoptedStyleSheets, iconSheet, skinSheet];
    }
    iconStills = style.skin_stills || {};
    applyIcons(style.icons || []);
    try {
      skinSheet.replaceSync(style.css);
    } catch {
      skinSheet.replaceSync("");
    }
    applySkeleton();
    // Styl Hybrydowy rdzeń daje tylko z własną ramką (przyciski w pasku tytułu).
    if (style.main_style === "hybrid") html.dataset.hkMainStyle = "hybrid";
    applyFrame(style.frame || null);
    // Przezroczysta ramka (skin.frame_transparent) – tylko przy własnej ramce tego okna.
    // Bez kompozytora okien (Linux) przezroczyste miejsca byłyby czarne – wtedy zwykła ramka.
    if (style.frame && style.skin_frame_transparent === true && style.transparent_ok !== false
      && html.dataset.hkFrame !== undefined) html.dataset.hkTransparent = "";
    else delete html.dataset.hkTransparent;
    // Cień ramki: okno jest o niego większe z każdej strony (rdzeń), ramka leży o tyle do środka (--hk-sh).
    const shadow = Number.isInteger(style.frame_shadow) && style.frame_shadow > 0 && style.frame_shadow <= 32
      && html.dataset.hkTransparent !== undefined ? style.frame_shadow : 0;
    if (shadow) {
      html.dataset.hkShadow = "";
      html.style.setProperty("--hk-frame-shadow", `${shadow}px`);
    } else {
      delete html.dataset.hkShadow;
      html.style.removeProperty("--hk-frame-shadow");
    }
    frame.round = html.dataset.hkFrame !== undefined && html.dataset.hkTransparent === undefined && style.transparent_ok !== false;
    frameRound();
  }

  /** Zaokrąglone rogi nieprzezroczystej ramki (main.css, `data-hk-rounded`): kolor tła <html> według skórki przechodzi
   * do `--hk-frame-fill`. Liczony od nowa po zmianie skórki i aktywności okna (skórka może mieć inne tło nieaktywnego). */
  function frameRound() {
    delete html.dataset.hkRounded;
    if (!frame.round) return html.style.removeProperty("--hk-frame-fill");
    const css = getComputedStyle(html);
    const [color, image] = [css.backgroundColor, css.backgroundImage];
    html.style.setProperty("--hk-frame-fill", color);
    html.dataset.hkRounded = image === "none" ? "flat" : "image";
  }

  // ---------------------------------------------------------------- własna ramka okna
  // Skórka z `skin.frame` (i opcja „Własna ramka okien”): rdzeń zdejmuje ramkę systemu, a okno rysuje pasek
  // tytułu – ikona, tytuł, przyciski według wzoru okna (rdzeń: `platform::frame_of`), strefy zmiany rozmiaru.
  // Wzór: ramka kompozycji AQQ 3.0; kod na podstawie AQQ-RS (app/ui/skin.js – pasek, przeciąganie, strefy), MIT.
  // Przeciąganie i dwuklik (maksymalizacja) – `data-tauri-drag-region`; uprawnienia – app/capabilities/frame.json.
  const frame = { key: null, unlisten: [], icon: null, tabsMark: null, round: false };
  // Tytuł paska idzie za tytułem okna: setTitle() okien zmienia też <title>.
  try {
    const W = window.__TAURI__.window.Window;
    const setTitle = W && W.prototype.setTitle;
    if (setTitle) {
      W.prototype.setTitle = function (t) {
        document.title = String(t);
        return setTitle.call(this, t);
      };
    }
  } catch { /* bez paska tytułu nic nie tracimy */ }

  function frameTitle() {
    const t = document.getElementById("titlebar-title");
    if (t) t.textContent = document.title;
  }
  new MutationObserver(frameTitle).observe(document.head, { subtree: true, childList: true, characterData: true });

  /** Ikona okna w pasku tytułu: stan (`data-status`) – okno główne własny, rozmowa rozmówcy. */
  function setFrameIcon(status) {
    frame.icon = typeof status === "string" && status ? status : null;
    const el = document.getElementById("titlebar-icon");
    if (!el) return;
    el.hidden = !frame.icon;
    if (frame.icon) el.dataset.status = frame.icon;
  }

  const frameButton = (id, label, icon, run) => view`<button type="button" id=${id} title=${label} aria-label=${label} data-icon=${icon} data-glyph
    @mousedown=${(ev) => ev.stopPropagation()} @click=${(ev) => { ev.stopPropagation(); run(); }}></button>`;

  async function frameMaximized(win) {
    let m = false;
    try { m = await win.isMaximized(); } catch { /* bez stanu */ }
    // Okno przyklejone do krawędzi ekranu wygląda jak zmaksymalizowane, ale da się zmieniać jego rozmiar.
    if (m || frame.tiled) html.dataset.hkMaximized = ""; else delete html.dataset.hkMaximized;
    if (!m && frame.tiled) html.dataset.hkTiled = ""; else delete html.dataset.hkTiled;
    const max = document.getElementById("titlebar-max");
    if (max) {
      max.dataset.icon = m ? "frame-restore" : "frame-maximize";
      max.title = m ? tr("Przywróć") : tr("Maksymalizuj");
    }
  }

  /** Przyciski widoków okna głównego w pasku tytułu (styl Hybrydowy) albo z powrotem na miejscu. */
  function frameTools() {
    const tabs = document.getElementById("tabs");
    const tools = document.getElementById("titlebar-tools");
    if (html.dataset.hkWindow !== "list" || !tabs) return;
    if (tools && html.dataset.hkMainStyle === "hybrid") {
      if (tabs.parentNode === tools) return;
      frame.tabsMark = document.createComment("hk-tabs");
      tabs.before(frame.tabsMark);
      tools.append(tabs);
    } else if (frame.tabsMark) {
      frame.tabsMark.replaceWith(tabs);
      frame.tabsMark = null;
    }
  }

  function applyFrame(f) {
    try {
      buildFrame(f);
    } catch (e) {
      // Pasek się nie zbudował – bez niego okna nie dałoby się przesunąć: ramka systemu.
      document.getElementById("titlebar")?.remove();
      document.getElementById("frame-bg")?.remove();
      for (const a of ["hkFrame", "hkActive", "hkMaximized", "hkTiled", "hkTransparent", "hkShadow", "hkRounded"]) delete html.dataset[a];
      invoke("frame_failed").catch(() => {});
      notice(tr("Ramka skórki: {error}", { error: e }));
    }
  }

  function buildFrame(f) {
    const key = f ? JSON.stringify(f) : "";
    if (key === frame.key) return frameTools();
    // Przebudowa: najpierw przyciski widoków wracają na miejsce, potem stary pasek znika.
    if (frame.tabsMark) {
      frame.tabsMark.replaceWith(document.getElementById("tabs"));
      frame.tabsMark = null;
    }
    document.getElementById("titlebar")?.remove();
    document.getElementById("frame-bg")?.remove();
    document.querySelectorAll(".resize-edge").forEach((e) => e.remove());
    frame.unlisten.splice(0).forEach((u) => { try { u(); } catch { /* okno zamknięte */ } });
    frame.key = key;
    for (const a of ["hkFrame", "hkActive", "hkMaximized", "hkTiled"]) delete html.dataset[a];
    if (!f) return;
    let win;
    try {
      win = window.__TAURI__.window.getCurrentWindow();
    } catch {
      return; // bez okna – bez paska (rdzeń przywróci ramkę systemu przy następnej zmianie)
    }
    html.dataset.hkFrame = "";
    html.dataset.hkActive = String(document.hasFocus());
    // Okna dialogowe wzoru (bsDialog) – bez ikony.
    const withIcon = f.resizable || f.minimizable;
    // Tło ramki pod treścią (skórka z przezroczystą ramką rysuje na nim szkło, zaokrąglenia; wzór: AQQ-RS).
    document.body.prepend(node(view`<div id="frame-bg" aria-hidden="true"></div>`), node(view`<div id="titlebar" data-tauri-drag-region>
      ${withIcon ? view`<span id="titlebar-icon" class="status-dot" hidden data-tauri-drag-region></span>` : Lit.nothing}<span
        id="titlebar-title" data-tauri-drag-region></span>
      <div id="titlebar-tools"></div>
      <div id="titlebar-buttons">${f.minimizable ? frameButton("titlebar-min", tr("Minimalizuj"), "frame-minimize", () => win.minimize()) : Lit.nothing}${f.maximizable
        ? frameButton("titlebar-max", tr("Maksymalizuj"), "frame-maximize", () => win.toggleMaximize()) : Lit.nothing}${frameButton("titlebar-close", tr("Zamknij"), "close", () => win.close())}</div>
    </div>`));
    frameTitle();
    setFrameIcon(frame.icon);
    if (f.resizable) {
      for (const dir of ["North", "South", "West", "East", "NorthWest", "NorthEast", "SouthWest", "SouthEast"]) {
        const resize = (e) => {
          if (e.button !== 0) return;
          e.preventDefault();
          win.startResizeDragging(dir).catch(() => {});
        };
        document.body.append(node(view`<div class="resize-edge" data-dir=${dir} @mousedown=${resize}></div>`));
      }
    }
    frameTools();
    frameMaximized(win);
    win.listen("frame-tiled", (ev) => { frame.tiled = ev.payload === true; frameMaximized(win); })
      .then((u) => frame.unlisten.push(u)).catch(() => {});
    win.onResized(() => frameMaximized(win)).then((u) => frame.unlisten.push(u)).catch(() => {});
    win.onFocusChanged((ev) => { html.dataset.hkActive = String(ev.payload === true); frameRound(); })
      .then((u) => frame.unlisten.push(u)).catch(() => {});
  }

  // ---------------------------------------------------------------- szablony skórki
  // Rdzeń przysyła sprawdzone drzewa szablonów (hejka-theme::template): element {e, a, c}, tekst {t},
  // miejsce {s}; kawałek tekstu to napis albo znacznik {m}. DOM powstaje tylko przez createElement,
  // setAttribute i węzły tekstowe – wartości znaczników są zawsze tekstem. Wzór podziału na szkielet
  // i fragmenty – kompozycje AQQ-RS (Contacts/Body.htm, Item.htm, Message/in.htm…), MIT.
  const tpl = { skin: {}, builtin: {} };
  const templateListeners = [];

  /** `text` – kawałki stałe to tekst dla użytkownika (tłumaczony), nie klasa ani inny atrybut. */
  function piecesText(pieces, values, text) {
    return pieces.map((p) => (typeof p !== "string" ? String(values[p.m] ?? "") : text ? I18n.trHtml(p) : p)).join("");
  }

  function slotNodes(v) {
    if (v === undefined || v === null || v === false) return [];
    if (Array.isArray(v)) return v.flatMap(slotNodes);
    return [v instanceof Node ? v : document.createTextNode(String(v))];
  }

  function buildTree(node, ctx) {
    if (node.s !== undefined) return slotNodes(ctx.slots[node.s]);
    if (node.t !== undefined) return [document.createTextNode(piecesText(node.t, ctx.values, true))];
    const el = document.createElement(node.e);
    for (const [name, pieces] of node.a || []) el.setAttribute(name, piecesText(pieces, ctx.values, I18n.ATTRIBUTES.includes(name)));
    const action = el.getAttribute("data-hk-action");
    if (action && ctx.actions[action]) {
      el.addEventListener("click", (ev) => { ev.stopPropagation(); ctx.actions[action](ev); });
    }
    for (const child of node.c || []) el.append(...buildTree(child, ctx));
    return [el];
  }

  /**
   * Fragment ze szablonu: pierwsza nazwa z `names`, którą ma skórka albo program (rezerwy kolejno, np.
   * ["contact-selected", "contact"]). Do elementu głównego program dokłada klasy `cls`, atrybuty `data`
   * i zdarzenia `on`; `actions` obsługują `data-hk-action`. Błąd budowy – szablon wbudowany.
   */
  function fragment(names, { values = {}, slots = {}, cls = "", data = {}, on = {}, actions = {} } = {}) {
    const ctx = { values, slots, actions };
    const finish = (el) => {
      if (cls) el.classList.add(...cls.split(" ").filter(Boolean));
      Object.assign(el.dataset, data);
      for (const [ev, fn] of Object.entries(on)) if (fn) el.addEventListener(ev === "open" ? openEvent() : ev, fn);
      return el;
    };
    for (const name of [].concat(names)) {
      const own = tpl.skin[name];
      const base = tpl.builtin[name];
      for (const tree of [own, base]) {
        if (!tree) continue;
        try {
          const [el] = buildTree(tree, ctx);
          return finish(el);
        } catch (e) {
          if (tree === own) console.warn(`szablon ${name}:`, e);
        }
      }
    }
    return finish(document.createElement("div"));
  }

  /**
   * Hook okna wtyczki (od 0.9.20): szablon skórki albo wtyczki (`trees` – po kolei, pierwszy dobry) jako węzeł,
   * który Lit wstawia w miejsce wiersza albo bloku. Ten sam węzeł zostaje do zmiany szablonu albo wartości, więc
   * animacje i fokus przeżywają odświeżenie widoku; miejsca (`slots`: nazwa → szablon Lit) rysują się co raz.
   * `null` – żadnego szablonu.
   */
  function hook(cache, key, trees, { values = {}, slots = {}, actions = {} } = {}) {
    const list = trees.filter(Boolean);
    const sig = JSON.stringify(values);
    let k = cache.get(key);
    if (!k || k.sig !== sig || k.trees.length !== list.length || k.trees.some((t, i) => t !== list[i])) {
      k = null;
      for (const tree of list) {
        const next = { sig, trees: list, slots: {}, actions, el: null };
        const boxes = Object.fromEntries(Object.keys(slots).map((name) => [name, h("span", { class: "hk-slot", "data-slot": name })]));
        const run = {};
        for (const name of ["select", "menu", "toggle", "open"]) run[name] = (ev) => next.actions[name] && next.actions[name](ev);
        try {
          [next.el] = buildTree(tree, { values, slots: boxes, actions: run });
        } catch (e) {
          console.warn(`hook ${key}:`, e);
          continue;
        }
        for (const el of [next.el, ...next.el.querySelectorAll("[data-hk-action]")]) {
          if (!el.hasAttribute("data-hk-action")) continue;
          el.setAttribute("role", "button");
          el.tabIndex = 0;
          el.addEventListener("keydown", (ev) => {
            if (ev.key === "Enter" && ev.target === el) { ev.preventDefault(); ev.stopPropagation(); el.click(); }
          });
        }
        for (const [name, box] of Object.entries(boxes)) if (next.el.contains(box)) next.slots[name] = box;
        k = next;
        break;
      }
      if (!k) return null;
      if (cache.size > 1000) cache.clear();
      cache.set(key, k);
    }
    k.actions = actions;
    for (const [name, box] of Object.entries(k.slots)) Lit.render(slots[name] ?? Lit.nothing, box);
    return k.el;
  }

  // Arkusze okien wtyczek (rdzeń nałożył zasięg wtyczki): domyślny przed arkuszem skórki, skórki – po nim.
  let pluginSheets = null;
  function setPluginStyles(css, skinCss) {
    if (!pluginSheets) {
      pluginSheets = [new CSSStyleSheet(), new CSSStyleSheet()];
      const own = [...document.adoptedStyleSheets];
      const at = own.indexOf(skinSheet);
      own.splice(at < 0 ? 0 : at, 0, pluginSheets[0]);
      document.adoptedStyleSheets = [...own, pluginSheets[1]];
    }
    [css, skinCss].forEach((text, i) => {
      try { pluginSheets[i].replaceSync(text); } catch { pluginSheets[i].replaceSync(""); }
    });
  }

  /** Czy skórka (nie program) ma szablon – np. kolejne wiadomości scalane tylko wtedy. */
  const hasTemplate = (name) => Boolean(tpl.skin[name] || tpl.builtin[name]);

  /** Wywoływane po każdej zmianie skórki (szablony mogły się zmienić – okno buduje listę od nowa). */
  const onTemplates = (fn) => templateListeners.push(fn);

  // Szkielet okna ze skórki: elementy programu (miejsca) przenoszone do szkieletu; w miejscu, z którego
  // wyszły, zostaje znacznik-komentarz, dzięki któremu wracają, gdy skórka się zmieni.
  let skeleton = null; // { name, slots: {nazwa: element}, marks: Map, root, hidden: [] }
  /**
   * `fallback` – miejsca nieobowiązkowe, gdy skórka ich nie ma: {miejsce: miejsce, za którym program je wstawia}
   * albo {miejsce: {before: miejsce}} – przed wskazanym.
   */
  function defineSkeleton(name, slots, fallback = {}) {
    const marks = new Map();
    for (const el of Object.values(slots)) {
      const mark = document.createComment("hk-slot");
      el.before(mark);
      marks.set(el, mark);
    }
    skeleton = { name, slots, fallback, marks, root: null, hidden: [] };
    applySkeleton();
  }

  function revertSkeleton() {
    if (!skeleton || !skeleton.root) return;
    for (const [el, mark] of skeleton.marks) mark.after(el);
    for (const el of skeleton.hidden) el.hidden = false;
    skeleton.hidden = [];
    skeleton.root.remove();
    skeleton.root = null;
    delete html.dataset.hkSkeleton;
  }

  function applySkeleton() {
    if (!skeleton) return;
    revertSkeleton();
    const tree = tpl.skin[skeleton.name];
    if (!tree) return;
    try {
      const [root] = buildTree(tree, { values: {}, slots: skeleton.slots, actions: {} });
      root.classList.add("skeleton");
      // Korzeń w miejscu pierwszego elementu programu na poziomie <body>.
      let first = [...skeleton.marks.values()][0];
      while (first.parentNode !== document.body) first = first.parentNode;
      document.body.insertBefore(root, first);
      skeleton.root = root;
      // Miejsce nieobowiązkowe, którego skórka nie ma (element został przy znaczniku) – za wskazanym.
      for (const [slot, where] of Object.entries(skeleton.fallback)) {
        const el = skeleton.slots[slot];
        const before = typeof where === "object" && where !== null;
        const anchor = skeleton.slots[before ? where.before : where];
        if (!el || !anchor || el.previousSibling !== skeleton.marks.get(el) || !root.contains(anchor)) continue;
        if (before) anchor.before(el);
        else anchor.after(el);
      }
      // Pojemniki programu, z których wszystko wyjęto (np. #top, #bottom), znikają.
      for (const mark of skeleton.marks.values()) {
        const box = mark.parentNode;
        if (box !== document.body && !box.hidden && !box.firstElementChild) {
          box.hidden = true;
          skeleton.hidden.push(box);
        }
      }
      html.dataset.hkSkeleton = skeleton.name;
    } catch (e) {
      revertSkeleton();
      notice(tr("Szkielet okna ze skórki nie zadziałał ({error}) – układ programu.", { error: e }));
    }
  }

  try {
    const json = localStorage.getItem(SKIN_CACHE);
    if (json) {
      useStyle(JSON.parse(json));
      skinCached = json;
      performance.mark("hk-skin-cache");
    }
  } catch {
    skinCached = null; // uszkodzony zapis – czekamy na rdzeń
  }
  let skinApplied = applySkin();
  listen("skin-changed", () => { skinApplied = applySkin(); });
  // Skórka podmieniła ikony dodatków (zdarzenie idzie zaraz po „skin-changed”): kropki stanów sieci tutaj,
  // znaczki i polecenia wtyczek – okna, które je pokazują („hejka-addon-icons”), już z nową skórką.
  listen("addon-icons-changed", async () => {
    await skinApplied;
    await loadProtocols();
    document.dispatchEvent(new Event("hejka-addon-icons"));
  });

  // ---------------------------------------------------------------- aktywność (automatyka stanu)
  let lastActivity = 0;
  const activity = () => {
    const now = Date.now();
    if (now - lastActivity < 5000) return;
    lastActivity = now;
    invoke("activity").catch(() => {});
  };
  for (const ev of ["mousemove", "mousedown", "keydown", "wheel", "touchstart"]) {
    window.addEventListener(ev, activity, { passive: true, capture: true });
  }

  // ---------------------------------------------------------------- emotikony
  // Zestawy w kolejności priorytetu; wyzwalacz dopasowany od najdłuższego. Wynik to węzły DOM
  // (tekst – węzły tekstowe, emotki – <img> z adresem data: albo <span> ze znakiem).
  let emots = null;
  let emotsLoading = null;
  let emotsKey = "";
  let emotsVersion = 0; // rośnie tylko, gdy zestawy albo opcje emotikonów naprawdę się zmieniły
  function loadEmoticons() {
    emots = null;
    emotsLoading = invoke("emoticons_view").then((v) => {
      const next = JSON.stringify(v);
      if (next !== emotsKey) { emotsKey = next; emotsVersion += 1; }
      const map = new Map();
      for (const set of v.sets) {
        for (const item of set.items) {
          for (const code of item.codes) if (!map.has(code)) map.set(code, item);
        }
      }
      // Wyzwalacze według pierwszego znaku, od najdłuższego – większość znaków tekstu nie zaczyna żadnego.
      const starts = new Map();
      for (const code of [...map.keys()].sort((a, b) => b.length - a.length)) {
        if (starts.has(code[0])) starts.get(code[0]).push(code); else starts.set(code[0], [code]);
      }
      emots = { ...v, map, starts };
      return emots;
    }).catch(() => (emots = { in_chat: false, in_descriptions: false, strict: false, insert: "auto", sets: [], map: new Map(), starts: new Map() }));
    return emotsLoading;
  }
  const emoticonsVersion = () => emotsVersion;
  const emoticons = () => (emots ? Promise.resolve(emots) : emotsLoading || loadEmoticons());
  listen("settings-changed", loadEmoticons);
  listen("addons-changed", loadEmoticons);

  function emoticonNode(code, item) {
    return item.image
      ? h("img", { class: "emoticon", src: item.image, alt: code, title: code })
      : h("span", { class: "emoticon", title: code }, item.text);
  }

  // Wiersz z samym plikiem (`{media:…}`, `{media-wait:…}`) – napis, jak `media::MediaMark` w rdzeniu.
  const MEDIA_LINE = /^\s*\{media(?::[0-9a-f]{40}\.(?:(png|jpg|gif|webp)|(mp4|mov|mkv)|m4a|mp3|ogg|wav|aac|webm)|-wait:[0-9a-f]{40}\.(?:(image)|(video)|audio))\}\s*$/;
  const mediaText = (s) => {
    const m = MEDIA_LINE.exec(s);
    if (!m) return s;
    return m[1] || m[3] ? tr("[obrazek]") : m[2] || m[4] ? tr("[film]") : tr("[nagranie]");
  };
  /** Znaczniki emoji sieci wtyczek (`{emoji:<id>:<nazwa>}`, od 0.9.23) jako `:nazwa:` – tam, gdzie jest sam tekst. */
  const plainEmoji = (s) => (s && s.includes("{emoji:")
    ? s.replace(/\{emoji:[a-z0-9_-]{1,32}:([A-Za-z0-9_~-]{1,32})\}/g, ":$1:") : s);
  /** Znaczniki naklejek (`{sticker:<id>:<nazwa>}`) jako napis – jak `sticker::as_text` w rdzeniu. */
  const stickerText = (s) => (s && s.includes("{sticker:")
    ? s.replace(/\{sticker:[a-z0-9_-]{1,64}:([^{}\n]{1,64})\}/g, (_, name) => tr("[naklejka: {name}]", { name })) : s);
  /** Sam odnośnik do zaszyfrowanego pliku (`aesgcm://…#klucz`) – nazwa pliku, bez klucza. */
  const secretText = (s) => {
    const m = /^\s*aesgcm:\/\/[^\s#?]*\/([^\s#?/]+)(?:\?[^\s#]*)?#\S+\s*$/i.exec(s);
    return m ? `🔒 ${m[1]}` : s;
  };
  /** Treść wiersza jako sam tekst: bez znaczników emoji, naklejek i plików. */
  const emojiText = (text) => stickerText(plainEmoji(text && secretText(mediaText(text))));

  /** Adres sieci z wtyczki (`protocol.uri`, API 3), np. `gg:12345` – otwiera program (rdzeń sprawdza login). */
  const NET_SCHEME = /^[a-z][a-z0-9+.-]{1,31}$/;
  function isNetUri(word) {
    const i = word.indexOf(":");
    const scheme = word.slice(0, i).toLowerCase();
    return i > 1 && word.length > i + 1 && NET_SCHEME.test(scheme)
      && protocols.some((p) => p.uri === scheme);
  }
  const isUrl = (word) => /^(https?:\/\/|www\.|xmpp:)/i.test(word) || isNetUri(word);
  const boundary = (ch) => ch === undefined || /[\s.,!?;:)(\]"'«»„”-]/.test(ch);

  /**
   * Odnośnik: `xmpp:` otwiera program (rozmowa, pokój, kontakt), pozostałe – przeglądarka systemu
   * (adres sprawdza też rdzeń: tylko http/https).
   */
  function linkNode(word) {
    if (/^xmpp:/i.test(word) || isNetUri(word)) {
      return h("a", { href: "#", class: "link xmpp", title: word,
        onclick: (ev) => { ev.preventDefault(); invoke("uri_open", { uri: word }).catch(notice); } }, word);
    }
    const url = /^www\./i.test(word) ? `http://${word}` : word;
    return h("a", { href: "#", class: "link", title: url,
      onclick: (ev) => { ev.preventDefault(); invoke("open_url", { url }).catch(notice); } }, word);
  }

  // Własne odnośniki wtyczek (API 3, `plugin.links`): wzorzec to tekst dosłowny z polami `{liczba}` (cyfry, do 20)
  // i `{slowo}` (litery, cyfry, `_`, do 64) – sprawdzony w rdzeniu przy instalacji. Wyrażenie z ograniczonymi
  // powtórzeniami, dopasowane do całego słowa – dopasowanie trwa krótko przy każdym tekście.
  let pluginLinks = [];
  const LINK_FIELD = { liczba: "(\\d{1,20})", slowo: "([\\p{L}\\p{N}_]{1,64})" };
  function compileLink({ plugin, pattern, url }) {
    const fields = [];
    const src = pattern.split(/(\{(?:liczba|slowo)\})/).map((part) => {
      const f = /^\{(liczba|slowo)\}$/.exec(part);
      if (!f) return part.replace(/[.*+?^${}()|[\]\\/]/g, "\\$&");
      fields.push(f[1]);
      return LINK_FIELD[f[1]];
    }).join("");
    try {
      return { plugin, url, fields, re: new RegExp(`^${src}$`, "u") };
    } catch (_) {
      return null;
    }
  }
  function loadPluginLinks() {
    invoke("plugin_links").then((list) => {
      const had = pluginLinks.length;
      pluginLinks = list.map(compileLink).filter(Boolean);
      // Okno rozmowy rysuje wiersze od nowa (odnośniki mogły przyjść po pierwszym rysowaniu).
      if (had || pluginLinks.length) document.dispatchEvent(new CustomEvent("hejka-plugin-links"));
    }).catch(() => { pluginLinks = []; });
  }
  if (window.__TAURI__) {
    loadPluginLinks();
    listen("plugins-changed", loadPluginLinks);
  }
  /** Słowo pasujące do odnośnika wtyczki → { adres, wtyczka }; brak – null. */
  function pluginLink(word) {
    if (!pluginLinks.length || word.length > 300) return null;
    for (const l of pluginLinks) {
      const m = l.re.exec(word);
      if (!m) continue;
      let url = l.url;
      l.fields.forEach((f, i) => { url = url.split(`{${f}}`).join(encodeURIComponent(m[i + 1])); });
      return { url, plugin: l.plugin };
    }
    return null;
  }

  /** Dzieli słowo-adres na adres i końcowe znaki przestankowe („(www.x.pl).” → „www.x.pl”, „).”). */
  function splitUrl(word) {
    const m = /^(.*?)([.,!?;:)\]"'»”]*)$/.exec(word);
    return [m[1], m[2]];
  }

  /**
   * Tekst z emotkami (i w rozmowie – z odnośnikami) jako fragment DOM; `where` – "chat" albo
   * "descriptions". Tekst trafia wyłącznie do węzłów tekstowych.
   */
  function withEmoticons(text, where) {
    const frag = document.createDocumentFragment();
    const e = emots;
    const on = e && (where === "chat" ? e.in_chat : e.in_descriptions) && e.map.size;
    const links = where === "chat";
    if (!on && !links) {
      frag.append(text);
      return frag;
    }
    let buf = "";
    // Słowa (z odstępami); adresy – bez emotek, w rozmowie jako odnośniki.
    for (const raw of text.split(/(\s+)/)) {
      if (!raw || /^\s+$/.test(raw)) {
        buf += raw;
        continue;
      }
      const lead = /^[(\["'«„]*/.exec(raw)[0];
      if (isUrl(raw.slice(lead.length))) {
        const [url, tail] = splitUrl(raw.slice(lead.length));
        if (links && (/^(https?:\/\/|www\.|xmpp:)\S/i.test(url) || isNetUri(url))) {
          frag.append(buf + lead, linkNode(url));
          buf = tail;
        } else {
          buf += raw;
        }
        continue;
      }
      if (links && pluginLinks.length) {
        const [word, tail] = splitUrl(raw.slice(lead.length));
        const hit = pluginLink(word);
        if (hit) {
          frag.append(buf + lead, h("a", { href: "#", class: "link plugin-link", title: tr("{url} (wtyczka „{plugin}”)", { url: hit.url, plugin: hit.plugin }),
            onclick: (ev) => { ev.preventDefault(); invoke("open_url", { url: hit.url }).catch(notice); } }, word));
          buf = tail;
          continue;
        }
      }
      if (!on) {
        buf += raw;
        continue;
      }
      const part = raw;
      let i = 0;
      while (i < part.length) {
        let hit = null;
        for (const code of e.starts.get(part[i]) || []) {
          if (!part.startsWith(code, i)) continue;
          if (e.strict && !(boundary(part[i - 1]) && boundary(part[i + code.length]))) continue;
          hit = code;
          break;
        }
        if (hit) {
          if (buf) { frag.append(buf); buf = ""; }
          frag.append(emoticonNode(hit, e.map.get(hit)));
          i += hit.length;
        } else {
          buf += part[i];
          i += 1;
        }
      }
    }
    if (buf) frag.append(buf);
    return frag;
  }

  // ---------------------------------------------------------------- menu przeglądarki
  // Prawy przycisk poza menu programu otwierał menu WebView (Wstecz / Dalej / Wczytaj ponownie) – w oknach
  // programu go nie ma. Zostaje w polach do pisania i przy zaznaczonym tekście (kopiowanie, wklejanie).
  document.addEventListener("contextmenu", (ev) => {
    if (ev.defaultPrevented) return;
    const t = ev.target instanceof Element ? ev.target : null;
    if (t && t.closest("input, textarea, [contenteditable]:not([contenteditable=false])")) return;
    const sel = window.getSelection();
    if (sel && !sel.isCollapsed && String(sel).trim()) return;
    ev.preventDefault();
  });

  // ---------------------------------------------------------------- dotyk (etap 13 A)
  // Gesty nowego interfejsu telefonu (`html.touch-modern`): przytrzymanie, przesunięcie poziome, przeciąganie
  // pionowe, szczypanie, wibracja. Na zdarzeniach wskaźnika WebView (bez zależności); `touch-action` ustawiane
  // na elemencie z gestem, nie globalnie. Na komputerze i przy wyłączonej opcji moduł nic nie robi. Strefy
  // ≈ 24 px przy lewej i prawej krawędzi zostają systemowemu gestowi Wstecz – gest programu tam nie startuje
  // (wyjątek: `drawer` – rusza tam dopiero, gdy system nie zabrał dotyku).
  // Każdy gest ma widoczny odpowiednik (pozycja menu albo przycisk) – gest tylko przyspiesza.
  const touch = (() => {
    const HOLD_MS = 500; // jak AQQ-RS (bridge.js)
    const SLOP = 10; // ruch, który anuluje przytrzymanie i rozstrzyga kierunek
    const SWIPE_ACT = 88; // przesunięcie, po którym puszczenie wykonuje akcję
    const EDGE = 24;
    const modern = () => html.classList.contains("touch-modern");
    const swipesOn = () => modern() && html.dataset.hkSwipes !== "off";
    const reduced = () => html.dataset.hkOptAnimations === "off"
      || (typeof matchMedia === "function" && matchMedia("(prefers-reduced-motion: reduce)").matches);
    /** Szybkość palca z ostatnich 80 ms (px/ms) – z pojedynczych próbek skacze, gdy telefon gubi klatki. */
    function pace() {
      const t = [];
      return {
        add(at, x) {
          t.push([at, x]);
          while (t.length > 2 && at - t[0][0] > 80) t.shift();
        },
        /** Z położeniem przy puszczeniu: przy zgubionych klatkach niesie resztę ruchu, a gdy palec stał – zero. */
        speed(at, x) {
          this.add(at, x);
          const [a, b] = [t[0], t[t.length - 1]];
          return b[0] === a[0] ? 0 : (b[1] - a[1]) / (b[0] - a[0]);
        },
      };
    }
    /** Krótka wibracja (zgoda VIBRATE); bez niej – tylko sygnał wizualny. */
    function vibrate(ms = 12) {
      try { if (navigator.vibrate) navigator.vibrate(ms); } catch { /* system wyłączył wibracje */ }
    }
    const inEdge = (x) => x < EDGE || x > innerWidth - EDGE;
    const editable = (t) => t instanceof Element
      && t.closest("input, textarea, select, [contenteditable]:not([contenteditable=false])");
    // Kliknięcie po przytrzymaniu albo przesunięciu nie wykonuje akcji dotkniętego elementu.
    let swallowUntil = 0;
    const swallow = () => { swallowUntil = Date.now() + 450; };
    document.addEventListener("click", (ev) => {
      if (ev.isTrusted && Date.now() < swallowUntil) { ev.preventDefault(); ev.stopImmediatePropagation(); swallowUntil = 0; }
    }, true);

    /** Dojazd elementu od `from` do `to` (przekształcenia CSS) po puszczeniu palca; Web Animations – liczy go
     *  kompozytor, więc nie klatkuje przy zajętym skrypcie. `done` – raz, także bez animacji. */
    function glide(el, from, to, { ms = 220, easing = "cubic-bezier(0.2, 0.8, 0.3, 1)", done } = {}) {
      let over = false;
      const end = () => {
        if (over) return;
        over = true;
        if (done) done();
      };
      if (reduced() || !el.animate) { end(); return { finish: end }; }
      const a = el.animate([{ transform: from }, { transform: to }], { duration: ms, easing });
      a.onfinish = end;
      a.oncancel = end;
      setTimeout(end, ms + 120); // okno schowane w trakcie – klatek nie ma, sprzątnąć i tak trzeba
      return { finish() { end(); a.cancel(); } };
    }

    // Przytrzymanie: własne zamiast systemowego `contextmenu` WebView (ten sam czas na każdym telefonie, bez
    // zaznaczania tekstu i lupy). Po 500 ms bez ruchu – zdarzenie `contextmenu` w miejscu palca, więc menu
    // okien (kontakt, grupa, wiadomość, zdarzenie, transfer) działają bez zmian; w polach do pisania – system.
    const hold = { timer: 0, x: 0, y: 0, target: null, id: null };
    function cancelHold() {
      clearTimeout(hold.timer);
      hold.timer = 0;
      if (hold.target) hold.target.classList.remove("touch-press");
      hold.target = null;
    }
    let lastPointer = "mouse";
    document.addEventListener("pointerdown", (ev) => {
      lastPointer = ev.pointerType || "mouse";
      swallowUntil = 0; // nowe dotknięcie – to już nie kliknięcie po poprzednim geście
      cancelHold();
      if (!modern() || !ev.isPrimary || ev.button !== 0 || editable(ev.target)) return;
      const t = ev.target instanceof Element ? ev.target : null;
      if (!t) return;
      Object.assign(hold, { x: ev.clientX, y: ev.clientY, id: ev.pointerId });
      // Odpowiedź wizualna przy dotknięciu (wiersze, przyciski, pozycje menu).
      hold.target = t.closest("button, [role=menuitem], .contact, .group-head, li, .msg");
      if (hold.target) hold.target.classList.add("touch-press");
      hold.timer = setTimeout(() => {
        const el = hold.target || t;
        const { x, y } = hold;
        cancelHold();
        const e = new MouseEvent("contextmenu", { bubbles: true, cancelable: true, clientX: x, clientY: y, button: 2 });
        e.hejkaHold = true;
        (document.elementFromPoint(x, y) || el).dispatchEvent(e);
        if (e.defaultPrevented) {
          vibrate();
          swallow();
        }
      }, HOLD_MS);
    }, true);
    document.addEventListener("pointermove", (ev) => {
      if (hold.timer && ev.pointerId === hold.id && Math.hypot(ev.clientX - hold.x, ev.clientY - hold.y) > SLOP) cancelHold();
    }, true);
    for (const type of ["pointerup", "pointercancel"]) document.addEventListener(type, cancelHold, true);
    document.addEventListener("scroll", cancelHold, true);
    // Systemowe przytrzymanie WebView (dotyk) – zastąpione własnym; w polach i przy zaznaczonym tekście zostaje.
    document.addEventListener("contextmenu", (ev) => {
      if (!modern() || ev.hejkaHold || lastPointer !== "touch" || editable(ev.target)) return;
      ev.preventDefault();
      ev.stopImmediatePropagation();
    }, true);

    /**
     * Przesunięcie poziome elementów `item` w `box` (wiersze listy): element idzie za palcem, spod niego
     * wychodzi tło akcji (`.swipe-under` z ikoną i napisem), po progu – wibracja, puszczenie wykonuje akcję,
     * inaczej sprężynowy powrót. `left` / `right` – {label, icon, cls, run(el)} albo funkcja zwracająca je
     * dla elementu (null – bez akcji w tę stronę). Ruch pionowy oddaje przewijanie listy. `through` – ruch w stronę
     * bez akcji zostaje dla okna (panel uczestników), wiersz stoi.
     */
    function swipe(box, { item, left, right, enabled, through = false }) {
      box.dataset.hkTouch = "pan-y"; // tylko pod `.touch-modern` (main.css)
      let s = null;
      const pick = (side, el) => (typeof side === "function" ? side(el) : side) || null;
      const reset = (el, under) => {
        el.classList.remove("swiping", "armed");
        el.style.transform = "";
        if (under) under.remove();
      };
      box.addEventListener("pointerdown", (ev) => {
        s = null;
        if (!swipesOn() || !ev.isPrimary || ev.button !== 0 || inEdge(ev.clientX) || ev.hejkaEdge || editable(ev.target)) return;
        const el = ev.target instanceof Element ? ev.target.closest(item) : null;
        if (!el || !box.contains(el) || sideways(ev.target) || (enabled && !enabled(el))) return;
        s = { el, id: ev.pointerId, x: ev.clientX, y: ev.clientY, dx: 0, locked: false, under: null, side: null, armed: false };
      });
      box.addEventListener("pointermove", (ev) => {
        if (!s || ev.pointerId !== s.id) return;
        // Lista odświeżona w trakcie gestu (nowy element wiersza) – ten sam wiersz spod punktu startu.
        if (!s.el.isConnected) {
          const at = document.elementFromPoint(s.x, s.y);
          const el = at instanceof Element ? at.closest(item) : null;
          if (s.under) s.under.remove();
          if (!el || !box.contains(el)) { s = null; return; }
          Object.assign(s, { el, under: null, side: null, armed: false });
          if (s.locked) el.classList.add("swiping");
        }
        const dx = ev.clientX - s.x;
        const dy = ev.clientY - s.y;
        if (!s.locked) {
          if (Math.abs(dy) > SLOP && Math.abs(dy) >= Math.abs(dx)) { s = null; return; }
          if (Math.abs(dx) < SLOP + 2 || Math.abs(dx) < Math.abs(dy) * 1.3) return;
          if (through && !pick(dx > 0 ? right : left, s.el)) { s = null; return; }
          s.locked = true;
          s.from = ev.clientX; // wiersz rusza spod palca od zera – bez przeskoku o próg
          s.width = s.el.offsetWidth;
          cancelHold();
          try { box.setPointerCapture(ev.pointerId); } catch { /* wskaźnik już puszczony */ }
          s.el.classList.add("swiping");
        }
        ev.preventDefault();
        const side = dx > 0 ? "right" : "left";
        const action = pick(side === "right" ? right : left, s.el);
        if (side !== s.side) {
          if (s.under) s.under.remove();
          s.under = null;
          s.side = side;
          const host = s.el.parentElement;
          if (action && host) {
            host.classList.add("swipe-host");
            s.under = h("div", { class: `swipe-under swipe-${side} ${action.cls || ""}`.trim(), "aria-hidden": "true" },
              h("span", { class: "swipe-label", "data-icon": action.icon || null }, action.label));
            s.under.style.top = `${s.el.offsetTop}px`;
            s.under.style.height = `${s.el.offsetHeight}px`;
            s.el.before(s.under);
          }
        }
        // Bez akcji w tę stronę – tylko lekki opór (element wraca).
        const max = action ? s.width * 0.6 : 24;
        const moved = Math.max(0, (ev.clientX - s.from) * Math.sign(dx));
        const d = Math.sign(dx) * Math.min(moved, max);
        s.dx = d;
        s.el.style.transform = `translateX(${d}px)`;
        const armed = !!action && Math.abs(dx) >= SWIPE_ACT;
        if (armed !== s.armed) {
          s.armed = armed;
          s.el.classList.toggle("armed", armed);
          s.under?.classList.toggle("armed", armed);
          if (armed) vibrate(8);
        }
      });
      const end = (ev) => {
        if (!s || ev.pointerId !== s.id) return;
        const { el, under, locked, armed, side } = s;
        s = null;
        if (!locked) return;
        const action = armed ? pick(side === "right" ? right : left, el) : null;
        if (reduced()) reset(el, under);
        else {
          el.classList.add("swipe-back");
          el.style.transform = "";
          setTimeout(() => { el.classList.remove("swipe-back"); reset(el, under); }, 180);
        }
        if (action && ev.type === "pointerup") action.run(el);
        swallow();
      };
      box.addEventListener("pointerup", end);
      box.addEventListener("pointercancel", end);
    }

    /**
     * Przesunięcie w bok po obszarze (przełączanie widoków): `page(-1 | 1)` na początku ruchu (w lewo – następny)
     * szykuje sąsiedni widok i zwraca `{ width, move(dx), end(dalej, v) }` – oba widoki idą za palcem – albo
     * null, gdy sąsiada nie ma: wtedy `follow()` tylko lekko się odchyla i wraca. Puszczenie: dalej po ponad
     * 1/3 szerokości albo szybkim ruchu. Elementy `skip` (wiersze z własnym przesunięciem) – bez gestu.
     */
    function flick(box, { page, skip, follow }) {
      let s = null;
      box.dataset.hkTouch = "pan-y";
      box.addEventListener("pointerdown", (ev) => {
        s = null;
        if (!swipesOn() || !ev.isPrimary || ev.button !== 0 || inEdge(ev.clientX) || ev.hejkaEdge || editable(ev.target)) return;
        if (skip && ev.target instanceof Element && ev.target.closest(skip)) return;
        s = { id: ev.pointerId, x: ev.clientX, y: ev.clientY, x0: ev.clientX, t0: ev.timeStamp, locked: false, pace: pace() };
        s.pace.add(ev.timeStamp, ev.clientX);
      });
      box.addEventListener("pointermove", (ev) => {
        if (!s || ev.pointerId !== s.id) return;
        s.pace.add(ev.timeStamp, ev.clientX);
        if (!s.locked) {
          const dx = ev.clientX - s.x;
          const dy = ev.clientY - s.y;
          if (Math.abs(dy) > SLOP && Math.abs(dy) >= Math.abs(dx)) { s = null; return; }
          if (Math.abs(dx) < SLOP + 4 || Math.abs(dx) < Math.abs(dy) * 1.5) return;
          s.locked = true;
          s.dir = dx < 0 ? 1 : -1;
          s.x = ev.clientX; // ruch od zera – bez przeskoku o próg
          cancelHold();
          try { box.setPointerCapture(ev.pointerId); } catch { /* wskaźnik już puszczony */ }
          s.page = page(s.dir);
          s.el = s.page ? null : follow ? follow() : box;
        }
        ev.preventDefault();
        const back = Math.max(0, (s.x - ev.clientX) * s.dir); // droga w stronę gestu
        s.dx = -s.dir * (s.page ? Math.min(back, s.page.width) : Math.min(back / 4, 32));
        if (s.page) s.page.move(s.dx);
        else if (s.el) s.el.style.transform = `translateX(${s.dx}px)`;
      });
      const end = (ev) => {
        if (!s || ev.pointerId !== s.id) return;
        const st = s;
        s = null;
        if (!st.locked) return;
        swallow();
        if (!st.page) {
          if (!st.el) return;
          st.el.style.transform = "";
          if (st.dx) glide(st.el, `translateX(${st.dx}px)`, "translateX(0)");
          return;
        }
        const v = -st.pace.speed(ev.timeStamp, ev.clientX) * st.dir; // px/ms w stronę gestu
        const far = Math.max(Math.abs(st.dx), (st.x - ev.clientX) * st.dir); // przy pointercancel – ostatni ruch
        // Średnia z całego gestu: gdy pierwsze pokazanie widoku przytnie ruch, sama końcówka wychodzi za wolna.
        // `v > 0.03` – palec przytrzymany w miejscu nie przełącza.
        const mean = (st.x0 - ev.clientX) * st.dir / Math.max(1, ev.timeStamp - st.t0);
        const go = ev.type === "pointerup" && v > -0.2
          && (v > 0.2 || (v > 0.03 && mean > 0.25) || far > st.page.width / 3);
        if (go) vibrate(8);
        st.page.end(go, Math.abs(v));
      };
      box.addEventListener("pointerup", end);
      box.addEventListener("pointercancel", end);
    }

    /** Element (albo jego otoczenie) ma własny ruch w bok: galeria (`data-hk-sideways`) albo przewijanie w poziomie. */
    function sideways(t) {
      for (let el = t instanceof Element ? t : null; el && el !== document.body; el = el.parentElement) {
        if (el.dataset.hkSideways !== undefined) return true;
        if (el.scrollWidth > el.clientWidth + 1 && /auto|scroll/.test(getComputedStyle(el).overflowX)) return true;
      }
      return false;
    }

    /** Element przeciągany naszym gestem: WebView nie liczy z ruchu rozpędu przewijania – inaczej następne
     *  stuknięcie (do ~0,5 s) tylko „zatrzymywało” ten rozpęd i nie dawało kliknięcia. Zwraca `el`. */
    function still(el) {
      el.addEventListener("touchmove", (ev) => { if (modern() && ev.cancelable) ev.preventDefault(); }, { passive: false });
      return el;
    }

    /** Przeciąganie pionowe (uchwyt arkusza): `move(dy)` w trakcie, `end(dy, v)` – v w px/ms. `from` – selektor
     *  części `el`, od której wolno zacząć (jej `touch-action: none` – w arkuszu stylów, `still` – przy budowie). */
    function drag(el, { move, end, from }) {
      let s = null;
      if (!from) {
        el.dataset.hkTouch = "none";
        still(el);
      }
      el.addEventListener("pointerdown", (ev) => {
        if (!modern() || !ev.isPrimary || ev.button !== 0) return;
        if (from && !(ev.target instanceof Element && ev.target.closest(from))) return;
        s = { id: ev.pointerId, y: ev.clientY, moved: false, pace: pace() };
        s.pace.add(ev.timeStamp, ev.clientY);
      });
      el.addEventListener("pointermove", (ev) => {
        if (!s || ev.pointerId !== s.id) return;
        const dy = ev.clientY - s.y;
        s.pace.add(ev.timeStamp, ev.clientY);
        if (!s.moved) {
          if (Math.abs(dy) < SLOP) return;
          s.moved = true;
          s.y = ev.clientY; // ruch od zera – bez przeskoku o próg
          cancelHold();
          // Dopiero teraz: przechwycenie przy dotknięciu zabierałoby kliknięcia przyciskom nagłówka.
          try { el.setPointerCapture(ev.pointerId); } catch { /* wskaźnik już puszczony */ }
        }
        move(ev.clientY - s.y);
      });
      const fin = (ev) => {
        if (!s || ev.pointerId !== s.id) return;
        const st = s;
        s = null;
        if (!st.moved) return;
        swallow();
        end(ev.clientY - st.y, st.pace.speed(ev.timeStamp, ev.clientY));
      };
      el.addEventListener("pointerup", fin);
      el.addEventListener("pointercancel", fin);
    }

    /** Szczypanie dwoma palcami: `start()`, `change(skala)` względem początku, `end(skala)`; `phone` – na każdym
     *  telefonie, nie tylko w nowym interfejsie (np. kadrowanie awatara – suwak skali jest i tak). */
    function pinch(el, { start, change, end, phone = false }) {
      const pts = new Map();
      let base = 0;
      el.dataset.hkTouch = "pan-y"; // bez szczypania przeglądarki; łączy się z przesunięciem wierszy
      const dist = () => {
        const [a, b] = [...pts.values()];
        return Math.hypot(a.x - b.x, a.y - b.y);
      };
      el.addEventListener("pointerdown", (ev) => {
        if (!(modern() || (phone && html.classList.contains("mobile"))) || ev.pointerType !== "touch") return;
        pts.set(ev.pointerId, { x: ev.clientX, y: ev.clientY });
        if (pts.size === 2) {
          cancelHold();
          base = dist();
          start();
        }
      });
      el.addEventListener("pointermove", (ev) => {
        if (!pts.has(ev.pointerId)) return;
        pts.set(ev.pointerId, { x: ev.clientX, y: ev.clientY });
        if (pts.size === 2 && base > 0) change(dist() / base);
      });
      const up = (ev) => {
        if (!pts.has(ev.pointerId)) return;
        const was = pts.size === 2 && base > 0 ? dist() / base : 0;
        pts.delete(ev.pointerId);
        if (was) {
          base = 0;
          swallow();
          end(was);
        }
      };
      el.addEventListener("pointerup", up);
      el.addEventListener("pointercancel", up);
    }

    /**
     * Szuflada przy krawędzi (szuflada rozmów, panel uczestników – 2026-12-21): panel idzie za palcem od pasa
     * przy krawędzi (otwieranie) i po otwartej warstwie (zamykanie), puszczenie domyka sprężyną z szybkością
     * palca – szybki krótki ruch też wystarcza; animację można złapać w połowie. Rozpoznanie gestu –
     * `@use-gesture/vanilla` (`HejkaGesture.DragGesture`), sprężyna – Motion (`HejkaMotion.animate`), oba
     * w `vendor/` (MIT). Bez nich, przy wyłączonych animacjach albo przesunięciach – bez ruchu za palcem.
     *
     * Położenie trafia wprost do `transform` paneli (`panels()`) i koloru tła warstwy (`scrim` – najciemniejsze
     * krycie, 0 – bez tła). Nie przez zmienne CSS: dziedziczona zmienna przelicza style każdego wiersza panelu
     * w każdej klatce (300 wierszy: 21 ms na klatkę zamiast 0,3 ms – pomiar 2026-12-21). `layer()` – warstwa
     * (cel gestu zamykania), `width()` – szerokość panelu (mierzona raz przy pokazaniu, bez przesunięcia), `show()` / `hide()` – stan widoczności (bez animacji), `enabled()` – czy wolno otworzyć
     * gestem, `band` – szerokość pasa za skrajnymi 24 px. Skrajne 24 px też otwierają (nawigacja trzema przyciskami
     * nie ma tam gestu), ale panel rusza dopiero po `EDGE_HOLD` px: przy systemowym Wstecz dotyk zabiera wcześniej
     * system (`pointercancel`), a gest przerwany zawsze wraca do stanu sprzed ruchu. Zwraca `open()`, `close()`
     * i `isOpen()` (stan docelowy – także w trakcie animacji). `anywhere(cel)` – otwieranie także spoza pasa, gdy ruch
     * od początku idzie w stronę otwierania, a dotknięty element nie ma własnego przesunięcia w bok;
     * z tych miejsc działa też zamykanie.
     */
    function drawer({ side, layer, panels = () => [layer()], scrim = 0, width, show, hide, enabled, anywhere, band = 36,
      body = document.body }) {
      const dir = side === "left" ? 1 : -1; // znak ruchu otwierającego
      const st = { p: 0, target: 0, anim: null, shown: false, w: 300 };
      body.dataset.hkTouch = "pan-y"; // części okna poza przewijanymi listami
      const libs = () => window.HejkaMotion && window.HejkaGesture;
      const apply = (p) => {
        st.p = p;
        const w = st.w;
        // Ponad pełne otwarcie – opór (najwyżej ~12 px).
        const over = p > 1 ? Math.min(12, (p - 1) * w * 0.25) : 0;
        const x = (Math.min(p, 1) - 1) * w * dir + over * dir;
        for (const el of panels()) el.style.transform = `translateX(${x}px)`;
        if (scrim) layer().style.backgroundColor = `rgba(0, 0, 0, ${scrim * Math.max(0, Math.min(1, p))})`;
      };
      const clear = () => {
        for (const el of panels()) el.style.transform = "";
        if (scrim) layer().style.backgroundColor = "";
      };
      const reveal = () => {
        if (st.shown) return;
        st.shown = true;
        layer().classList.add("drawer-live");
        show();
        clear();
        st.w = width() || 300;
        apply(st.p); // w tej samej klatce – bez mignięcia otwartego panelu
      };
      const settle = () => {
        st.anim = null;
        const el = layer();
        el.classList.remove("drawer-moving");
        if (st.target === 0) {
          st.shown = false;
          el.classList.remove("drawer-live");
          clear();
          hide();
        } else clear(); // otwarta stoi na swoim miejscu
      };
      /** Do `target` (0/1); `v` – szybkość w jednostkach postępu na sekundę (z palca). */
      function go(target, v = 0) {
        st.target = target;
        st.anim?.stop();
        if (target === 1) reveal();
        if (!st.shown) return;
        if (!libs() || reduced()) {
          apply(target);
          settle();
          return;
        }
        layer().classList.add("drawer-moving");
        st.anim = window.HejkaMotion.animate(st.p, target, {
          type: "spring", stiffness: 420, damping: 40, mass: 1, velocity: v,
          restDelta: 0.002, restSpeed: 0.02,
          onUpdate: apply,
          onComplete: settle,
        });
      }
      /** Puszczenie: kierunek z szybkości (szybki ruch), inaczej – czy minięto 1/3 drogi od stanu `f` sprzed gestu. */
      function release(vx, f) {
        const w = st.w;
        const vOpen = vx * dir; // px/ms w stronę otwierania
        const target = vOpen > 0.4 ? 1 : vOpen < -0.4 ? 0 : st.p > (f >= 0.5 ? 2 / 3 : 1 / 3) ? 1 : 0; // 400 dp/s jak DrawerLayout
        if (target === 1 && st.p < 1) vibrate(8);
        go(target, (vOpen * 1000) / w);
        swallow();
      }

      if (libs()) {
        const { DragGesture } = window.HejkaGesture;
        const EDGE_HOLD = 14; // ponad próg rozpoznania (10 px)
        const fromSide = (x) => (side === "left" ? x : innerWidth - x);
        const inBand = (x) => fromSide(x) >= 0 && fromSide(x) < EDGE + band;
        // Otwieranie od pasa przy krawędzi: znacznik dla przesunięć wierszy i widoków (te nie startują).
        body.addEventListener("pointerdown", (ev) => {
          if (swipesOn() && ev.isPrimary && inBand(ev.clientX) && !st.shown && (!enabled || enabled())) ev.hejkaEdge = true;
        }, true);
        let from = null; // postęp na początku gestu; null – ten gest nie dotyczy szuflady
        let skip = 0; // ruch pominięty, zanim panel ruszył (start przy samej krawędzi)
        let speed = null; // szybkość z ostatnich 80 ms (jedna próbka skacze, gdy telefon gubi klatki)
        const handler = ({ first, last, movement: [mx], xy: [x], initial: [x0], event, cancel, tap }) => {
          if (first) {
            from = null;
            skip = 0;
            speed = pace();
            // Pole pisania bez fokusu nie blokuje szuflady; z fokusem palec przesuwa kursor i zaznaczenie.
            const field = editable(event.target);
            if (!swipesOn() || tap || (field && field === document.activeElement)) return cancel();
            const inside = () => !!anywhere && (x - x0) * dir > 0 && !sideways(event.target) && anywhere(event.target);
            const opening = !st.shown && (!enabled || enabled()) && (inBand(x0) || inside());
            const closing = st.shown && (layer().contains(event.target) || (!!anywhere && anywhere(event.target)));
            if (!opening && !closing) return cancel();
            st.anim?.stop();
            cancelHold();
            from = st.shown ? st.p : 0;
          }
          if (from === null) return;
          const aborted = event.type === "pointercancel" || event.type === "touchcancel";
          if (!st.shown) {
            const hold = fromSide(x0) < EDGE ? EDGE_HOLD : 0;
            if (aborted || mx * dir < hold) {
              if (last) from = null;
              else speed.add(event.timeStamp, x);
              return;
            }
            skip = hold;
            reveal();
          }
          layer().classList.add("drawer-moving");
          if (!aborted) apply(Math.max(0, from + (mx * dir - skip) / st.w));
          if (!last) speed.add(event.timeStamp, x);
          else {
            const f = from;
            from = null;
            // Dotyk zabrany przez system (Wstecz, przewijanie) – jak przed gestem, bez względu na szybkość.
            if (aborted) { go(f >= 0.5 ? 1 : 0); return; }
            // Bez ruchu (np. dotknięcie po warstwie) – zostaje, jak było.
            if (Math.abs(mx) < 4) { go(f >= 0.5 ? 1 : 0); return; }
            release(speed.speed(event.timeStamp, x), f);
          }
        };
        // Oś z kilku pikseli, nie z pierwszej próbki (drgnięcie palca w dół blokowało cały gest). Pusty rodzaj wskaźnika
        // ma dotyk bez rodzaju narzędzia (część sterowników, `adb input`) – bez progu biblioteka nie wybiera osi wcale.
        const config = { axis: "x", axisThreshold: { mouse: 0, touch: 6, pen: 8, "": 6 }, filterTaps: true, threshold: 10,
          pointer: { capture: false } };
        new DragGesture(body, handler, config);
      }

      return {
        open: () => go(1),
        close: () => go(0),
        isOpen: () => st.target === 1,
      };
    }

    /**
     * Pociągnięcie w dół treści przewiniętej na samą górę: znaczek schodzi spod górnej krawędzi `box` (element
     * pozycjonowany), po progu – wibracja, a puszczenie woła `run()`. `enabled()` – czy gest teraz działa.
     * Zwraca `busy(tak)`: znaczek kręci się, dopóki trwa odświeżanie. Zdarzenia dotyku, nie wskaźnika:
     * przeglądarka zabiera wskaźnik przewijaniu, a `preventDefault` pierwszego ruchu zostawia go nam.
     */
    function pull(box, { enabled, run }) {
      const READY = 64; // droga znaczka, po której puszczenie odświeża
      const badge = document.createElement("div");
      badge.className = "pull-badge";
      badge.setAttribute("aria-hidden", "true");
      badge.append(document.createElement("span"));
      badge.hidden = true;
      let s = null;
      let busy = false;
      const at = (px) => {
        badge.style.transform = `translate(-50%, ${px}px)`;
        badge.style.setProperty("--pull", String(Math.min(1, px / READY)));
      };
      const rest = () => {
        badge.classList.toggle("busy", busy);
        badge.classList.remove("ready");
        badge.hidden = !busy;
        if (busy) at(READY * 0.6);
      };
      /** Coś pod palcem jest przewinięte albo ma własny gest (suwak, przeciąganie, pole do pisania). */
      const taken = (t) => {
        if (!(t instanceof Element) || editable(t) || t.closest('[data-hk-touch="none"]')) return true;
        for (let e = t; e && e !== box.parentElement; e = e.parentElement) if (e.scrollTop > 0) return true;
        return false;
      };
      box.addEventListener("touchstart", (ev) => {
        s = null;
        if (!modern() || busy || ev.touches.length !== 1 || !enabled() || taken(ev.target)) return;
        const t = ev.touches[0];
        s = { x: t.clientX, y: t.clientY, on: false, dy: 0 };
      }, { passive: true });
      box.addEventListener("touchmove", (ev) => {
        if (!s) return;
        const t = ev.touches[0];
        const dy = t.clientY - s.y;
        if (!s.on) {
          // Kierunek rozstrzyga pierwszy ruch: w górę albo w bok – przewijanie i inne gesty bez zmian.
          if (ev.touches.length !== 1 || dy <= 0 || Math.abs(t.clientX - s.x) >= dy || !ev.cancelable) { s = null; return; }
          s.on = true;
          cancelHold();
          if (badge.parentElement !== box) box.append(badge);
          badge.classList.remove("busy");
          badge.hidden = false;
        }
        if (ev.cancelable) ev.preventDefault();
        s.dy = Math.max(0, Math.min(READY * 1.5, (dy - SLOP) * 0.5)); // opór: znaczek idzie wolniej niż palec
        at(s.dy);
        const ready = s.dy >= READY;
        if (ready && !badge.classList.contains("ready")) vibrate();
        badge.classList.toggle("ready", ready);
      }, { passive: false });
      const fin = (act) => {
        if (!s) return;
        const go = act && s.on && s.dy >= READY;
        if (s.on) swallow();
        s = null;
        rest();
        if (go && enabled()) run();
      };
      box.addEventListener("touchend", () => fin(true));
      box.addEventListener("touchcancel", () => fin(false));
      return {
        busy(on) {
          if (busy === !!on) return;
          busy = !!on;
          if (busy && badge.parentElement !== box) box.append(badge);
          if (!s || !s.on) rest();
        },
      };
    }

    return { modern, swipesOn, reduced, vibrate, glide, still, swipe, flick, drag, pinch, pull, drawer, cancelHold, swallow, EDGE };
  })();

  // ---------------------------------------------------------------- bajty plików do programu
  /** Treść wywołania z zawartością pliku (`invoke(cmd, await fileBody(blob), …)`): base64 z natywnego `FileReader`.
   *  Polecenia idą mostem `postMessage` (CSP okien nie dopuszcza adresu IPC, żeby nie miały go wtyczki), a ten
   *  przenosi tekst – `Uint8Array` stawałby się obiektem „indeks → bajt” (program: `invoke_bytes`). */
  function fileBody(blob) {
    return new Promise((resolve, reject) => {
      const r = new FileReader();
      r.onload = () => {
        const url = String(r.result);
        resolve({ b64: url.slice(url.indexOf(",") + 1) });
      };
      r.onerror = () => reject(r.error || new Error("read"));
      r.readAsDataURL(blob);
    });
  }

  // ---------------------------------------------------------------- paczki dodatków
  /** Wybór pliku .hjk i otwarcie instalatora (bajty pliku w treści wywołania). */
  function pickPackage() {
    // Android nie zna typu pliku .hjk – tam wybór dowolnego pliku (paczkę i tak sprawdza rdzeń).
    const android = /Android/i.test(navigator.userAgent);
    const input = h("input", { type: "file", accept: android ? null : ".hjk", hidden: true });
    input.addEventListener("change", async () => {
      const file = input.files && input.files[0];
      input.remove();
      if (!file) return;
      if (file.size > 32 * 1024 * 1024) return notice(tr("Paczka jest za duża (najwięcej 32 MiB)"));
      try {
        await window.__TAURI__.core.invoke("addon_open_bytes", await fileBody(file),
          { headers: { "x-file-name": encodeURIComponent(file.name) } });
      } catch (e) {
        notice(e);
      }
    });
    document.body.append(input);
    input.click();
  }

  // ---------------------------------------------------------------- awatary
  // Przypisanie „adres → skrót” z programu i obrazki (adresy data:) w pamięci okna; zmiana –
  // zdarzenie „avatars-changed” (lista zmienionych adresów albo null – wszystkie), po którym okna odświeżają
  // te awatary (onAvatars).
  const avatars = { map: null, images: new Map(), loading: null, subs: new Set() };

  function loadAvatars() {
    if (!avatars.loading) {
      avatars.loading = invoke("avatars_map")
        .then((m) => { avatars.map = m || {}; })
        .catch(() => { avatars.map = {}; });
    }
    return avatars.loading;
  }

  /** Awatar adresu `jid` jako element z obrazkiem w tle; bez awatara – klasa „empty” (znak skórki). */
  function avatarNode(jid, cls) {
    const el = h("span", { class: `${cls || ""} avatar-img empty`.trim(), "aria-hidden": "true" });
    lazyAvatars.add(el);
    fillAvatar(el, jid);
    return el;
  }

  // Awatary list i rozmów: obrazek dopiero, gdy element widać – schowany przez opcje („tylko zaznaczony”) albo
  // daleko na liście nie pobiera obrazka. Klasa „empty” od razu, bo według niej opcje chowają element.
  const lazyAvatars = new WeakSet();
  const avatarSeen = new IntersectionObserver((list) => {
    for (const e of list) {
      if (!e.isIntersecting) continue;
      avatarSeen.unobserve(e.target);
      fillAvatar(e.target, e.target.dataset.avatarJid, true);
    }
  });

  async function fillAvatar(el, jid, seen) {
    el.dataset.avatarJid = jid || "";
    await loadAvatars();
    if (el.dataset.avatarJid !== (jid || "")) return; // w międzyczasie inny adres
    const hash = avatars.map[jid] || null;
    if (!hash) {
      el.classList.add("empty");
      el.style.backgroundImage = "";
      return;
    }
    let url = avatars.images.get(hash);
    if (!url && !seen && lazyAvatars.has(el)) {
      el.classList.remove("empty");
      el.style.backgroundImage = "";
      avatarSeen.unobserve(el); // ponowna obserwacja zgłasza element także wtedy, gdy już go widać
      avatarSeen.observe(el);
      return;
    }
    if (!url) {
      url = await invoke("avatar_image", { hash }).catch(() => null);
      if (url) avatars.images.set(hash, url);
    }
    el.classList.toggle("empty", !url);
    el.style.backgroundImage = url ? `url("${url}")` : "";
  }

  function onAvatars(f) { avatars.subs.add(f); }

  listen("avatars-changed", (jids) => {
    avatars.loading = null;
    const changed = Array.isArray(jids) ? new Set(jids) : null;
    // Elementy z awatarem (data-avatar-jid) odświeżane same; onAvatars – dla okien, które chcą więcej.
    loadAvatars().then(() => {
      document.querySelectorAll("[data-avatar-jid]").forEach((el) => {
        if (!changed || changed.has(el.dataset.avatarJid)) fillAvatar(el, el.dataset.avatarJid);
      });
      avatars.subs.forEach((f) => f());
    });
  });

  // ------------------------------------------------------------------ sieci z wtyczek (np. GG)
  // Kontakt sieci z wtyczki ma adres `identyfikator@domena`, gdzie domena sieci nie ma kropki
  // (np. `777@gg`). Kropka stanu takiego kontaktu dostaje atrybut data-net, a arkusz sieci –
  // ikonę stanu tej sieci z paczki wtyczki (rdzeń sprawdził obrazki; tu jeszcze raz nazwa i adres,
  // bo trafiają do tekstu arkusza). Arkusz sieci jest ostatni – wygrywa z ikonami skórki.
  const NET_DOMAIN = /^[a-z0-9-]{1,32}$/;
  const NET_STATE = /^[a-z_]{1,24}$/;
  let protocols = [];
  let netSheet = null;
  /** Domena sieci z wtyczki dla adresu (bez kropki) albo "" – adres Jabber. */
  function netOf(jid) {
    const bare = String(jid || "").split("/")[0];
    const at = bare.lastIndexOf("@");
    const domain = at >= 0 ? bare.slice(at + 1) : "";
    return NET_DOMAIN.test(domain) ? domain : "";
  }
  /** Opis sieci z wtyczki (z `protocol_list`) dla adresu albo null. */
  function protocolOf(jid) {
    const d = netOf(jid);
    return (d && protocols.find((p) => p.domain === d)) || null;
  }
  /** Login konta sieci z wtyczki: część przed ostatnim „@”, „\\40” → „@” (login jak e-mail). */
  function accountLogin(jid) {
    const bare = String(jid || "").split("/")[0];
    const at = bare.lastIndexOf("@");
    return (at >= 0 ? bare.slice(0, at) : bare).replace(/\\40/g, "@");
  }
  /**
   * Nazwa konta do pokazania na listach: konto sieci z wtyczki – „<sieć> <login>” (np. „Discord ola@example.org”
   * zamiast `ola\\40example.org@discord`), Jabber – adres.
   */
  function accountName(jid) {
    const p = protocolOf(jid);
    return p ? `${p.name} ${accountLogin(jid)}` : accountShort(jid);
  }
  /** Adres konta do pokazania bez opisu sieci: login z „@” (`ola\\40example.org@discord` → `ola@example.org`), inaczej adres. */
  function accountShort(jid) {
    const s = String(jid || "");
    return s.split("/")[0].includes("\\40") ? accountLogin(s) : s;
  }
  /** Sieć z wtyczki konferencji `…@rooms.<domena>` (API 3) albo null. */
  function roomProtocolOf(jid) {
    const bare = String(jid || "").split("/")[0];
    const at = bare.lastIndexOf("@");
    const domain = at >= 0 ? bare.slice(at + 1) : "";
    return domain.startsWith("rooms.") ? protocolOf(`x@${domain.slice(6)}`) : null;
  }
  /** Sieć z wtyczki ma funkcję (`protocol.features`, API 3), np. „rooms”. */
  const hasFeature = (p, f) => Boolean(p && (p.features || []).includes(f));
  /** Kropka stanu kontaktu `jid` – z ikoną sieci, gdy to kontakt sieci z wtyczki. */
  function stateDot(status, jid, attrs = {}) {
    const net = netOf(jid);
    return h("span", { ...attrs, class: "status-dot", dataset: net ? { status, net } : { status } });
  }
  async function loadProtocols() {
    try {
      protocols = await invoke("protocol_list");
    } catch {
      protocols = [];
    }
    // Ruchome ikony ze skórki – nieruchome klatki zna dopiero nałożona skórka.
    if (protocols.some((p) => Object.values(p.icons || {}).some((u) => u.startsWith("data:image/gif")))) await skinReady;
    const rules = [];
    for (const p of protocols) {
      if (!NET_DOMAIN.test(p.domain)) continue;
      for (const [state, src] of Object.entries(p.icons || {})) {
        const url = iconUrl(src);
        if (!NET_STATE.test(state) || !ICON_URL.test(url)) continue;
        rules.push(`.status-dot[data-net="${p.domain}"][data-status="${state}"] { background: url("${url}") `
          + "center / contain no-repeat; border: 0; border-radius: 0; box-shadow: none; }");
      }
    }
    if (!netSheet) {
      netSheet = new CSSStyleSheet();
      document.adoptedStyleSheets = [...document.adoptedStyleSheets, netSheet];
    }
    netSheet.replaceSync(rules.join("\n"));
    return protocols;
  }
  const protocolsReady = loadProtocols();

  /** Od kogo jest plik na liście transferów: rozmówca albo nadawca i konferencja (od 0.9.34). */
  const transferPeer = (t) => (t.sender ? tr("{nick} ({room})", { nick: t.sender, room: t.place || t.jid }) : t.jid);

  /** Otwiera w przeglądarce stronę sieci z opisu wtyczki (`register`, `password`, `account`). */
  function protocolLink(p, kind) {
    invoke("protocol_link_open", { id: p.id, kind }).catch(notice);
  }

  /** Odnośniki do stron sieci w oknach konta (tylko strony, które wtyczka podała). */
  function protocolLinkFields(p, kinds) {
    const labels = { register: tr("Załóż nowe konto {name}…", { name: p.name }), password: tr("Nie pamiętam hasła…"),
      account: tr("Moje konto na stronie sieci…") };
    return kinds.filter((k) => (p.links || []).includes(k) || (k === "register" && ownAccountWindow(p, k)))
      .map((k) => ({ type: "link", kind: k, label: labels[k], onclick: () => (k === "register" ? registerAccount(p) : protocolLink(p, k)) }));
  }

  /** Czy wtyczka sieci ma własne okno konta `window` (`add`, `register`, `edit`, `password`, `remove`; od 0.9.30). */
  const ownAccountWindow = (p, window) => !!p && p.enabled && (p.account_windows || []).includes(window);

  /** Okno konta wtyczki zamiast okna programu – czeka, aż się zamknie. `status`: `saved` (z `account`), `closed` albo
   *  `default` – pokaż okno programu (wtyczka nie ma własnego albo zawiodła, a użytkownik się zgodził). */
  async function accountWindow(p, window, account = null) {
    if (!ownAccountWindow(p, window)) return { status: "default" };
    let r;
    try {
      r = await invoke("account_window", { window, protocol: account === null ? p.id : null, account });
    } catch (e) {
      notice(e);
      return { status: "closed" };
    }
    if (r.status !== "failed") return r;
    const go = await confirm(tr("Okno konta {name}", { name: p.name }),
      tr("Wtyczka nie pokazała okna konta: {error}. Czy otworzyć okno programu?", { error: r.error }));
    return { status: go ? "default" : "closed" };
  }

  /** Rejestracja w sieci z wtyczki (wzór: okno rejestracji wtyczki sieci GG). Konto zakłada się na
   *  stronie sieci (dane i potwierdzenie telefonem – nie da się tego zrobić w programie); potem
   *  numer i hasło trafiają do Hejki. Zwraca identyfikator dodanego konta albo null. */
  async function registerAccount(p) {
    const own = await accountWindow(p, "register");
    if (own.status !== "default") return own.status === "saved" ? own.account : null;
    if (!(p.links || []).includes("register")) return null;
    let id = null;
    // „Numer GG” → „numer GG” (tylko pierwsza litera – skróty w etykiecie zostają).
    const what = p.login.label.charAt(0).toLowerCase() + p.login.label.slice(1);
    const v = await ask({
      title: tr("Rejestracja w sieci {name}", { name: p.name }),
      text: [
        tr("1. Otwórz stronę rejestracji {name} – zakładasz tam konto i potwierdzasz je zgodnie ze wskazówkami sieci.", { name: p.name }),
        tr("2. Wpisz poniżej otrzymany {login} i hasło – Hejka doda konto.", { login: what }),
      ],
      fields: [
        { type: "link", label: tr("Otwórz stronę rejestracji {name}", { name: p.name }), onclick: () => protocolLink(p, "register") },
        { name: "jid", label: tr("Nowy {login}", { login: what }), max: p.login.max },
        { name: "password", label: tr("Hasło"), type: "password", max: 1024 },
        { name: "auto_connect", label: tr("Łącz przy starcie"), type: "checkbox", value: true },
      ],
      ok: tr("Dodaj konto"),
      validate: async (f) => {
        if (!f.password) return tr("Podaj hasło");
        try {
          id = await invoke("account_add", { account: { jid: f.jid, protocol: p.id, auto_connect: f.auto_connect },
            password: f.password });
          if (f.auto_connect) invoke("account_connect", { id, online: true }).catch(notice);
          return null;
        } catch (e) {
          return e;
        }
      },
    });
    return v ? id : null;
  }
  listen("plugins-changed", loadProtocols);
  listen("addons-changed", loadProtocols);

  return { setNoticeSink, noticeBar, openEvent, moreButton, moreFire, onBack, touch, sheet, closeSheet, refreshIcons, iconUrl, setFrameIcon, invoke, listen, $, h, pickPackage, fileBody, STATES, stateName, CHAT_STATES, notice, position, node, ask, askForm, focusField, confirm, popup, closePopups, back, time,
    smartDate, emoticons, emoticonsVersion, withEmoticons, emoticonNode, emojiText, skinReady, fragment, hook, setPluginStyles, hasTemplate, onTemplates, defineSkeleton,
    avatarNode, fillAvatar, onAvatars, netOf, protocolOf, accountLogin, accountName, accountShort, roomProtocolOf, hasFeature, transferPeer, stateDot, loadProtocols, protocolsReady,
    protocolLink, protocolLinkFields, registerAccount, ownAccountWindow, accountWindow,
    protocols: () => protocols };
})();
// Systemowe Wstecz w widoku (Android): okno główne woła Wstecz ramki (views.js), żeby najpierw zamknąć jej arkusz,
// podmenu albo okno pytania.
HejkaView.onBack(() => Hejka.back());
