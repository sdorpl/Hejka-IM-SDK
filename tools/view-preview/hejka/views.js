// Widoki programu – jedno miejsce dla nawigacji między oknami.
//
// Komputer: każde okno programu to osobne okno systemu (otwiera je rdzeń – platform.rs). Telefon (Android): jedno
// okno, a okna programu to widoki – ramki `<iframe>` na stosie nad listą kontaktów w oknie głównym. Rdzeń mówi,
// który widok otworzyć albo zamknąć (`view-open`, `view-close`), a okno główne trzyma ramki i pasek widoku.
//
// Ten plik ma dwie części:
// • `HejkaView` – strona okna (każda, także okno główne): czy jest ramką widoku, rozmowa z oknem głównym
//   (tytuł, zamknięcie, własny pasek, komunikat po zamknięciu), Wstecz i znacznik „Napisz” dla pola pisania.
//   W ramce podmienia API Tauri na API okna głównego, więc `getCurrentWindow().close()` zamyka widok.
// • `HejkaViews.host(opcje)` – stos widoków okna głównego (tylko main.js): ramki, animacje wsuwania, zapas rozmowy,
//   systemowe Wstecz dla widoku na wierzchu.
//
// Plik wczytuje się przed common.js (podmiana API Tauri musi być pierwsza). Na podstawie AQQ-RS (app/ui/skin.js,
// app/ui/app.js „mobileViews”), MIT.
"use strict";

const HejkaView = (() => {
  // Ramka widoku: strona w `<iframe data-view>` okna głównego z tego samego źródła.
  let label = null;
  let parentApi = null;
  try {
    if (window.parent !== window && window.frameElement?.dataset.view) {
      label = window.frameElement.dataset.view;
      parentApi = window.parent.__TAURI__ || null;
    }
  } catch {
    label = null; // ramka z innego źródła – bez dostępu do okna głównego
  }
  const inFrame = !!label;
  const host = () => { try { return inFrame ? window.parent : null; } catch { return null; } };

  /** Wiadomość do okna głównego (main.js, `HejkaViews.host` – `message`). */
  const tell = (msg) => {
    if (inFrame) window.parent.postMessage({ hejkaView: label, ...msg }, location.origin);
  };

  // Strona w ramce korzysta z API Tauri okna głównego; „własne okno” to widok: close() zamyka widok (Wstecz do
  // poprzedniego), setTitle() zmienia tytuł paska widoku. Nasłuchy zdarzeń giną razem z ramką.
  if (inFrame && parentApi) {
    const view = Object.create(parentApi.window.getCurrentWindow());
    view.label = label;
    view.close = () => (tell({ close: true }), Promise.resolve());
    view.setTitle = (t) => (tell({ title: String(t).slice(0, 80) }), Promise.resolve());
    const unlisten = [];
    const listen = async (name, fn, opts) => {
      const u = await parentApi.event.listen(name, fn, opts);
      unlisten.push(u);
      return u;
    };
    window.addEventListener("pagehide", () => unlisten.splice(0).forEach((u) => { try { u(); } catch {} }));
    window.__TAURI__ = Object.assign({}, parentApi, {
      window: Object.assign({}, parentApi.window, { getCurrentWindow: () => view }),
      event: Object.assign({}, parentApi.event, { listen }),
    });
    try { window.__TAURI_INTERNALS__ = window.parent.__TAURI_INTERNALS__; } catch {}
  }

  // Wstecz tej strony: okno główne woła `hejkaBack` ramki na wierzchu, żeby najpierw zamknęła swój arkusz,
  // podmenu albo okno pytania. Strona dokłada obsługę przez `onBack` (najnowsza pierwsza).
  const backHandlers = [];
  window.hejkaBack = () => backHandlers.some((fn) => { try { return !!fn(); } catch { return false; } });

  return {
    /** Nazwa widoku (np. „chat”) albo `null` poza ramką. */
    label,
    /** Strona jest ramką widoku w oknie głównym (Android). */
    inFrame,
    tell,
    /** Ramka prosi o ukrycie paska widoku okna głównego (ma własny – mobile.js, K0). */
    ownBar: (on) => tell({ ownBar: !!on }),
    /** Krótki komunikat okna głównego po zamknięciu tego widoku (etap 12d R2). */
    snackAfterClose: (text) => tell({ snack: String(text) }),
    /** Obsługa Wstecz w tej stronie: `fn()` zwraca `true`, gdy coś zamknęła. */
    onBack(fn) { backHandlers.unshift(fn); },
    /** Wstecz całego programu (jak systemowe): w ramce – okno główne; `false`, gdy nie ma czego cofać. */
    back() {
      try { const p = host(); if (p && p.__hejkaBack) return !!p.__hejkaBack(); } catch {}
      return false;
    },
    /** Znacznik „Napisz” (okno główne, ważny 5 s): pole pisania rozmowy dostaje fokus z klawiaturą. */
    writeFresh() {
      try { return Date.now() - (Number(host().__hejkaWriteAt) || 0) < 5000; } catch { return false; }
    },
    /** Znacznik zużyty – fokus się udał. */
    writeUsed() { try { host().__hejkaWriteAt = 0; } catch {} },
  };
})();

const HejkaViews = (() => {
  /**
   * Stos widoków okna głównego. `opcje`:
   * `layer` – warstwa widoków (`#views`), `frames` – pojemnik ramek, `title` – tytuł paska widoku,
   * `warmChat` – wczytywać rozmowę zawczasu (Android), `onOpen()` – po otwarciu (np. zamknięcie menu),
   * `onSnack(text)` – komunikat po zamknięciu widoku.
   */
  function host({ layer, frames, title, warmChat: WARM_CHAT = false, onOpen = () => {}, onSnack = () => {} }) {
    const { invoke, listen, h } = Hejka;
    const views = [];
    const top = () => views[views.length - 1] || null;
    const animated = () => Hejka.touch.modern() && !Hejka.touch.reduced();

    let under = null; // widok odsłonięty pod wsuwanym – do końca animacji
    function reveal() {
      const t = top();
      views.forEach((v) => { v.frame.hidden = v !== t && v !== under; });
      layer.hidden = !t;
      layer.dataset.top = t ? t.label : "";
      // Okno z własnym paskiem widoku (układ telefonu, mobile.js – „‹”, tytuł, akcje): pasek okna głównego znika.
      layer.toggleAttribute("data-own-bar", !!(t && t.ownBar));
      if (t) title.textContent = t.title;
    }

    // `fromCore` – zamknięcie zlecił rdzeń (`view-close`): widok już zdjął ze stosu, więc bez `view_closed`.
    // Odesłane `view_closed` przychodziło po otwarciu nowego widoku o tej samej nazwie (np. okno wtyczki
    // zamknięte i od razu otwarte następne) i zamykało w rdzeniu ten nowy – nowe okno wtyczki dostawało „Anuluj”.
    function close(label, fromCore = false) {
      const i = views.findIndex((v) => v.label === label);
      if (i < 0) return;
      const [v] = views.splice(i, 1);
      if (!fromCore) invoke("view_closed", { label }).catch(() => {});
      // Zamknięta rozmowa – zapas na następne otwarcie, gdy telefon już nie animuje widoków.
      if (label === "chat") setTimeout(prewarmChat, 1500);
      // Nowy interfejs telefonu: zamykany widok wysuwa się w prawo nad odsłoniętym (bez animacji – od razu).
      if (animated() && !v.frame.hidden) {
        // Pod spodem inny widok – wysuwa się ramka; ostatni widok – cała warstwa widoków (z tytułem).
        const below = top();
        const moving = below ? v.frame : layer;
        if (below) below.frame.hidden = false;
        moving.classList.add("view-out");
        const done = () => {
          if (!v.frame.isConnected) return;
          v.frame.remove();
          moving.classList.remove("view-out");
          reveal();
        };
        moving.addEventListener("animationend", done, { once: true });
        setTimeout(done, 400);
        return;
      }
      v.frame.remove();
      reveal();
    }

    // Okno rozmowy wczytane zawczasu (telefon): ukryta ramka `chat.html` poza stosem widoków. Pierwsze
    // otwarcie rozmowy bierze gotową stronę (bez wczytywania skryptów, skórki i emotikon – na emulatorze
    // ~1,9 s), a widok tylko dociąga rozmowy (`hejkaViewShown` w chat.js). Po zamknięciu rozmowy – nowa ramka.
    // Tylko Android – w teście trybu telefonu na komputerze rozmowa to osobne okno.
    let warm = null;
    function prewarmChat() {
      if (!WARM_CHAT || warm || views.some((v) => v.label === "chat")) return;
      warm = h("iframe", { class: "view-frame", title: tr("Rozmowa"), hidden: true, dataset: { view: "chat" } });
      warm.src = "chat.html";
      frames.append(warm);
    }
    if (WARM_CHAT) {
      if (document.readyState === "complete") setTimeout(prewarmChat, 1500);
      else window.addEventListener("load", () => setTimeout(prewarmChat, 1500), { once: true });
    }

    /** Wsunięcie widoku z prawej (nowy interfejs telefonu, etap 13 D). */
    function slideIn(v) {
      if (!animated()) return;
      const shown = under;
      // Pierwszy widok – cała warstwa (z tytułem), kolejny – sama ramka nad poprzednim.
      const el = views.length === 1 ? layer : v.frame;
      el.classList.remove("view-in");
      void el.offsetWidth;
      el.classList.add("view-in");
      let over = false;
      const done = () => {
        if (over) return;
        over = true;
        el.classList.remove("view-in");
        if (under !== shown) return; // w trakcie wsunął się następny widok
        under = null;
        reveal();
      };
      el.addEventListener("animationend", done, { once: true });
      setTimeout(done, 500);
    }

    // Adres strony widoku: plik okna z kotwicą „#rodzaj” albo „#plugin:identyfikator” (strona wtyczki).
    const VIEW_URL = /^[a-z-]+\.html(#[a-z0-9-]*(:[a-z0-9_-]{1,64})?)?$/;

    /** Otwarcie widoku (albo przeniesienie otwartego na wierzch). Zwraca `false` przy złym adresie. */
    function open({ label, title: t, url }) {
      if (typeof label !== "string" || !label) return false;
      let v = views.find((x) => x.label === label);
      const before = top();
      if (v) {
        views.splice(views.indexOf(v), 1);
        views.push(v);
      } else if (label === "chat" && url === "chat.html" && warm?.isConnected) {
        const frame = warm;
        warm = null;
        frame.title = t;
        views.push(v = { label, title: t, frame });
        try { frame.contentWindow.hejkaViewShown?.(); } catch {}
      } else if (typeof url === "string" && VIEW_URL.test(url)) {
        const frame = h("iframe", { class: "view-frame", title: t, dataset: { view: label } });
        frame.src = url;
        frames.append(frame);
        views.push(v = { label, title: t, frame });
      } else {
        return false;
      }
      onOpen();
      if (before === v) { reveal(); return true; } // już na wierzchu – bez animacji
      under = animated() ? before : null;
      reveal();
      slideIn(v);
      return true;
    }

    // Rdzeń podaje stronę zawsze: ramka powstaje, gdy jej nie ma, choćby rdzeń uważał widok za otwarty.
    listen("view-open", (p) => { if (p) open(p); });
    listen("view-close", (label) => close(label, true));

    // Wiadomości ramek (`HejkaView.tell`) – tylko od ramki tego widoku i z tego samego źródła.
    window.addEventListener("message", (ev) => {
      const d = ev.data;
      if (ev.origin !== location.origin || !d || typeof d.hejkaView !== "string") return;
      const v = views.find((x) => x.label === d.hejkaView && x.frame.contentWindow === ev.source);
      if (!v) return;
      if (d.close) close(v.label);
      else if (typeof d.ownBar === "boolean") {
        v.ownBar = d.ownBar;
        reveal();
      } else if (typeof d.title === "string" && d.title) {
        v.title = d.title.slice(0, 80);
        reveal();
      } else if (typeof d.snack === "string" && d.snack.trim()) {
        onSnack(d.snack.trim().slice(0, 300));
      }
    });

    // Zmiana czcionki systemu (Android, MainActivity.onConfigurationChanged – bez odtwarzania aktywności): WebView
    // zmienia skalę tekstu w stronie okna głównego i w ramkach tworzonych później, więc otwarte ramki widoków
    // wczytują się od nowa (dane trzyma rdzeń; niezapisane zmiany w formularzu widoku przepadają).
    window.__hejkaFontScale = () => {
      for (const f of frames.querySelectorAll("iframe")) {
        try { f.contentWindow.location.reload(); } catch {}
      }
    };

    return {
      open,
      close,
      /** Liczba otwartych widoków. */
      count: () => views.length,
      /** Nazwa widoku na wierzchu albo `null`. */
      top: () => (top() ? top().label : null),
      /** Otwarty widok o tej nazwie. */
      has: (label) => views.some((v) => v.label === label),
      /** Wstecz dla widoku na wierzchu: najpierw jego warstwy (`hejkaBack` ramki), potem zamknięcie. */
      back() {
        const t = top();
        if (!t) return false;
        let handled = false;
        try { handled = !!t.frame.contentWindow.hejkaBack?.(); } catch {}
        if (!handled) close(t.label);
        return true;
      },
      /** „Napisz”: następna otwarta rozmowa daje fokus polu pisania (`HejkaView.writeFresh`). */
      markWrite() { window.__hejkaWriteAt = Date.now(); },
    };
  }

  return { host };
})();
