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
  const { node } = Hejka;
  // `html` to w tym pliku element <html>, więc znacznik szablonu Lit nazywa się `tpl`.
  const { html: tpl, nothing, live } = Lit;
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

  /** Akcja paska {label, icon, run, cls}; `text` – bez ikony przycisk z napisem w kolorze akcji (np. „Zapisz”). */
  const barAction = (a, text = false) => tpl`<button type="button" class=${`m-bar-action${text && !a.icon ? " m-bar-text" : ""} ${a.cls || ""}`.trim()}
    data-icon=${a.icon || nothing} aria-label=${a.label} title=${a.label} @click=${(ev) => barRun(ev, a)}>${a.icon ? nothing : a.label}</button>`;
  /** Kliknięcie na dokumencie zamyka menu – akcja może właśnie otwierać arkusz (np. „Wybierz dzień”). */
  function barRun(ev, a) {
    ev.stopPropagation();
    Hejka.closePopups();
    a.run();
  }

  /** Zamyka okno (widok) – dno stosu poziomów. */
  const closeWindow = () => { currentWindow().close(); };

  // ------------------------------------------------------------ K0 + K1: widok z paskiem i poziomami
  /**
   * Korzeń układu mobilnego okna: pasek widoku (K0) i stos poziomów (K1). Jeden na okno.
   * `view.push({ title, body, actions, menu, search, onShow, onLeave, onGone })` – nowy poziom: `body` – treść,
   * `actions` – do 2 akcji ikonowych w pasku {icon, label, run}, `menu()` – pozycje „⋮” (jak `Hejka.popup`),
   * `search` – {placeholder, input(text)} – lupa w pasku i pole na żądanie.
   * `onLeave` – poziom zasłonięty albo cofany, `onGone` – cofnięty i już poza oknem (po animacji).
   * Wstecz (systemowe, „‹”, Esc): zamyka wyszukiwanie, potem cofa poziom, na dnie – `onClose()` albo okno.
   */
  function view({ onClose } = {}) {
    const root = node(tpl`<div class="m-root"><header class="m-bar"></header><div class="m-levels"></div></div>`);
    const [bar, levels] = root.children;
    const stack = [];
    const top = () => stack[stack.length - 1] || null;
    let searching = false;

    const goBack = () => {
      if (Hejka.back()) return;
      if (onClose) onClose(); else closeWindow();
    };
    const openMenu = (ev) => {
      ev.stopPropagation(); // kliknięcie na dokumencie zamyka menu
      const items = top().menu();
      if (!items || !items.length) return;
      const r = ev.currentTarget.getBoundingClientRect();
      Hejka.popup(items, r.right, r.bottom);
    };
    const searchInput = (ev) => { const lv = top(); if (lv && lv.search) lv.search.input(ev.currentTarget.value); };
    function drawBar() {
      const lv = top() || {};
      Lit.render(tpl`<button type="button" class="m-bar-back" aria-label=${tr("Wstecz")} title=${tr("Wstecz")} @click=${goBack}>‹</button>
        <h1 class="m-bar-title" ?hidden=${searching}>${lv.title || ""}</h1>
        <input type="search" class="m-bar-search" ?hidden=${!searching} autocomplete="off" maxlength="256" aria-label=${tr("Szukaj")}
          placeholder=${(lv.search && lv.search.placeholder) || tr("Szukaj")} @input=${searchInput}>
        <div class="m-bar-tools">
          ${lv.search && !searching ? barAction({ label: tr("Szukaj"), icon: "search", run: openSearch }) : nothing}
          ${(lv.actions || []).slice(0, 2).map((a) => barAction(a))}
          ${lv.menu ? tpl`<button type="button" class="m-bar-action m-bar-more" aria-label=${tr("Więcej poleceń")} title=${tr("Więcej poleceń")}
            @click=${openMenu}>⋮</button>` : nothing}
        </div>`, bar);
    }
    drawBar();
    const field = bar.querySelector(".m-bar-search");
    function openSearch() {
      const lv = top();
      if (!lv || !lv.search) return;
      field.value = "";
      searching = true;
      drawBar();
      field.focus();
    }
    function closeSearch() {
      if (!searching) return false;
      searching = false;
      field.value = "";
      const lv = top();
      if (lv && lv.search) lv.search.input("");
      drawBar();
      return true;
    }

    // `over` – poziom ruchomy nad nieruchomym (`m-over`, mobile.css): nowy wsuwa się z prawej nad poprzednim,
    // cofany wysuwa się i odsłania ten pod spodem.
    let finish = null; // koniec trwającego przejścia
    const leave = (lv) => { lv.el.remove(); if (lv.onGone) lv.onGone(); };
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
          if (gone) leave(gone);
          if (prev && top() !== prev) prev.el.hidden = true;
        };
        finish = done;
        over.addEventListener("animationend", (ev) => { if (ev.target === over) done(); });
        setTimeout(done, 400);
      } else if (gone) leave(gone);
      if (lv.onShow) lv.onShow();
    }
    const me = {
      el: root,
      /** Nowy poziom nad bieżącym (albo pierwszy). Zwraca poziom: {el, setTitle, refresh}. */
      push(opts) {
        closeSearch();
        const el = node(tpl`<section class="m-level">${opts.body || nothing}</section>`);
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
    Hejka.onBack(() => active() && me.back());
    // Esc (komputer – test trybu telefonu, klawiatura fizyczna) jak Wstecz; przed obsługą Esc okna, która zamyka
    // całe okno, i przed zamykaniem menu w common.js (inaczej jedno naciśnięcie zamknęłoby arkusz i cofnęło poziom).
    window.addEventListener("keydown", (ev) => {
      if (ev.key !== "Escape" || !active() || ev.defaultPrevented) return;
      if (document.querySelector("dialog[open]")) return; // okno pytania zamyka się samo
      ev.preventDefault();
      ev.stopImmediatePropagation();
      goBack();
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
    v.push({ title, actions, body: tpl`<div class="m-adopt">${body}</div>` });
    return v;
  }

  // ------------------------------------------------------------ K2: lista
  /**
   * Lista z wierszami ≥ 56 px. `row(item)` → {title, sub, icon, avatar (JID), open(), menu() → pozycje,
   * glyph (znak zamiast ikony, np. „#”), room (ikona zastępuje awatar pokoju – wspólny kształt awatarów),
   * head (nagłówek arkusza akcji, jak w `Hejka.popup`), toggle: {checked, change(on), disabled}, disabled (wiersz
   * wyszarzony, bez działania), badge (liczba albo „•” – nieprzeczytane), extra (węzeł pod podtytułem, np. pasek postępu – R2), cls (dodatkowa klasa)}. Dotknięcie – `open`,
   * a bez niego menu; przytrzymanie i „⋮” – menu. `empty` – {text, action: {label, run}} dla pustej listy
   * (akcja tylko wtedy, gdy poziom nie ma akcji głównej K3 z tym samym poleceniem).
   * Nagłówek w środku listy: {section, open() – zwijanie, folded, count, cls}. Zwraca {el, update(items)}.
   */
  function list({ row, empty, label = "" } = {}) {
    const ul = listNode("m-list", label);
    const showMenu = (r, x, y) => {
      const items = r.menu ? r.menu() : null;
      if (items && items.length) Hejka.popup(items, x, y, r.head ? { head: r.head } : {});
    };
    const sectionView = (r) => (r.open
      ? tpl`<li class=${`m-section m-section-fold ${r.cls || ""}`.trim()} role="button" tabindex="0" aria-expanded=${String(!r.folded)}
        @click=${() => r.open()} @keydown=${(ev) => { if (ev.key === "Enter") r.open(); }}><span class="m-section-mark"
        aria-hidden="true">${r.folded ? "▸" : "▾"}</span><span class="m-section-name">${r.section}</span>${r.count
        ? tpl`<span class="m-section-count">${r.count}</span>` : nothing}</li>`
      : tpl`<li class=${`m-section ${r.cls || ""}`.trim()}>${r.section}</li>`);
    const rowView = (item) => {
      const r = row(item);
      if (r.section) return sectionView(r);
      const click = (ev) => {
        if (r.disabled) return;
        if (r.open) { r.open(); return; }
        ev.stopPropagation(); // kliknięcie na dokumencie zamyka menu – to właśnie otwierane
        showMenu(r, ev.clientX, ev.clientY);
      };
      const context = (ev) => {
        if (!r.menu) return;
        ev.preventDefault();
        showMenu(r, ev.clientX, ev.clientY);
      };
      return tpl`<li class=${["m-row", r.disabled ? "m-row-disabled" : "", r.cls || ""].filter(Boolean).join(" ")} role="button"
        tabindex=${r.disabled ? "-1" : "0"} aria-disabled=${r.disabled ? "true" : nothing} @click=${click} @contextmenu=${context}
        @keydown=${(ev) => { if (ev.key === "Enter") ev.currentTarget.click(); }}>
        ${r.avatar ? Hejka.avatarNode(r.avatar, "avatar m-row-avatar") : rowIcon(r.icon, r.glyph, r.room)}
        ${rowText(r)}
        <div class="m-row-end">
          ${r.badge ? tpl`<span class="m-badge" title=${r.badgeTitle || tr("Nieprzeczytane")}>${r.badge}</span>` : nothing}
          ${r.toggle ? tpl`<input type="checkbox" class="m-switch" role="switch" aria-label=${r.title} .checked=${live(!!r.toggle.checked)}
            ?disabled=${!!r.toggle.disabled} @click=${(ev) => ev.stopPropagation()} @change=${(ev) => r.toggle.change(ev.currentTarget.checked)}>` : nothing}
          ${r.menu ? moreView(tr("Więcej poleceń"), (x, y) => showMenu(r, x, y)) : nothing}
          ${r.open && !r.disabled ? tpl`<span class="m-row-chevron" aria-hidden="true">›</span>` : nothing}
        </div></li>`;
    };
    return { el: ul, update: (items) => Lit.render(items.length ? items.map(rowView) : emptyView(empty), ul) };
  }

  const listNode = (cls, label) => node(tpl`<ul class=${cls} role="list" aria-label=${label || nothing}></ul>`);
  const rowIcon = (icon, glyph, room) => tpl`<span class=${`m-row-icon${room ? " m-row-room" : ""}`} data-icon=${(!glyph && icon) || nothing}
    aria-hidden="true">${glyph || nothing}</span>`;
  const rowText = (r) => tpl`<div class="m-row-text"><div class="m-row-title">${r.title}</div>${r.sub
    ? tpl`<div class="m-row-sub">${r.sub}</div>` : nothing}${r.extra || nothing}</div>`;
  /** Przycisk „⋮” wiersza; `open(x, y)` – menu przy przycisku. */
  const moreView = (label, open) => tpl`<button type="button" class="m-row-more" aria-label=${label} title=${tr("Więcej poleceń")} @click=${(ev) => {
    ev.stopPropagation();
    const b = ev.currentTarget.getBoundingClientRect();
    open(b.right, b.bottom);
  }}>⋮</button>`;
  /** Pusta lista: napis i nieobowiązkowa akcja. */
  const emptyView = (empty) => tpl`<li class="m-empty"><p>${(empty && empty.text) || tr("Brak pozycji")}</p>${empty && empty.action
    ? tpl`<button type="button" class="button m-empty-action" @click=${() => empty.action.run()}>${empty.action.label}</button>` : nothing}</li>`;

  // ------------------------------------------------------------ K7: lista przestawiana (etap 12d R2)
  /**
   * Lista z kolejnością: uchwyt „≡” w wierszu (przeciąganie palcem – `Hejka.touch.drag`) i w „⋮” „Wyżej/Niżej”
   * (widoczny odpowiednik gestu) oraz pozycje `row(item).menu()`. `row(item)` → {title, sub, icon, menu()}.
   * `change(items, index)` – nowa kolejność (index – nowe miejsce przestawionego), `empty` – jak w `list`.
   * Zwraca {el, update(items)}.
   */
  function reorder({ row, change, empty, label = "" } = {}) {
    const ul = listNode("m-list m-reorder", label);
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
      Lit.render(items.length ? items.map(rowView) : emptyView(empty), ul);
    }
    function rowView(item, i) {
      const r = row(item);
      const menu = () => [
        { label: tr("Wyżej"), icon: "up", disabled: i === 0, action: () => moveTo(i, i - 1) },
        { label: tr("Niżej"), icon: "down", disabled: i === items.length - 1, action: () => moveTo(i, i + 1) },
        ...(r.menu ? r.menu() : []),
      ];
      // Klawiatura fizyczna: Alt+↑/↓ przestawia (jak „Wyżej/Niżej”).
      const key = (ev) => {
        if (ev.altKey && ev.key === "ArrowUp") { ev.preventDefault(); moveTo(i, i - 1); }
        else if (ev.altKey && ev.key === "ArrowDown") { ev.preventDefault(); moveTo(i, i + 1); }
        else if (ev.key === "Enter") ev.currentTarget.click();
      };
      return tpl`<li class="m-row m-reorder-row" tabindex="0" role="listitem" @keydown=${key}
        @click=${(ev) => { ev.stopPropagation(); Hejka.popup(menu(), ev.clientX, ev.clientY); }}
        @contextmenu=${(ev) => { ev.preventDefault(); Hejka.popup(menu(), ev.clientX, ev.clientY); }}>
        <span class="m-handle" aria-hidden="true" title=${tr("Przeciągnij, aby przestawić")} ${Lit.ref(dragBy)}>≡</span>
        ${r.icon ? rowIcon(r.icon) : nothing}${rowText(r)}
        <div class="m-row-end">${moreView(tr("Więcej poleceń: {title}", { title: r.title }), (x, y) => Hejka.popup(menu(), x, y))}</div></li>`;
    }
    /** Przeciąganie za uchwyt: wiersz idzie za palcem, sąsiednie robią mu miejsce; puszczenie – nowe miejsce.
     *  Uchwyt zostaje w swoim wierszu przy odświeżeniu, więc numer wiersza jest liczony w chwili ruchu. */
    const handles = new WeakSet();
    function dragBy(handle) {
      if (!handle || handles.has(handle)) return;
      handles.add(handle);
      const li = () => handle.closest("li");
      const index = () => [...ul.children].indexOf(li());
      let step = 56;
      const target = (i, dy) => Math.max(0, Math.min(items.length - 1, i + Math.round(dy / step)));
      Hejka.touch.drag(handle, {
        move(dy) {
          const el = li();
          const i = index();
          step = el.offsetHeight || 56;
          el.classList.add("m-dragging");
          el.style.transform = `translateY(${dy}px)`;
          const j = target(i, dy);
          [...ul.children].forEach((x, k) => {
            if (x === el) return;
            const shift = j > i && k > i && k <= j ? -step : j < i && k < i && k >= j ? step : 0;
            x.style.transform = shift ? `translateY(${shift}px)` : "";
          });
        },
        end(dy) {
          const i = index();
          [...ul.children].forEach((x) => { x.style.transform = ""; x.classList.remove("m-dragging"); });
          moveTo(i, target(i, dy));
        },
      });
    }
    return { el: ul, update };
  }

  // ------------------------------------------------------------ K3: akcja główna
  /** Wyraźny przycisk u dołu poziomu (pełna szerokość) albo – z `fab` – pływający okrągły „+”. */
  function primary({ label, icon, run, fab = false }) {
    if (fab) {
      return node(tpl`<button type="button" class="m-fab" aria-label=${label} title=${label} data-glyph data-icon=${icon || nothing}
        @click=${() => run()}>${icon ? nothing : "+"}</button>`);
    }
    // Bez przekazania kliknięcia do dokumentu – to zamyka menu, a akcja może właśnie otworzyć arkusz (R2).
    return node(tpl`<div class="m-primary-box"><button type="button" class="button m-primary" data-glyph data-icon=${icon || nothing}
      @click=${(ev) => { ev.stopPropagation(); run(); }}>${label}</button></div>`);
  }

  // ------------------------------------------------------------ K5: arkusz pytania
  // Od R1 każde pytanie programu (`Hejka.ask`/`confirm`, common.js) jest pod `touch-modern` arkuszem – tu tylko
  // nazwy dla okien budujących układ telefonu.
  const ask = (opts) => Hejka.ask(opts);
  const confirm = (title, text, ok = tr("Tak"), cancel = tr("Nie")) => Hejka.confirm(title, text, ok, cancel);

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
    const el = node(tpl`<div class=${`m-layer ${cls}`.trim()} role="dialog" aria-modal="true" aria-label=${title || nothing}>
      <header class="m-bar"><button type="button" class="m-bar-back" aria-label=${tr("Wstecz")} title=${tr("Wstecz")} @click=${() => me.cancel()}>‹</button>
        <h1 class="m-bar-title">${title}</h1>
        <div class="m-bar-tools">${actions.slice(0, 2).map((a) => barAction(a, true))}</div></header>
      <div class="m-layer-body">${parts}</div></div>`);
    const body = el.querySelector(".m-layer-body");
    const me = {
      el, body,
      cancel: () => { if (onCancel) onCancel(); else me.close(); },
      close() {
        const i = layers.indexOf(me);
        if (i >= 0) layers.splice(i, 1);
        el.remove();
      },
      setTitle(t) { el.querySelector(".m-bar-title").textContent = String(t); },
    };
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
    if (!t) return { error: tr("Wpisz adres") };
    if (t.length > MAX_ADDRESS) return { error: tr("Adres jest za długi") };
    if (/\s/.test(t)) return { error: tr("Adres nie może zawierać spacji") };
    const net = Hejka.netOf(accountJid);
    if (!t.includes("@")) {
      if (!net) return { error: tr("Adres ma postać nazwa@serwer") };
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
      const hint = allowTyped ? tr("Szukaj albo wpisz adres") : tr("Szukaj");
      const typedList = list({ label: tr("Wpisany adres"), row: (r) => r });
      const recentList = list({ label: tr("Ostatnie rozmowy"), row: (c) => contactRow(c) });
      const allList = list({ label: tr("Kontakty"), row: (c) => contactRow(c),
        empty: { text: allowTyped ? tr("Brak kontaktów – wpisz adres w polu u góry.") : tr("Brak kontaktów.") } });
      ly = layer({ title: opts.title || tr("Wybierz kontakt"), cls: "m-pick", parts: [], onCancel: () => finish(null) });
      /** Co pokazać (stan liczony w `draw`). */
      const st = { error: "", typed: false, recent: false, all: false, empty: false };
      const pickAccount = (a) => { account = a.id; draw(); };
      const drawPage = () => Lit.render(tpl`<div class="m-pick-head">
          ${opts.note ? tpl`<p class="m-pick-note">${opts.note}</p>` : nothing}
          <input type="search" class="m-pick-field" maxlength=${MAX_ADDRESS} autocomplete="off" autocapitalize="off" spellcheck="false"
            enterkeyhint="go" placeholder=${hint} aria-label=${hint} @input=${() => draw()} @keydown=${key}>
          ${accounts.length > 1 ? tpl`<div class="m-chips" role="radiogroup" aria-label=${tr("Konto")}>${accounts.map((a) => tpl`<button type="button"
            class="m-chip" role="radio" aria-checked=${String(a.id === account)} @click=${() => pickAccount(a)}>${Hejka.accountName(a.jid)}</button>`)}</div>` : nothing}
          <p class="error m-pick-error" role="alert">${st.error}</p>
        </div>
        <div class="m-pick-typed" ?hidden=${!st.typed}>${typedList.el}</div>
        <h2 class="m-section" ?hidden=${!st.recent}>${tr("Ostatnie rozmowy")}</h2>
        <div ?hidden=${!st.recent}>${recentList.el}</div>
        <h2 class="m-section" ?hidden=${!st.all}>${tr("Kontakty")}</h2>
        <div ?hidden=${!st.all && !st.empty}>${allList.el}</div>`, ly.body);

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
        const r = recent.filter((c) => matches(c, q)).slice(0, 8);
        const seen = new Set(r.map((c) => `${c.account}|${c.jid}`));
        const rest = contacts.filter((c) => matches(c, q) && (q || !seen.has(`${c.account}|${c.jid}`))).slice(0, 300);
        recentList.update(r);
        allList.update(rest);
        const t = field.value.trim();
        // Pusta lista z napisem tylko po wczytaniu, bez wpisanego tekstu i bez ostatnich rozmów.
        Object.assign(st, { error: "", recent: !!r.length, all: !!rest.length, empty: loaded && !q && !r.length, typed: allowTyped && !!t });
        if (st.typed) {
          const acc = accountOf(account);
          const addr = typedAddress(t, acc ? acc.jid : "");
          const ok = typeof addr === "string";
          typedList.update([{ title: ok ? addr : t, icon: "message", open: pickTyped,
            sub: ok ? many() && acc ? tr("Wpisany adres · {account}", { account: Hejka.accountName(acc.jid) }) : tr("Wpisany adres") : addr.error }]);
        }
        drawPage();
      }
      function pickTyped() {
        const acc = accountOf(account);
        const addr = typedAddress(field.value, acc ? acc.jid : "");
        if (typeof addr !== "string") { st.error = addr.error; drawPage(); return; }
        finish({ account, jid: addr, name: addr, typed: true });
      }
      function key(ev) {
        if (ev.key !== "Enter") return;
        ev.preventDefault();
        // Enter: jedyny pasujący kontakt, a bez takiego – wpisany adres.
        const q = field.value.trim().toLowerCase();
        const keys = new Set();
        const one = [...recent, ...contacts].filter((c) => matches(c, q) && !keys.has(`${c.account}|${c.jid}`)
          && keys.add(`${c.account}|${c.jid}`));
        if (q && one.length === 1) finish({ account: one[0].account, jid: one[0].jid, name: one[0].name, typed: false });
        else if (allowTyped && q) pickTyped();
      }
      drawPage();
      const field = ly.body.querySelector(".m-pick-field");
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
    const press = () => {
      bar.remove();
      if (action) action.run();
    };
    const bar = node(tpl`<div class="undo-bar snackbar m-snack" role="status"><span class="undo-text">${String(text)}</span><button
      type="button" class="undo-button" @click=${press}>${action ? action.label : "OK"}</button></div>`);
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
