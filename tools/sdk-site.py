#!/usr/bin/env python3
"""Witryna HTML z opisem SDK wtyczek Hejka IM: docs/WTYCZKI.md → docs/sdk.html.

Jedno źródło prawdy to docs/WTYCZKI.md; witryna jest z niego generowana (nie edytuj sdk.html ręcznie).
Wygląd – docs/style.css (ten sam co poradnik twórcy dodatków w programie).
Dodaje indeks API: wszystkie zdarzenia i akcje wtyczek JS i WASM w jednej tabeli z filtrem.

Użycie:
    python3 -I tools/sdk-site.py            # zapis docs/sdk.html
    python3 -I tools/sdk-site.py --check    # kod 1, gdy docs/sdk.html jest nieaktualny
"""

from __future__ import annotations

import html
import json
import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
SOURCE = ROOT / "docs" / "WTYCZKI.md"
STYLE_FROM = ROOT / "docs" / "style.css"
OUTPUT = ROOT / "docs" / "sdk.html"
EXAMPLES = ROOT / "examples"

PL = str.maketrans("ąćęłńóśźżĄĆĘŁŃÓŚŹŻ", "acelnoszzACELNOSZZ")


def slug(text: str, used: set[str]) -> str:
    base = re.sub(r"[^a-z0-9]+", "-", strip_md(text).translate(PL).lower()).strip("-") or "sekcja"
    s, n = base, 2
    while s in used:
        s, n = f"{base}-{n}", n + 1
    used.add(s)
    return s


def strip_md(text: str) -> str:
    return re.sub(r"[`*]", "", re.sub(r"\[([^\]]+)\]\([^)]+\)", r"\1", text))


def inline(text: str) -> str:
    """Znaczniki w wierszu: `kod`, **pogrubienie**, [odnośnik](adres); reszta ze znakami ucieczki."""
    out = []
    for i, part in enumerate(re.split(r"(`[^`]*`)", text)):
        if i % 2:
            out.append(f"<code>{html.escape(part[1:-1])}</code>")
            continue
        part = html.escape(part, quote=False)
        part = re.sub(r"\*\*(.+?)\*\*", r"<strong>\1</strong>", part)
        part = re.sub(
            r"\[([^\]]+)\]\(([^)\s]+)\)",
            lambda m: f'<a href="{html.escape(m.group(2))}">{m.group(1)}</a>',
            part,
        )
        out.append(part)
    s = "".join(out)
    return s.replace("(API 2)", '<span class="badge api2">API 2</span>')


def split_row(line: str) -> list[str]:
    """Komórki wiersza tabeli; `|` w `kodzie` nie dzieli komórek."""
    cells, cur, in_code = [], "", False
    for ch in line.strip().strip("|"):
        if ch == "`":
            in_code = not in_code
        if ch == "|" and not in_code:
            cells.append(cur.strip())
            cur = ""
        else:
            cur += ch
    cells.append(cur.strip())
    return cells


# --- Markdown → bloki -------------------------------------------------------------------------------------


def parse(md: str) -> list[dict]:
    blocks: list[dict] = []
    lines = md.splitlines()
    i = 0
    while i < len(lines):
        line = lines[i]
        if not line.strip():
            i += 1
        elif line.startswith("```"):
            lang = line[3:].strip()
            j = i + 1
            while j < len(lines) and not lines[j].startswith("```"):
                j += 1
            blocks.append({"t": "code", "lang": lang, "text": "\n".join(lines[i + 1 : j])})
            i = j + 1
        elif m := re.match(r"(#{1,4}) (.*)", line):
            blocks.append({"t": "h", "level": len(m.group(1)), "text": m.group(2)})
            i += 1
        elif line.startswith("|"):
            rows = []
            while i < len(lines) and lines[i].startswith("|"):
                if not re.fullmatch(r"\|[\s|:-]+\|?", lines[i].strip()):
                    rows.append(split_row(lines[i]))
                i += 1
            blocks.append({"t": "table", "head": rows[0], "rows": rows[1:]})
        elif re.match(r"(- |\d+\. )", line):
            ordered = bool(re.match(r"\d+\. ", line))
            items: list[str] = []
            while i < len(lines) and lines[i].strip():
                if re.match(r"(- |\d+\. )", lines[i]):
                    items.append(re.sub(r"^(- |\d+\. )", "", lines[i]))
                elif lines[i].startswith(" ") and items:
                    items[-1] += " " + lines[i].strip()
                else:
                    break
                i += 1
            blocks.append({"t": "list", "ordered": ordered, "items": items})
        else:
            para = []
            while i < len(lines) and lines[i].strip() and not re.match(r"(#|\||```|- |\d+\. )", lines[i]):
                para.append(lines[i].strip())
                i += 1
            blocks.append({"t": "p", "text": " ".join(para)})
    return blocks


# --- Indeks API -------------------------------------------------------------------------------------------


def names_of(cell: str) -> list[str]:
    head = cell.split("(")[0]
    return re.findall(r"`([^`]+)`", head)


def api_index(blocks: list[dict], anchors: dict[int, str]) -> list[dict]:
    """Zdarzenia i akcje z tabel pod nagłówkami „Zdarzenia…” i „Akcje…” (JS i WASM)."""
    entries = []
    section, runner, anchor = "", "JS", ""
    for n, b in enumerate(blocks):
        if b["t"] == "h":
            if b["level"] == 2:
                runner = "WASM" if "WASM" in b["text"] else "JS"
            section = b["text"]
            anchor = anchors.get(n, anchor)
            continue
        if b["t"] != "table":
            continue
        kind = "zdarzenie" if section.startswith("Zdarzenia") else "akcja" if section.startswith("Akcje") else None
        if not kind:
            continue
        head = [h.lower() for h in b["head"]]
        perm_col = head.index("uprawnienie") if "uprawnienie" in head else None
        for row in b["rows"]:
            first = row[0]
            api = "2" if "(API 2)" in first else "1"
            perm = row[perm_col] if perm_col is not None else ("network" if "socket" in first else "–")
            details = [c for k, c in enumerate(row[1:], start=1) if k != perm_col and c and c != "–"]
            for name in names_of(first):
                entries.append(
                    {
                        "name": name,
                        "kind": kind,
                        "runner": runner,
                        "api": api,
                        "perm": perm,
                        "details": details,
                        "anchor": anchor,
                    }
                )
    return entries


# --- Strona -----------------------------------------------------------------------------------------------


def render_blocks(blocks: list[dict], anchors: dict[int, str]) -> tuple[str, list[tuple[int, str, str]]]:
    out: list[str] = []
    toc: list[tuple[int, str, str]] = []
    open_section = False
    for n, b in enumerate(blocks):
        t = b["t"]
        if t == "h":
            if b["level"] == 1:
                continue
            if b["level"] == 2:
                if open_section:
                    out.append("</section>")
                out.append(f'<section id="{anchors[n]}" tabindex="-1">')
                open_section = True
                out.append(f"<h2>{inline(b['text'])}</h2>")
            else:
                tag = f"h{b['level']}"
                out.append(f'<{tag} id="{anchors[n]}">{inline(b["text"])}</{tag}>')
            toc.append((b["level"], anchors[n], b["text"]))
        elif t == "p":
            out.append(f"<p>{inline(b['text'])}</p>")
        elif t == "list":
            tag = "ol" if b["ordered"] else "ul"
            items = "".join(f"<li>{inline(x)}</li>" for x in b["items"])
            out.append(f"<{tag}>{items}</{tag}>")
        elif t == "table":
            head = "".join(f"<th>{inline(h)}</th>" for h in b["head"])
            rows = "".join("<tr>" + "".join(f"<td>{inline(c)}</td>" for c in r) + "</tr>" for r in b["rows"])
            out.append(f'<div class="table-wrap"><table><thead><tr>{head}</tr></thead><tbody>{rows}</tbody></table></div>')
        elif t == "code":
            out.append(code_box(b["lang"] or "kod", b["text"]))
    if open_section:
        out.append("</section>")
    return "\n".join(out), toc


def code_box(title: str, text: str) -> str:
    return (
        '<div class="code-wrap"><div class="code-head">'
        f"<span>{html.escape(title)}</span>"
        '<button type="button" class="copy-btn">Kopiuj</button></div>'
        f"<pre><code>{html.escape(text)}</code></pre></div>"
    )


def render_index(entries: list[dict]) -> str:
    rows = []
    for e in entries:
        kind_badge = "ev" if e["kind"] == "zdarzenie" else "act"
        api = '<span class="badge api2">API 2</span>' if e["api"] == "2" else '<span class="badge">API 1</span>'
        perm = inline(e["perm"]) if e["perm"] != "–" else '<span class="dim">–</span>'
        details = "<br>".join(inline(d) for d in e["details"])
        rows.append(
            f'<tr data-kind="{e["kind"]}" data-runner="{e["runner"]}" data-api="{e["api"]}">'
            f'<td><a href="#{e["anchor"]}"><code>{html.escape(e["name"])}</code></a></td>'
            f'<td><span class="badge {kind_badge}">{e["kind"]}</span></td>'
            f'<td><span class="badge">{e["runner"]}</span></td>'
            f"<td>{api}</td><td>{perm}</td><td>{details}</td></tr>"
        )
    events = sum(e["kind"] == "zdarzenie" for e in entries)
    return f"""<section id="indeks-api" tabindex="-1">
<h2>Indeks API</h2>
<p>Wszystkie zdarzenia (program → wtyczka) i akcje (wtyczka → program) – wtyczek JavaScript i protokołowych
(WASM) – w jednej tabeli. Nazwa prowadzi do pełnego opisu niżej.</p>
<div class="filter-bar">
  <input type="search" class="filter-input" id="api-filter" placeholder="Szukaj (np. contact, tab, storage, socket)…" aria-label="Szukaj w indeksie API">
  <span class="filter-count" id="api-count">{len(entries)} pozycji</span>
</div>
<div class="chips" role="group" aria-label="Zawężenie indeksu">
  <button type="button" class="chip" data-f="kind" data-v="zdarzenie" aria-pressed="false">Zdarzenia ({events})</button>
  <button type="button" class="chip" data-f="kind" data-v="akcja" aria-pressed="false">Akcje ({len(entries) - events})</button>
  <button type="button" class="chip" data-f="runner" data-v="JS" aria-pressed="false">Wtyczki JS</button>
  <button type="button" class="chip" data-f="runner" data-v="WASM" aria-pressed="false">Wtyczki WASM</button>
  <button type="button" class="chip" data-f="api" data-v="2" aria-pressed="false">Nowe w API 2</button>
</div>
<div class="table-wrap"><table id="api-table"><thead><tr>
<th>Nazwa</th><th>Rodzaj</th><th>Wtyczka</th><th>API</th><th>Uprawnienie</th><th>Dane, argumenty, uwagi</th>
</tr></thead><tbody>
{"".join(rows)}
</tbody></table></div>
</section>"""


def render_examples() -> tuple[str, int]:
    parts, count = [], 0
    for d in sorted(p for p in EXAMPLES.iterdir() if p.is_dir()):
        manifest = d / "addon.json"
        try:
            desc = json.loads(manifest.read_text(encoding="utf-8"))
        except (OSError, ValueError):
            continue
        plugin = desc.get("plugin")
        if desc.get("kind") != "plugin" or not isinstance(plugin, dict):
            continue
        script = d / str(plugin.get("script", ""))
        if not script.is_file():
            continue
        count += 1
        rel = d.relative_to(ROOT).as_posix()
        parts.append(
            f'<details class="example"><summary><strong>{html.escape(str(desc.get("name", d.name)))}</strong> '
            f'<span class="badge{" api2" if plugin.get("api") == 2 else ""}">API {html.escape(str(plugin.get("api")))}</span> '
            f"<code>{html.escape(rel)}/</code></summary>"
            f"<p>{html.escape(str(desc.get('description', '')))}</p>"
            + code_box(f"{rel}/addon.json", manifest.read_text(encoding="utf-8").rstrip())
            + code_box(f"{rel}/{script.name}", script.read_text(encoding="utf-8").rstrip())
            + "</details>"
        )
    body = "\n".join(parts)
    return (
        f"""<section id="przyklady-kod" tabindex="-1">
<h2>Przykłady – pełny kod</h2>
<p>Wtyczki z <code>examples/</code>, sprawdzane testami programu. Paczka:
<code>python3 -I tools/pack-addon.py examples/&lt;katalog&gt; &lt;nazwa&gt;.hjk</code>.</p>
{body}
</section>""",
        count,
    )


EXTRA_CSS = """
    .badge.api2 { background: var(--ok-bg); border-color: var(--ok-border); }
    .badge.ev { background: var(--accent-soft); border-color: var(--accent); color: var(--accent); }
    .badge.act { background: var(--warn-bg); border-color: var(--warn-border); }
    .dim { color: var(--fg-dim); }
    .chips { display: flex; flex-wrap: wrap; gap: 8px; margin: 0 0 12px; }
    .chip {
      border: 1px solid var(--border-strong); background: var(--bg-elevated); color: var(--fg);
      border-radius: 999px; padding: 4px 12px; font: inherit; font-size: 13px; cursor: pointer;
    }
    .chip[aria-pressed="true"] { background: var(--accent); border-color: var(--accent); color: var(--accent-fg); }
    #api-table td:first-child { white-space: nowrap; }
    .toc a.sub { padding-left: 26px; font-size: 13px; }
    details.example {
      border: 1px solid var(--border); border-radius: var(--radius); background: var(--bg-elevated);
      padding: 10px 14px; margin: 12px 0;
    }
    details.example summary { cursor: pointer; }
    .page-foot { color: var(--fg-dim); font-size: 12.5px; margin: 40px 0 20px; }
    @media (max-width: 720px) { .topbar a.btn { display: none; } }
"""

SCRIPT = """
    const metaScheme = document.querySelector('meta[name="color-scheme"]');
    const themeLabel = document.getElementById("theme-label");
    const mql = window.matchMedia("(prefers-color-scheme: dark)");
    function updateThemeLabel() {
      const v = metaScheme.content;
      themeLabel.textContent = v === "light" ? "Motyw: jasny" : v === "dark" ? "Motyw: ciemny" : "Motyw: system";
    }
    document.getElementById("theme-toggle").addEventListener("click", () => {
      const cur = metaScheme.content === "light" || metaScheme.content === "dark"
        ? metaScheme.content : (mql.matches ? "dark" : "light");
      const target = cur === "dark" ? "light" : "dark";
      if (target === (mql.matches ? "dark" : "light")) {
        try { localStorage.removeItem("hejka-docs-scheme"); } catch {}
        metaScheme.content = "light dark";
      } else {
        try { localStorage.setItem("hejka-docs-scheme", target); } catch {}
        metaScheme.content = target;
      }
      updateThemeLabel();
    });
    updateThemeLabel();

    const menuToggle = document.getElementById("menu-toggle");
    const sidebar = document.getElementById("sidebar");
    menuToggle.addEventListener("click", () => {
      menuToggle.setAttribute("aria-expanded", String(sidebar.classList.toggle("open")));
    });
    sidebar.addEventListener("click", (e) => {
      if (e.target.tagName === "A" && sidebar.classList.contains("open")) {
        sidebar.classList.remove("open");
        menuToggle.setAttribute("aria-expanded", "false");
      }
    });

    const navLinks = [...document.querySelectorAll(".toc a")];
    const obs = new IntersectionObserver((entries) => {
      for (const entry of entries) {
        if (!entry.isIntersecting) continue;
        navLinks.forEach((a) => {
          const on = a.getAttribute("href") === `#${entry.target.id}`;
          a.classList.toggle("target-current", on);
          a.setAttribute("aria-current", String(on));
        });
      }
    }, { rootMargin: "-25% 0px -65% 0px", threshold: 0 });
    document.querySelectorAll("main section[id]").forEach((s) => obs.observe(s));

    // Indeks API: tekst + zawężenia (w obrębie jednej grupy – „lub”, między grupami – „i”)
    const filter = document.getElementById("api-filter");
    const rows = [...document.querySelectorAll("#api-table tbody tr")];
    const chips = [...document.querySelectorAll(".chip")];
    const count = document.getElementById("api-count");
    function applyFilter() {
      const q = filter.value.trim().toLowerCase();
      const on = {};
      for (const c of chips) {
        if (c.getAttribute("aria-pressed") === "true") (on[c.dataset.f] ??= []).push(c.dataset.v);
      }
      let shown = 0;
      for (const r of rows) {
        const ok = (!q || r.textContent.toLowerCase().includes(q))
          && Object.entries(on).every(([f, vals]) => vals.includes(r.dataset[f]));
        r.hidden = !ok;
        if (ok) shown++;
      }
      count.textContent = shown === rows.length ? `${rows.length} pozycji` : `${shown} z ${rows.length}`;
    }
    filter.addEventListener("input", applyFilter);
    chips.forEach((c) => c.addEventListener("click", () => {
      c.setAttribute("aria-pressed", String(c.getAttribute("aria-pressed") !== "true"));
      applyFilter();
    }));

    document.querySelectorAll(".copy-btn").forEach((btn) => {
      btn.addEventListener("click", async () => {
        const code = btn.closest(".code-wrap")?.querySelector("pre")?.textContent ?? "";
        try {
          await navigator.clipboard.writeText(code);
          btn.textContent = "Skopiowano";
          setTimeout(() => { btn.textContent = "Kopiuj"; }, 1400);
        } catch {
          btn.textContent = "Błąd";
        }
      });
    });
"""


def build() -> str:
    md = SOURCE.read_text(encoding="utf-8")
    style = STYLE_FROM.read_text(encoding="utf-8")
    blocks = parse(md)

    used = {"indeks-api", "przyklady-kod"}
    anchors = {n: slug(b["text"], used) for n, b in enumerate(blocks) if b["t"] == "h" and b["level"] > 1}
    body, toc = render_blocks(blocks, anchors)
    entries = api_index(blocks, anchors)
    examples, n_examples = render_examples()
    intro_end = next((n for n, b in enumerate(blocks) if b["t"] == "h" and b["level"] == 2), len(blocks))
    title = next((b["text"] for b in blocks if b["t"] == "h" and b["level"] == 1), "SDK wtyczek")
    intro, _ = render_blocks([b for b in blocks[:intro_end] if b["t"] != "h"], {})

    nav = ['<div class="toc-group">Szybki dostęp</div>', '<a href="#indeks-api">Indeks API</a>']
    for level, anchor, text in toc:
        if level == 2:
            if "WASM" in text:
                nav.append('<div class="toc-group">Wtyczki protokołowe</div>')
            elif len(nav) == 2:
                nav.append('<div class="toc-group">Wtyczki JavaScript</div>')
        cls = ' class="sub"' if level > 2 else ""
        nav.append(f'<a href="#{anchor}"{cls}>{html.escape(strip_md(text))}</a>')
    nav += ['<div class="toc-group">Kod</div>', '<a href="#przyklady-kod">Przykłady – pełny kod</a>']

    events = sum(e["kind"] == "zdarzenie" for e in entries)
    actions = len(entries) - events
    return f"""<!DOCTYPE html>
<!-- Wygenerowano przez tools/sdk-site.py z docs/WTYCZKI.md – nie edytuj ręcznie. -->
<html lang="pl">
<head>
  <meta charset="utf-8">
  <meta name="viewport" content="width=device-width, initial-scale=1">
  <meta name="color-scheme" content="light dark">
  <script>
    try {{
      const saved = localStorage.getItem("hejka-docs-scheme");
      if (saved === "light" || saved === "dark") {{
        document.querySelector('meta[name="color-scheme"]').content = saved;
      }}
    }} catch {{}}
  </script>
  <title>Hejka IM – SDK wtyczek (API 1 i 2)</title>
  <style>{style}{EXTRA_CSS}  </style>
</head>
<body>
  <header class="topbar">
    <div class="brand">
      <button type="button" class="btn menu-toggle" id="menu-toggle" aria-expanded="false" aria-controls="sidebar">Spis treści</button>
      <span class="brand-badge" aria-hidden="true">H</span>
      <span>Hejka IM</span>
      <span class="brand-sub">SDK wtyczek</span>
    </div>
    <div class="topbar-actions">
      <a class="btn" href="https://github.com/sdorpl/hejka-im/tree/main/docs">Poradnik dodatków i skórek</a>
      <button type="button" class="btn" id="theme-toggle" aria-label="Przełącz motyw jasny/ciemny"><span id="theme-label">Motyw: system</span></button>
    </div>
  </header>
  <div class="layout">
    <aside class="sidebar" id="sidebar" aria-label="Spis treści">
      <nav class="toc">
        {chr(10).join("        " + x for x in nav).lstrip()}
      </nav>
    </aside>
    <main>
      <div class="hero">
        <h1>{inline(title)}</h1>
        {intro}
        <div class="pill-row">
          <span class="pill">Wtyczki JS: <code>API 1</code> i <code>API 2</code></span>
          <span class="pill">Wtyczki protokołowe (WASM): <code>API 1</code></span>
          <span class="pill">{events} zdarzeń · {actions} akcji</span>
          <span class="pill">{n_examples} przykłady</span>
          <span class="pill">Linux, Windows, Android</span>
        </div>
      </div>
{render_index(entries)}
{body}
{examples}
      <p class="page-foot">Strona wygenerowana z <code>docs/WTYCZKI.md</code> przez <code>tools/sdk-site.py</code>.
      Format paczek i inne rodzaje dodatków – <a href="index.html">poradnik twórcy</a> i <code>docs/DODATKI.md</code>.</p>
    </main>
  </div>
  <script>{SCRIPT}  </script>
</body>
</html>
"""


def main() -> int:
    out = build()
    if "--check" in sys.argv[1:]:
        current = OUTPUT.read_text(encoding="utf-8") if OUTPUT.exists() else ""
        if current != out:
            print(f"{OUTPUT.relative_to(ROOT)} nieaktualny – uruchom tools/sdk-site.py", file=sys.stderr)
            return 1
        return 0
    tmp = OUTPUT.with_suffix(".html.tmp")
    tmp.write_text(out, encoding="utf-8")
    tmp.replace(OUTPUT)
    print(f"zapisano {OUTPUT.relative_to(ROOT)}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
