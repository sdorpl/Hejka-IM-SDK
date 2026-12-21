// Układ telefonu (etap 12d R0): wspólne komponenty, z których okna budują swój układ mobilny – funkcja
// `mobileLayout()` w pliku okna. Działają tylko w nowym interfejsie telefonu (`html.touch-modern`); na komputerze
// i w domyślnym interfejsie telefonu okno ma dotychczasowy układ. Logika okna (komendy, walidacja, zdarzenia)
// zostaje jedna – komponenty dostają dane i akcje z okna.
//
// K0 pasek widoku, K1 poziomy w widoku (Wstecz cofa poziom), K2 lista z wierszami 56–72 px, K3 akcja główna,
// K5 arkusz pytania, K10 krótki komunikat; od R1 – K4 formularz na cały ekran, K6 wybór kontaktu (na warstwie
// na cały ekran); K8 kreator krokowy – w forms.js. Wygląd – mobile.css (zmienne `--hk-m-*` ze skin-contract.json).
"use strict";

Hejka.m = (() => {
  const { h } = Hejka;
  const html = document.documentElement;
  /** Nowy interfejs telefonu włączony (klasa ustawiana przez common.js, może dojść po wczytaniu skórki). */
  const active = () => html.classList.contains("touch-modern");
  const currentWindow = () => window.__TAURI__.window.getCurrentWindow();
  // Android: widok w ramce okna głównego – ten ma własny pasek z „‹” i tytułem; okno z paskiem K0 prosi o jego
  // ukrycie (views.js, `HejkaView.ownBar`). Na komputerze (test trybu telefonu) okno jest osobne – nie ma czego ukrywać.

  /** Wykonuje `build()` raz, gdy nowy interfejs jest (albo stanie się) włączony; zwraca `true`, gdy już działa. */
  function whenActive(build) {
    if (active()) { build(); return true; }
    const mo = new MutationObserver(() => {
      if (!active()) return;
      mo.disconnect();
      build();
    });
    mo.observe(html, { attributes: true, attributeFilter: ["class"] });
    return false;
  }

  /** Zamyka okno (widok) – dno stosu poziomów. */
  const closeWindow = () => { currentWindow().close(); };

  // ------------------------------------------------------------ K0 + K1: widok z paskiem i poziomami
  /**
   * Korzeń układu mobilnego okna: pasek widoku (K0) i stos poziomów (K1). Jeden na okno.
   * `view.push({ title, body, actions, menu, search, onShow, onLeave })` – nowy poziom: `body` – treść,
   * `actions` – do 2 akcji ikonowych w pasku {icon, label, run}, `menu()` – pozycje „⋮” (jak `Hejka.popup`),
   * `search` – {placeholder, input(text)} – lupa w pasku i pole na żądanie.
   * Wstecz (systemowe, „‹”, Esc): zamyka wyszukiwanie, potem cofa poziom, na dnie – `onClose()` albo okno.
   */
  function view({ onClose } = {}) {
    const back = h("button", { type: "button", class: "m-bar-back", "aria-label": "Wstecz", title: "Wstecz" }, "‹");
    const title = h("h1", { class: "m-bar-title" });
    const tools = h("div", { class: "m-bar-tools" });
    const field = h("input", { type: "search", class: "m-bar-search", hidden: true, autocomplete: "off",
      maxlength: 256, "aria-label": "Szukaj" });
    const bar = h("header", { class: "m-bar" }, back, title, field, tools);
    const levels = h("div", { class: "m-levels" });
    const root = h("div", { class: "m-root" }, bar, levels);
    const stack = [];
    const top = () => stack[stack.length - 1] || null;

    function drawBar() {
      const lv = top();
      title.textContent = lv ? lv.title : "";
      const buttons = [];
      if (lv && lv.search && field.hidden) {
        buttons.push(h("button", { type: "button", class: "m-bar-action", "data-icon": "search", "aria-label": "Szukaj",
          title: "Szukaj", onclick: openSearch }));
      }
      for (const a of (lv && lv.actions ? lv.actions : []).slice(0, 2)) {
        buttons.push(h("button", { type: "button", class: "m-bar-action", "data-icon": a.icon || null,
          "aria-label": a.label, title: a.label, onclick: () => a.run() }, a.icon ? null : a.label));
      }
      if (lv && lv.menu) {
        buttons.push(h("button", { type: "button", class: "m-bar-action m-bar-more", "aria-label": "Więcej poleceń",
          title: "Więcej poleceń", onclick: (ev) => {
            ev.stopPropagation(); // kliknięcie na dokumencie zamyka menu
            const items = lv.menu();
            if (!items || !items.length) return;
            const r = ev.currentTarget.getBoundingClientRect();
            Hejka.popup(items, r.right, r.bottom);
          } }, "⋮"));
      }
      tools.replaceChildren(...buttons);
    }
    function openSearch() {
      const lv = top();
      if (!lv || !lv.search) return;
      field.placeholder = lv.search.placeholder || "Szukaj";
      field.value = "";
      field.hidden = false;
      title.hidden = true;
      drawBar();
      field.focus();
    }
    function closeSearch() {
      if (field.hidden) return false;
      field.hidden = true;
      title.hidden = false;
      field.value = "";
      const lv = top();
      if (lv && lv.search) lv.search.input("");
      drawBar();
      return true;
    }
    field.addEventListener("input", () => { const lv = top(); if (lv && lv.search) lv.search.input(field.value); });

    // `over` – poziom ruchomy nad nieruchomym (`m-over`, mobile.css): nowy wsuwa się z prawej nad poprzednim,
    // cofany wysuwa się i odsłania ten pod spodem.
    let finish = null; // koniec trwającego przejścia
    function show(lv, gone, prev) {
      if (finish) finish();
      for (const l of stack) l.el.hidden = l !== lv;
      drawBar();
      const animate = (gone || prev) && Hejka.touch.modern() && !Hejka.touch.reduced();
      if (animate) {
        const over = gone ? gone.el : lv.el;
        const cls = gone ? "view-out" : "view-in";
        if (prev) prev.el.hidden = false;
        over.classList.add("m-over", cls);
        const done = () => {
          if (finish !== done) return;
          finish = null;
          over.classList.remove("m-over", cls);
          if (gone) gone.el.remove();
          if (prev && top() !== prev) prev.el.hidden = true;
        };
        finish = done;
        over.addEventListener("animationend", (ev) => { if (ev.target === over) done(); });
        setTimeout(done, 400);
      } else if (gone) gone.el.remove();
      if (lv.onShow) lv.onShow();
    }
    const me = {
      el: root,
      /** Nowy poziom nad bieżącym (albo pierwszy). Zwraca poziom: {el, setTitle, refresh}. */
      push(opts) {
        closeSearch();
        const el = h("section", { class: "m-level" }, opts.body || null);
        const lv = { ...opts, el };
        lv.setTitle = (t) => { lv.title = String(t); if (top() === lv) drawBar(); };
        lv.refresh = () => { if (top() === lv) drawBar(); };
        const prev = top();
        if (prev && prev.onLeave) prev.onLeave();
        stack.push(lv);
        levels.append(el);
        show(lv, null, prev);
        return lv;
      },
      /** Cofa poziom; `false` – był tylko jeden (dno). */
      pop() {
        if (stack.length < 2) return false;
        closeSearch();
        const lv = stack.pop();
        if (lv.onLeave) lv.onLeave();
        show(top(), lv);
        return true;
      },
      /** Zostawia tylko pierwszy poziom (np. po zmianie danych, które unieważniają głębsze). */
      reset() { while (stack.length > 1) me.pop(); },
      depth: () => stack.length,
      top,
      /** Wstecz wewnątrz widoku; `false` – nie było czego cofnąć. */
      back: () => closeSearch() || me.pop(),
    };
    back.addEventListener("click", () => {
      if (Hejka.back()) return;
      if (onClose) onClose(); else closeWindow();
    });
    Hejka.onBack(() => active() && me.back());
    // Esc (komputer – test trybu telefonu, klawiatura fizyczna) jak Wstecz; przed obsługą Esc okna, która zamyka
    // całe okno, i przed zamykaniem menu w common.js (inaczej jedno naciśnięcie zamknęłoby arkusz i cofnęło poziom).
    window.addEventListener("keydown", (ev) => {
      if (ev.key !== "Escape" || !active() || ev.defaultPrevented) return;
      if (document.querySelector("dialog[open]")) return; // okno pytania zamyka się samo
      ev.preventDefault();
      ev.stopImmediatePropagation();
      if (Hejka.back()) return;
      if (onClose) onClose(); else closeWindow();
    }, true);
    mount(root);
    return me;
  }

  /** Wstawia korzeń do okna; pod `touch-modern` układ komputerowy okna znika (mobile.css), poza nim – korzeń. */
  function mount(root) {
    document.body.append(root);
    document.body.classList.add("m-built");
    const sync = () => HejkaView.ownBar(active());
    sync();
    new MutationObserver(sync).observe(html, { attributes: true, attributeFilter: ["class"] });
  }

  /**
   * Okno narzędziowe bez własnego układu telefonu (etap 12d R5): pasek widoku (K0) z tytułem i akcjami, a pod nim
   * dotychczasowa treść okna (bez `#notices`, skryptów i okien pytań) – używalna, nie przepisana.
   * Zwraca widok (`view`) – jego pierwszy poziom ma tę treść.
   */
  function adopt({ title, actions, onClose } = {}) {
    const body = [...document.body.children].filter((el) => el.id !== "notices"
      && !["SCRIPT", "DIALOG", "TEMPLATE"].includes(el.tagName) && !el.classList.contains("m-root"));
    const v = view({ onClose });
    v.push({ title, actions, body: h("div", { class: "m-adopt" }, body) });
    return v;
  }

  // ------------------------------------------------------------ K2: lista
  /**
   * Lista z wierszami ≥ 56 px. `row(item)` → {title, sub, icon, avatar (JID), open(), menu() → pozycje,
   * head (nagłówek arkusza akcji, jak w `Hejka.popup`), toggle: {checked, change(on), disabled}, disabled (wiersz
   * wyszarzony, bez działania), extra (węzeł pod podtytułem, np. pasek postępu – R2), cls (dodatkowa klasa)}. Dotknięcie – `open`,
   * a bez niego menu; przytrzymanie i „⋮” – menu. `empty` – {text, action: {label, run}} dla pustej listy
   * (akcja tylko wtedy, gdy poziom nie ma akcji głównej K3 z tym samym poleceniem).
   * Zwraca {el, update(items)}.
   */
  function list({ row, empty, label = "" } = {}) {
    const ul = h("ul", { class: "m-list", role: "list", "aria-label": label || null });
    const showMenu = (r, x, y) => {
      const items = r.menu ? r.menu() : null;
      if (items && items.length) Hejka.popup(items, x, y, r.head ? { head: r.head } : {});
    };
    function update(items) {
      if (!items.length) {
        ul.replaceChildren(h("li", { class: "m-empty" },
          h("p", {}, empty && empty.text ? empty.text : "Brak pozycji"),
          empty && empty.action ? h("button", { type: "button", class: "button m-empty-action",
            onclick: () => empty.action.run() }, empty.action.label) : null));
        return;
      }
      ul.replaceChildren(...items.map((item) => {
        const r = row(item);
        const lead = r.avatar ? Hejka.avatarNode(r.avatar, "avatar m-row-avatar")
          : h("span", { class: "m-row-icon", "data-icon": r.icon || null, "aria-hidden": "true" });
        const text = h("div", { class: "m-row-text" }, h("div", { class: "m-row-title" }, r.title),
          r.sub ? h("div", { class: "m-row-sub" }, r.sub) : null, r.extra || null);
        const end = h("div", { class: "m-row-end" });
        if (r.toggle) {
          const sw = h("input", { type: "checkbox", class: "m-switch", role: "switch", checked: !!r.toggle.checked,
            disabled: !!r.toggle.disabled, "aria-label": r.title });
          sw.addEventListener("click", (ev) => ev.stopPropagation());
          sw.addEventListener("change", () => r.toggle.change(sw.checked));
          end.append(sw);
        }
        if (r.menu) {
          end.append(h("button", { type: "button", class: "m-row-more", "aria-label": "Więcej poleceń", title: "Więcej poleceń",
            onclick: (ev) => {
              ev.stopPropagation();
              const b = ev.currentTarget.getBoundingClientRect();
              showMenu(r, b.right, b.bottom);
            } }, "⋮"));
        }
        if (r.open && !r.disabled) end.append(h("span", { class: "m-row-chevron", "aria-hidden": "true" }, "›"));
        const li = h("li", { class: ["m-row", r.disabled ? "m-row-disabled" : "", r.cls || ""].join(" ").trim(), tabindex: r.disabled ? "-1" : "0",
          role: "button", "aria-disabled": r.disabled ? "true" : null }, lead, text, end);
        li.addEventListener("click", (ev) => {
          if (r.disabled) return;
          if (r.open) return r.open();
          ev.stopPropagation(); // kliknięcie na dokumencie zamyka menu – to właśnie otwierane
          showMenu(r, ev.clientX, ev.clientY);
        });
        li.addEventListener("keydown", (ev) => { if (ev.key === "Enter") li.click(); });
        li.addEventListener("contextmenu", (ev) => {
          if (!r.menu) return;
          ev.preventDefault();
          showMenu(r, ev.clientX, ev.clientY);
        });
        return li;
      }));
    }
    return { el: ul, update };
  }

  // ------------------------------------------------------------ K7: lista przestawiana (etap 12d R2)
  /**
   * Lista z kolejnością: uchwyt „≡” w wierszu (przeciąganie palcem – `Hejka.touch.drag`) i w „⋮” „Wyżej/Niżej”
   * (widoczny odpowiednik gestu) oraz pozycje `row(item).menu()`. `row(item)` → {title, sub, icon, menu()}.
   * `change(items, index)` – nowa kolejność (index – nowe miejsce przestawionego), `empty` – jak w `list`.
   * Zwraca {el, update(items)}.
   */
  function reorder({ row, change, empty, label = "" } = {}) {
    const ul = h("ul", { class: "m-list m-reorder", role: "list", "aria-label": label || null });
    let items = [];
    function moveTo(i, j) {
      j = Math.max(0, Math.min(items.length - 1, j));
      if (i === j || i < 0 || i >= items.length) return;
      const next = [...items];
      const [x] = next.splice(i, 1);
      next.splice(j, 0, x);
      update(next);
      change(next, j);
      const li = ul.children[j];
      if (li) li.focus({ preventScroll: true });
    }
    function update(list) {
      items = [...list];
      if (!items.length) {
        ul.replaceChildren(h("li", { class: "m-empty" }, h("p", {}, empty && empty.text ? empty.text : "Brak pozycji"),
          empty && empty.action ? h("button", { type: "button", class: "button m-empty-action",
            onclick: () => empty.action.run() }, empty.action.label) : null));
        return;
      }
      ul.replaceChildren(...items.map((item, i) => {
        const r = row(item);
        const menu = () => [
          { label: "Wyżej", icon: "up", disabled: i === 0, action: () => moveTo(i, i - 1) },
          { label: "Niżej", icon: "down", disabled: i === items.length - 1, action: () => moveTo(i, i + 1) },
          ...(r.menu ? r.menu() : []),
        ];
        const handle = h("span", { class: "m-handle", "aria-hidden": "true", title: "Przeciągnij, aby przestawić" }, "≡");
        const more = h("button", { type: "button", class: "m-row-more", "aria-label": `Więcej poleceń: ${r.title}`,
          title: "Więcej poleceń", onclick: (ev) => {
            ev.stopPropagation();
            const b = ev.currentTarget.getBoundingClientRect();
            Hejka.popup(menu(), b.right, b.bottom);
          } }, "⋮");
        const li = h("li", { class: "m-row m-reorder-row", tabindex: "0", role: "listitem" }, handle,
          r.icon ? h("span", { class: "m-row-icon", "data-icon": r.icon, "aria-hidden": "true" }) : null,
          h("div", { class: "m-row-text" }, h("div", { class: "m-row-title" }, r.title),
            r.sub ? h("div", { class: "m-row-sub" }, r.sub) : null),
          h("div", { class: "m-row-end" }, more));
        li.addEventListener("click", (ev) => {
          ev.stopPropagation();
          Hejka.popup(menu(), ev.clientX, ev.clientY);
        });
        li.addEventListener("contextmenu", (ev) => { ev.preventDefault(); Hejka.popup(menu(), ev.clientX, ev.clientY); });
        // Klawiatura fizyczna: Alt+↑/↓ przestawia (jak „Wyżej/Niżej”).
        li.addEventListener("keydown", (ev) => {
          if (ev.altKey && ev.key === "ArrowUp") { ev.preventDefault(); moveTo(i, i - 1); }
          else if (ev.altKey && ev.key === "ArrowDown") { ev.preventDefault(); moveTo(i, i + 1); }
          else if (ev.key === "Enter") li.click();
        });
        // Przeciąganie za uchwyt: wiersz idzie za palcem, sąsiednie robią mu miejsce; puszczenie – nowe miejsce.
        let step = 56;
        const target = (dy) => Math.max(0, Math.min(items.length - 1, i + Math.round(dy / step)));
        Hejka.touch.drag(handle, {
          move(dy) {
            step = li.offsetHeight || 56;
            li.classList.add("m-dragging");
            li.style.transform = `translateY(${dy}px)`;
            const j = target(dy);
            [...ul.children].forEach((x, k) => {
              if (x === li) return;
              const shift = j > i && k > i && k <= j ? -step : j < i && k < i && k >= j ? step : 0;
              x.style.transform = shift ? `translateY(${shift}px)` : "";
            });
          },
          end(dy) {
            [...ul.children].forEach((x) => { x.style.transform = ""; x.classList.remove("m-dragging"); });
            moveTo(i, target(dy));
          },
        });
        return li;
      }));
    }
    return { el: ul, update };
  }

  // ------------------------------------------------------------ K3: akcja główna
  /** Wyraźny przycisk u dołu poziomu (pełna szerokość) albo – z `fab` – pływający okrągły „+”. */
  function primary({ label, icon, run, fab = false }) {
    if (fab) {
      return h("button", { type: "button", class: "m-fab", "aria-label": label, title: label,
        "data-icon": icon || null, onclick: () => run() }, icon ? null : "+");
    }
    // Bez przekazania kliknięcia do dokumentu – to zamyka menu, a akcja może właśnie otworzyć arkusz (R2).
    return h("div", { class: "m-primary-box" },
      h("button", { type: "button", class: "button m-primary", "data-icon": icon || null,
        onclick: (ev) => { ev.stopPropagation(); run(); } }, label));
  }

  // ------------------------------------------------------------ K5: arkusz pytania
  // Od R1 każde pytanie programu (`Hejka.ask`/`confirm`, common.js) jest pod `touch-modern` arkuszem – tu tylko
  // nazwy dla okien budujących układ telefonu.
  const ask = (opts) => Hejka.ask(opts);
  const confirm = (title, text, ok = "Tak", cancel = "Nie") => Hejka.confirm(title, text, ok, cancel);

  // ------------------------------------------------------------ warstwa pełnoekranowa (K4, K6)
  // Warstwa nad całym oknem (także nad widokami w oknie głównym): pasek K0 z „‹” i tytułem, treść przewijana.
  // Wstecz systemu, „‹” i Esc zamykają najwyższą warstwę (po arkuszu i menu, przed poziomami widoku –
  // obsługa zarejestrowana przed `view()`).
  const layers = [];
  Hejka.onBack(() => {
    const top = layers[layers.length - 1];
    if (!top) return false;
    top.cancel();
    return true;
  });
  window.addEventListener("keydown", (ev) => {
    if (ev.key !== "Escape" || !layers.length || ev.defaultPrevented) return;
    if (document.querySelector("dialog[open], .sheet-layer")) return;
    ev.preventDefault();
    ev.stopImmediatePropagation();
    layers[layers.length - 1].cancel();
  }, true);

  /**
   * `layer({ title, cls, parts, actions, onCancel })` – {el, body, close(), setTitle(t)}. `actions` – do dwóch
   * akcji paska {label, icon, run, cls}; bez ikony – przycisk z napisem (np. „Zapisz”). `onCancel` – „‹”/Wstecz.
   */
  function layer({ title = "", cls = "", parts = [], actions = [], onCancel }) {
    const back = h("button", { type: "button", class: "m-bar-back", "aria-label": "Wstecz", title: "Wstecz" }, "‹");
    const head = h("h1", { class: "m-bar-title" }, title);
    const tools = h("div", { class: "m-bar-tools" }, actions.slice(0, 2).map((a) => h("button", {
      type: "button", class: `m-bar-action${a.icon ? "" : " m-bar-text"} ${a.cls || ""}`.trim(), "data-icon": a.icon || null,
      "aria-label": a.label, title: a.label, onclick: () => a.run() }, a.icon ? null : a.label)));
    const body = h("div", { class: "m-layer-body" }, parts);
    const el = h("div", { class: `m-layer ${cls}`.trim(), role: "dialog", "aria-modal": "true", "aria-label": title || null },
      h("header", { class: "m-bar" }, back, head, tools), body);
    const me = {
      el, body,
      cancel: () => { if (onCancel) onCancel(); else me.close(); },
      close() {
        const i = layers.indexOf(me);
        if (i >= 0) layers.splice(i, 1);
        el.remove();
      },
      setTitle(t) { head.textContent = String(t); },
    };
    back.addEventListener("click", () => me.cancel());
    layers.push(me);
    document.body.append(el);
    if (!Hejka.touch.reduced()) el.classList.add("view-in");
    return me;
  }
  /** Zamyka najwyższą warstwę (Wstecz okna głównego); `false` – żadnej nie było. */
  function closeTop() {
    const top = layers[layers.length - 1];
    if (!top) return false;
    top.cancel();
    return true;
  }

  // ------------------------------------------------------------ K4: formularz pełnoekranowy
  /**
   * Formularz na cały ekran – te same opcje i wynik co `Hejka.ask` (wartości albo null): etykiety nad polami
   * 48 px, przycisk wykonania („OK”, np. „Dodaj”) w pasku, „‹”/Wstecz = Anuluj, błąd walidacji nad polami
   * przewijany do widoku. Poza nowym interfejsem – zwykłe okno pytania.
   */
  function form(opts) {
    if (!active()) return Hejka.ask(opts);
    return new Promise((resolve) => {
      let done = false;
      let ly = null;
      const finish = (v) => {
        if (done) return;
        done = true;
        if (ly) ly.close();
        resolve(v);
      };
      const f = Hejka.askForm({ ...opts, cancel: null }, finish);
      const err = f.querySelector(".error");
      // Błąd zaraz pod paskiem (pola mogą być przewinięte, klawiatura zasłania dół).
      if (err) f.prepend(err);
      ly = layer({ title: opts.title || "", cls: "m-form", parts: [f], onCancel: () => finish(null),
        actions: [{ label: opts.ok || "OK", cls: "m-bar-ok", run: () => f.requestSubmit() }] });
      new MutationObserver(() => { if (err.textContent) err.scrollIntoView({ block: "nearest" }); })
        .observe(err, { childList: true, characterData: true, subtree: true });
      const first = [...f.querySelectorAll("input:not([type=checkbox]), textarea")].find((x) => !x.value);
      if (first && opts.focus !== false) Hejka.focusField(first);
    });
  }

  // ------------------------------------------------------------ K6: wybór kontaktu
  /** Najdłuższy adres wpisany ręcznie (jak pole „Identyfikator” – 3071 znaków, granica rdzenia). */
  const MAX_ADDRESS = 3071;
  /**
   * Adres wpisany ręcznie dla konta `accountJid`: bez spacji wokół i przedrostka `xmpp:`; konto sieci z wtyczki
   * bez „@” w tekście – login sieci, dopisywana domena konta (jak zaproszenie do konferencji). Zwraca adres
   * albo {error}. Pełne sprawdzenie (znaki, części adresu) – w rdzeniu (komenda, do której idzie adres).
   */
  function typedAddress(text, accountJid) {
    let t = String(text || "").trim().replace(/^xmpp:/i, "");
    if (!t) return { error: "Wpisz adres" };
    if (t.length > MAX_ADDRESS) return { error: "Adres jest za długi" };
    if (/\s/.test(t)) return { error: "Adres nie może zawierać spacji" };
    const net = Hejka.netOf(accountJid);
    if (!t.includes("@")) {
      if (!net) return { error: "Adres ma postać nazwa@serwer" };
      t = `${t}@${net}`;
    }
    return t;
  }

  /**
   * Pełnoekranowy wybór kontaktu: pole „Szukaj albo wpisz adres”, ostatnie rozmowy na górze, potem kontakty
   * (dostępni pierwsi); wpisany adres – wiersz „Wpisz adres: …” (druga droga, `typed`).
   * Opcje: `title`, `note` (napis pod polem), `accounts` – konta [{id, jid}] (wybór konta dla wpisanego adresu,
   * filtr kontaktów), `account` – konto wybrane na starcie, `only(c)` – filtr kontaktów, `typed` – zgoda na adres
   * wpisany ręcznie (domyślnie tak), `recent` – ostatnie rozmowy (domyślnie tak).
   * Wynik: {account, jid, name, typed} albo null. Poza nowym interfejsem – null (okno woła zwykłe pytanie).
   */
  function pickContact(opts = {}) {
    if (!active()) return Promise.resolve(null);
    const accounts = opts.accounts || [];
    const allowTyped = opts.typed !== false && accounts.length > 0;
    return new Promise((resolve) => {
      let done = false;
      let ly = null;
      const finish = (v) => {
        if (done) return;
        done = true;
        if (ly) ly.close();
        resolve(v);
      };
      let account = accounts.some((a) => a.id === opts.account) ? opts.account : (accounts[0] || {}).id;
      const field = h("input", { type: "search", class: "m-pick-field", maxlength: MAX_ADDRESS, autocomplete: "off",
        autocapitalize: "off", spellcheck: "false", enterkeyhint: "go",
        placeholder: allowTyped ? "Szukaj albo wpisz adres" : "Szukaj", "aria-label": allowTyped ? "Szukaj albo wpisz adres" : "Szukaj" });
      const err = h("p", { class: "error m-pick-error", role: "alert" });
      const chips = accounts.length > 1 ? h("div", { class: "m-chips", role: "radiogroup", "aria-label": "Konto" }) : null;
      const drawChips = () => {
        if (!chips) return;
        chips.replaceChildren(...accounts.map((a) => h("button", { type: "button", class: "m-chip", role: "radio",
          "aria-checked": String(a.id === account), onclick: () => { account = a.id; drawChips(); draw(); } },
        Hejka.accountName(a.jid))));
      };
      const typedList = list({ label: "Wpisany adres", row: (r) => r });
      const typedRow = h("div", { class: "m-pick-typed", hidden: true }, typedList.el);
      const recentHead = h("h2", { class: "m-section" }, "Ostatnie rozmowy");
      const recentList = list({ label: "Ostatnie rozmowy", row: (c) => contactRow(c) });
      const allHead = h("h2", { class: "m-section" }, "Kontakty");
      const allList = list({ label: "Kontakty", row: (c) => contactRow(c),
        empty: { text: allowTyped ? "Brak kontaktów – wpisz adres w polu u góry." : "Brak kontaktów." } });
      const parts = [h("div", { class: "m-pick-head" }, opts.note ? h("p", { class: "m-pick-note" }, opts.note) : null,
        field, chips, err), typedRow, recentHead, recentList.el, allHead, allList.el];
      ly = layer({ title: opts.title || "Wybierz kontakt", cls: "m-pick", parts, onCancel: () => finish(null) });

      let contacts = [];
      let recent = [];
      let loaded = false;
      const many = () => accounts.length > 1;
      const accountOf = (id) => accounts.find((a) => a.id === id);
      function contactRow(c) {
        const a = accountOf(c.account);
        const sub = [c.name !== c.jid ? c.jid : "", many() && a ? Hejka.accountName(a.jid) : ""].filter(Boolean).join(" · ");
        return { title: c.name || c.jid, sub, avatar: c.jid,
          open: () => finish({ account: c.account, jid: c.jid, name: c.name || c.jid, typed: false }) };
      }
      const matches = (c, q) => !q || `${c.name} ${c.jid}`.toLowerCase().includes(q);
      const allowed = (c) => (!accounts.length || accounts.some((a) => a.id === c.account)) && (!opts.only || opts.only(c));
      function draw() {
        const q = field.value.trim().toLowerCase();
        err.textContent = "";
        const r = recent.filter((c) => matches(c, q)).slice(0, 8);
        const seen = new Set(r.map((c) => `${c.account}|${c.jid}`));
        const rest = contacts.filter((c) => matches(c, q) && (q || !seen.has(`${c.account}|${c.jid}`))).slice(0, 300);
        recentHead.hidden = !r.length;
        recentList.el.hidden = !r.length;
        recentList.update(r);
        allHead.hidden = !rest.length;
        // Pusta lista z napisem tylko po wczytaniu, bez wpisanego tekstu i bez ostatnich rozmów.
        allList.el.hidden = !rest.length && (!loaded || !!q || !!r.length);
        allList.update(rest);
        const t = field.value.trim();
        typedRow.hidden = !(allowTyped && t);
        if (!typedRow.hidden) {
          const acc = accountOf(account);
          const addr = typedAddress(t, acc ? acc.jid : "");
          const ok = typeof addr === "string";
          typedList.update([{ title: ok ? addr : t, icon: "message", open: pickTyped,
            sub: ok ? `Wpisany adres${many() && acc ? ` · ${Hejka.accountName(acc.jid)}` : ""}` : addr.error }]);
        }
      }
      function pickTyped() {
        const acc = accountOf(account);
        const addr = typedAddress(field.value, acc ? acc.jid : "");
        if (typeof addr !== "string") { err.textContent = addr.error; return; }
        finish({ account, jid: addr, name: addr, typed: true });
      }
      field.addEventListener("input", draw);
      field.addEventListener("keydown", (ev) => {
        if (ev.key !== "Enter") return;
        ev.preventDefault();
        // Enter: jedyny pasujący kontakt, a bez takiego – wpisany adres.
        const q = field.value.trim().toLowerCase();
        const keys = new Set();
        const one = [...recent, ...contacts].filter((c) => matches(c, q) && !keys.has(`${c.account}|${c.jid}`)
          && keys.add(`${c.account}|${c.jid}`));
        if (q && one.length === 1) finish({ account: one[0].account, jid: one[0].jid, name: one[0].name, typed: false });
        else if (allowTyped && q) pickTyped();
      });
      drawChips();
      draw();
      // Dane: wszyscy z listy kontaktów (także rozłączeni) i ostatnie rozmowy (z rozmówcami spoza listy).
      Promise.all([
        opts.contacts ? Promise.resolve(opts.contacts) : Hejka.invoke("roster_view", { filter: null, all: true })
          .then((groups) => groups.flatMap((g) => g.contacts)).catch(() => []),
        opts.recent === false ? Promise.resolve([]) : Hejka.invoke("recent_list").catch(() => []),
      ]).then(([cs, rs]) => {
        const seen = new Set();
        contacts = cs.filter((c) => allowed(c) && !seen.has(`${c.account}|${c.jid}`) && seen.add(`${c.account}|${c.jid}`));
        contacts.sort((x, y) => Number(x.availability === "unavailable") - Number(y.availability === "unavailable")
          || (x.name || x.jid).localeCompare(y.name || y.jid, I18n.language));
        recent = rs.filter((r) => r.kind === "chat").map((r) => ({ account: r.account, jid: r.jid, name: r.name,
          availability: r.availability })).filter(allowed);
        loaded = true;
        draw();
      });
      if (opts.focus) Hejka.focusField(field);
    });
  }

  // ------------------------------------------------------------ K10: krótki komunikat
  let snack = null;
  /** Wynik działania u dołu ekranu na `ms` (domyślnie 4 s), z opcjonalną akcją {label, run} (np. „Cofnij”). */
  function snackbar(text, { action, ms = 4000 } = {}) {
    if (!active()) { Hejka.notice(text); return; }
    if (snack) { snack.bar.remove(); clearTimeout(snack.timer); }
    const bar = h("div", { class: "undo-bar snackbar m-snack", role: "status" }, h("span", { class: "undo-text" }, String(text)),
      h("button", { type: "button", class: "undo-button", onclick: () => {
        bar.remove();
        if (action) action.run();
      } }, action ? action.label : "OK"));
    document.body.append(bar);
    const me = { bar, timer: setTimeout(() => bar.remove(), ms) };
    snack = me;
  }

  /**
   * Komunikat po zamknięciu okna (np. „Zainstalowano…”): widok w ramce prosi okno główne o krótki pasek
   * (views.js, `HejkaView.snackAfterClose`); osobne okno (komputer, test trybu telefonu) – krótki komunikat tutaj.
   */
  function snackbarAfterClose(text) {
    if (HejkaView.inFrame) HejkaView.snackAfterClose(String(text).slice(0, 300));
    else snackbar(text);
  }

  return { active, whenActive, view, adopt, list, reorder, snackbarAfterClose, primary, ask, confirm, snackbar, layer, closeTop, form, pickContact, typedAddress };
})();
