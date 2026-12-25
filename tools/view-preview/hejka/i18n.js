// Wielojęzyczność okien. Kluczem jest polski tekst z kodu; bez katalogu albo wpisu zostaje polski.
// Katalog bieżącego języka wstawia rdzeń przed skryptami strony (`window.__HEJKA_LANG__`, app/src/i18n.rs).
// Plik wczytuje się jako pierwszy skrypt każdego okna. Opis i zasady: docs/TLUMACZENIA.md.
//
// • `tr("Zakończ")`, `tr("Nie ma konta {jid}", { jid })` – tekst w kodzie okna,
// • `trn(n, "{n} kontakt", "{n} kontakty", "{n} kontaktów")` – odmiana przez liczby,
// • tekst i podpowiedzi zapisane w pliku HTML okna tłumaczą się same przy wczytaniu, a w szablonach
//   skórek (`common.js`, `buildTree`) – przy budowaniu elementu.
// Tylko teksty programu, nigdy dane z sieci. Wynik to zwykły tekst – wstawiaj go jak dotąd (`textContent`, Lit).
"use strict";

const I18n = (() => {
  let catalog = window.__HEJKA_LANG__ || null;
  // Widok na telefonie jest ramką w oknie głównym – bierze jego katalog.
  try { catalog ||= (window.parent !== window && window.parent.__HEJKA_LANG__) || null; } catch { /* obca ramka */ }
  const language = catalog ? catalog.language : "pl";
  // Zapis dat i godzin: angielski brytyjski – dzień przed miesiącem i 24 godziny, jak w reszcie programu.
  const locale = language === "en" ? "en-GB" : language;
  const texts = catalog ? catalog.texts : {};
  const entry = (key) => (Object.hasOwn(texts, key) ? texts[key] : undefined);

  const fill = (text, args) => (args
    ? text.replace(/\{(\w+)\}/g, (all, k) => (Object.hasOwn(args, k) ? String(args[k]) : all)) : text);

  function tr(text, args) {
    const t = entry(text);
    return fill(typeof t === "string" && t ? t : text, args);
  }

  const polishForm = (n) => (n === 1 ? 0
    : n % 10 >= 2 && n % 10 <= 4 && (n % 100 < 12 || n % 100 > 14) ? 1 : 2);
  let rules = null;

  function trn(n, one, few, many, args) {
    const forms = [one, few, many];
    const t = entry(forms.join("|"));
    let text = null;
    if (t && typeof t === "object") {
      rules ||= new Intl.PluralRules(language);
      text = t[rules.select(n)] || t.other;
    }
    return fill(text || forms[polishForm(n)], { ...args, n });
  }

  /** Liczba z kropką („12.3 KB”) w zapisie języka: po polsku z przecinkiem. */
  const decimal = (text) => (language === "pl" ? text.replace(".", ",") : text);

  // Atrybuty HTML z tekstem dla użytkownika (ta sama lista w tools/i18n.py).
  const ATTRIBUTES = ["title", "placeholder", "aria-label", "alt"];

  /** Tekst zapisany w pliku HTML okna albo szablonu skórki; odstępy wokół tekstu zostają. */
  function trHtml(text) {
    const key = text.trim().replace(/\s+/g, " ");
    const t = key && entry(key);
    return typeof t === "string" && t ? text.replace(/^(\s*)[^]*?(\s*)$/, (_, a, b) => a + t + b) : text;
  }

  /** Tłumaczy teksty zapisane w pliku HTML. */
  function translatePage(root) {
    const walker = document.createTreeWalker(root, NodeFilter.SHOW_TEXT);
    while (walker.nextNode()) {
      const node = walker.currentNode;
      if (/^(SCRIPT|STYLE)$/.test(node.parentNode.nodeName)) continue;
      const t = trHtml(node.data);
      if (t !== node.data) node.data = t;
    }
    for (const name of ATTRIBUTES) {
      for (const el of root.querySelectorAll(`[${name}]`)) el.setAttribute(name, tr(el.getAttribute(name)));
    }
  }

  if (catalog) {
    document.documentElement.lang = language;
    translatePage(document.documentElement);
  }

  return Object.freeze({ language, locale, decimal, tr, trn, trHtml, ATTRIBUTES });
})();
const { tr, trn } = I18n;
