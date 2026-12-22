// Lit (lit-html) – szablony okien bez ręcznego budowania DOM. Paczka bez zmian: vendor/lit-all.min.js
// (Lit 3.3.3, BSD-3-Clause – vendor/LICENSE-lit.txt; źródło: github.com/lit/dist, plik all/lit-all.min.js).
//
// Zasady w Hejce:
// • Tylko `html` + `render` do zwykłego DOM okna (bez Shadow DOM i bez LitElement ze stylami) – style skórki
//   i CSS okna działają jak dotąd, a CSP (`style-src 'self'`) nie dopuszcza stylów w kodzie.
// • Wartości w szablonie Lit wstawia jako tekst – dane z sieci są bezpieczne jak przy `textContent`.
//   Funkcje wstawiające surowy HTML (`unsafeHTML`, `unsafeSVG`, `unsafeStatic`, `unsafeCSS`) nie są udostępniane.
// • Plik jest modułem; klasyczne skrypty okna (`defer`) wykonują się po nim w kolejności z HTML, więc
//   `Lit` jest gotowy, gdy startują wspólne części (`common.js`, `mobile.js`, `forms.js`) i skrypt okna:
//     <link rel="modulepreload" href="vendor/lit-all.min.js">
//     <script type="module" src="lit.js"></script>
//     <script src="common.js" defer></script>
import * as L from "./vendor/lit-all.min.js";

window.Lit = Object.freeze({
  html: L.html,
  svg: L.svg,
  render: L.render,
  nothing: L.nothing,
  noChange: L.noChange,
  repeat: L.repeat,
  map: L.map,
  join: L.join,
  range: L.range,
  when: L.when,
  choose: L.choose,
  classMap: L.classMap,
  ifDefined: L.ifDefined,
  live: L.live,
  ref: L.ref,
  createRef: L.createRef,
  keyed: L.keyed,
  guard: L.guard,
  cache: L.cache,
  until: L.until,
});
