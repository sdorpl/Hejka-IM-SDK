#!/usr/bin/env python3
"""Plik tłumaczeń dodatku (sekcja `languages` w `addon.json`, program Hejka IM od 0.9.29).

Zbiera teksty z opisu dodatku (nazwa, opis, polecenia, ustawienia…) i z kodu (`tr("…")`, `trn(n, "…", "…", "…")`
w plikach .js i .rs) i dopisuje brakujące do `lang/<kod>.json` z pustym tłumaczeniem – puste znaczy „zostaje
tekst polski”. Gotowe tłumaczenia zostają; teksty, których już nie ma, znikają.

Użycie:
    python3 -I tools/lang.py <katalog dodatku> <kod> [--name English] [--src <katalog z kodem>]…
    python3 -I tools/lang.py <katalog dodatku> <kod> --check   # kod 1, gdy plik jest nieaktualny albo ma puste teksty
"""

from __future__ import annotations

import argparse
import ast
import json
import re
import sys
from pathlib import Path

# Te same sekcje i pola tłumaczy program (crates/hejka-theme/src/lang.rs).
SECTIONS = ("plugin", "location", "space_commands")
KEYS = ("label", "group", "help", "description", "reason")
TEXT = r'"((?:[^"\\]|\\.)*)"'
TR = re.compile(rf"\btr!?\(\s*{TEXT}")
TRN = re.compile(rf"\btrn!?\(\s*[^,()]+(?:\([^()]*\))?\s*,\s*{TEXT}\s*,\s*{TEXT}\s*,\s*{TEXT}")
FIELD = re.compile(r"\{([A-Za-z0-9_]+)\}")


def manifest_texts(v, out: list[str]) -> None:
    if isinstance(v, list):
        for x in v:
            manifest_texts(x, out)
    elif isinstance(v, dict):
        for k, x in v.items():
            if isinstance(x, str) and k in KEYS:
                out.append(x)
            else:
                manifest_texts(x, out)


def unescape(raw: str) -> str:
    # Rust i JS: „\\u{…}” → znak; reszta sekwencji jak w Pythonie. `\\` na końcu wiersza (Rust) łączy wiersze.
    raw = re.sub(r"\\\n\s*", "", raw)
    raw = re.sub(r"\\u\{([0-9a-fA-F]+)\}", lambda m: chr(int(m[1], 16)), raw)
    return ast.literal_eval('"' + raw.replace("\n", "\\n") + '"')


def code_texts(root: Path) -> tuple[list[str], list[str]]:
    single, plural = [], []
    for path in sorted(p for p in root.rglob("*") if p.suffix in (".js", ".rs") and "target" not in p.parts):
        text = path.read_text(encoding="utf-8")
        single += [unescape(m) for m in TR.findall(text)]
        plural += ["|".join(map(unescape, m)) for m in TRN.findall(text)]
    return single, plural


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("addon", type=Path)
    ap.add_argument("code")
    ap.add_argument("--name", default=None, help="własna nazwa języka (English)")
    ap.add_argument("--src", type=Path, action="append", help="katalog z kodem (domyślnie katalog dodatku)")
    ap.add_argument("--check", action="store_true")
    a = ap.parse_args()

    manifest = json.loads((a.addon / "addon.json").read_text(encoding="utf-8"))
    path = a.addon / (manifest.get("languages", {}).get(a.code) or f"lang/{a.code}.json")
    old = json.loads(path.read_text(encoding="utf-8")) if path.exists() else {}
    texts = [t for t in (manifest.get("name"), manifest.get("description")) if t]
    for s in SECTIONS:
        manifest_texts(manifest.get(s), texts)
    plural: list[str] = []
    for src in a.src or [a.addon]:
        s, p = code_texts(src)
        texts += s
        plural += p

    known = old.get("texts", {})
    new = {t: known[t] if isinstance(known.get(t), str) else "" for t in texts if t.strip()}
    for key in plural:
        new[key] = known[key] if isinstance(known.get(key), dict) else {"one": "", "other": ""}
    new = dict(sorted(new.items()))
    data = {"language": a.code, "name": a.name or old.get("name") or a.code, "texts": new}

    empty = [k for k, v in new.items() if not (all(v.values()) if isinstance(v, dict) else v)]
    wrong = [k for k, v in new.items() if isinstance(v, str) and v and set(FIELD.findall(v)) != set(FIELD.findall(k))]
    for k in wrong:
        print(f"inne pola niż w tekście polskim: {k}", file=sys.stderr)
    if a.check:
        if new != known:
            print(f"{path}: nieaktualny – uruchom tools/lang.py bez --check", file=sys.stderr)
        for k in empty:
            print(f"bez tłumaczenia: {k}", file=sys.stderr)
        return int(new != known or bool(empty) or bool(wrong))
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(json.dumps(data, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
    print(f"{path}: {len(new)} tekstów, bez tłumaczenia {len(empty)}")
    if a.code not in manifest.get("languages", {}):
        print(f'dopisz w addon.json, obok „plugin”: "languages": {{ "{a.code}": "lang/{a.code}.json" }}')
    return int(bool(wrong))


if __name__ == "__main__":
    sys.exit(main())
