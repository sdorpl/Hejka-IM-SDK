#!/usr/bin/env python3
"""Pakuje katalog dodatku Hejka IM (z plikiem addon.json) do paczki .hjk (archiwum ZIP).

Użycie: python3 -I tools/pack-addon.py <katalog-dodatku> <paczka.hjk>
Pomija pliki ukryte (zaczynające się kropką). Opis formatu: docs/DODATKI.md.
"""
import json
import os
import sys
import zipfile


def main() -> int:
    if len(sys.argv) != 3:
        print(__doc__.strip(), file=sys.stderr)
        return 2
    src, out = sys.argv[1], sys.argv[2]
    manifest = os.path.join(src, "addon.json")
    try:
        with open(manifest, encoding="utf-8") as f:
            json.load(f)
    except (OSError, ValueError) as e:
        print(f"Błąd: {manifest}: {e}", file=sys.stderr)
        return 1
    tmp = out + ".tmp"
    with zipfile.ZipFile(tmp, "w", zipfile.ZIP_DEFLATED) as z:
        for root, dirs, files in os.walk(src):
            dirs[:] = sorted(d for d in dirs if not d.startswith("."))
            for name in sorted(files):
                if name.startswith("."):
                    continue
                path = os.path.join(root, name)
                z.write(path, os.path.relpath(path, src).replace(os.sep, "/"))
    os.replace(tmp, out)
    print(out)
    return 0


if __name__ == "__main__":
    sys.exit(main())
