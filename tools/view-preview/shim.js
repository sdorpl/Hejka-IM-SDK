// Podgląd widoku wtyczki (tools/view-preview): udawany Tauri dla prawdziwego plugin-view.js programu.
// Widoki – z pliku JSON (`?file=…`): wynik `hejka-view-check --json` (sprawdzony przez rdzeń programu) albo
// lista takich wyników. Kilka pozycji listy o tym samym `view` to strony jednego widoku: podgląd pokazuje pierwszą,
// a wybór elementu o etykiecie równej tytułowi innej strony podmienia treść (jak wtyczka), `back` wraca. Zdarzenia okna (`view-event`, `view-closed`) idą do strony podglądu (postMessage).
"use strict";
(() => {
  const q = new URLSearchParams(location.search);
  const phone = q.get("mode") === "phone";
  if (phone) {
    window.__HEJKA_TEST_PHONE__ = true;
    try { localStorage.setItem("hk-appearance", JSON.stringify({ touch: { modern: true } })); } catch { /* bez zapisu */ }
  }
  const listeners = {};
  // Wygląd okien wtyczki (`hejka-view-check --style --ui … --skin …`): `?style=plik.json`; `?skin=0` – bez skórki.
  const styled = q.get("style") ? fetch(q.get("style")).then((r) => r.json()) : Promise.resolve(null);
  let skinned = q.get("skin") !== "0";
  let views = [];
  let pages = [];
  let rev = 1;
  /** Odpowiedź „wtyczki”: inna strona tego samego widoku. */
  const answer = (args) => {
    const own = pages.filter((p) => p.view.view === args.view);
    const at = views.findIndex((v) => v.view.view === args.view);
    if (own.length < 2 || at < 0) return;
    const blocks = [...views[at].view.blocks, ...(views[at].view.tabs || []).flatMap((t) => t.blocks)];
    const item = args.item && args.value === null && args.menu === null
      && (blocks.find((b) => b.id === args.block)?.items || []).find((it) => it.id === args.item);
    const next = args.action === "back" ? own[0] : item && own.find((p) => p.view.title === item.label);
    if (!next) return;
    views[at] = { ...next, view: { ...next.view, rev: ++rev } };
    setTimeout(() => emit("plugin-views", null), 50);
  };
  const post = (msg) => { if (parent !== window) parent.postMessage({ frame: phone ? "phone" : "desk", ...msg }, "*"); };
  const ready = fetch(q.get("file") || "view.json").then((r) => r.json()).then((data) => {
    const list = Array.isArray(data) ? data : [data];
    pages = list.map((v) => (v.view && typeof v.view === "object" ? { account: 1, jid: "konto@siec", plugin: "Wtyczka", source: q.get("plugin") || "", ...v }
      : { account: 1, jid: "konto@siec", plugin: "Wtyczka", source: q.get("plugin") || "", view: v }));
    views = pages.filter((p, i) => pages.findIndex((x) => x.view.view === p.view.view) === i);
  }).catch((e) => post({ type: "error", text: String(e) }));
  const emit = (name, payload) => (listeners[name] || []).forEach((cb) => cb({ payload }));
  async function invoke(cmd, args) {
    await ready;
    switch (cmd) {
      case "plugin_views":
        return views;
      case "plugin_view_event": {
        const data = Object.fromEntries(Object.entries(args).filter(([k, v]) => v !== null && v !== undefined && k !== "account" && k !== "addon"));
        post({ type: "event", name: "view-event", data });
        answer(args);
        return null;
      }
      case "plugin_view_close":
        views = views.filter((v) => v.view.view !== args.view);
        post({ type: "event", name: "view-closed", data: { view: args.view } });
        emit("plugin-views", null);
        return null;
      case "plugin_view_style": {
        const st = await styled;
        return st ? { ...st, ...(skinned ? {} : { skin_css: "", templates: {} }) } : {};
      }
      case "skin_style": {
        const st = await styled;
        if (!st) throw new Error("podgląd: bez skórki");
        return { variables: [], css: "", templates: {}, ...(skinned ? st.skin : null), icons: [], builtin_templates: {},
          touch: phone ? { modern: true } : undefined };
      }
      default:
        throw new Error(`podgląd: bez polecenia ${cmd}`);
    }
  }
  class Win {
    setTitle() { return Promise.resolve(); }
    close() { post({ type: "closed" }); }
    onCloseRequested() { return Promise.resolve(() => {}); }
  }
  window.__TAURI__ = {
    core: { invoke },
    event: { listen: async (name, cb) => { (listeners[name] ||= []).push(cb); return () => {}; } },
    window: { Window: Win, getCurrentWindow: () => new Win() },
  };
  // Kroki po wczytaniu (zrzuty bez klikania): `?do=click:<selektor>|input:<selektor>::<tekst>|…`.
  addEventListener("load", () => {
    const steps = (q.get("do") || "").split("|").filter(Boolean);
    let t = 400;
    for (const st of steps) {
      setTimeout(() => {
        const [kind, rest] = [st.slice(0, st.indexOf(":")), st.slice(st.indexOf(":") + 1)];
        if (kind === "click") document.querySelector(rest)?.click();
        if (kind === "input") {
          const i = rest.indexOf("::");
          const el = document.querySelector(rest.slice(0, i));
          if (el) { el.value = rest.slice(i + 2); el.dispatchEvent(new Event("input", { bubbles: true })); }
        }
      }, t);
      t += 200;
    }
  });
  // Strona podglądu może podmienić widoki (np. po zmianie pliku) – `{type: "views", views}`.
  addEventListener("message", (e) => {
    if (e.data && e.data.type === "views") {
      views = e.data.views;
      emit("plugin-views", null);
    }
    if (e.data && e.data.type === "skin") { // przełącznik „Skórka” strony podglądu
      skinned = e.data.on;
      emit("skin-changed", null);
    }
  });
})();
