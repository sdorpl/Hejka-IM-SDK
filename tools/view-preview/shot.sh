#!/usr/bin/env bash
# Zrzut okna widoku wtyczki bez budowania programu: tools/view-preview/shot.sh widok.json wynik [desk|phone] [kroki]
# `widok.json` – argumenty `view-open` (sprawdzane przez hejka-view-check), `kroki` – jak `?do=` w shim.js.
# `UI=katalog-wtyczki` – z jej kontraktem okien i wyglądem domyślnym, `SKIN=katalog-skórki` – w tej skórce.
# Wymaga google-chrome (albo CHROME=…) i hejka-view-check (w programie buduje go cargo, w SDK – docs/WTYCZKI.md, „Widoki – przewodnik”).
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
in=$1; out=$2; mode=${3:-desk}; steps=${4:-}
# W repozytorium programu walidator buduje cargo, w SDK – zainstalowany `hejka-view-check`.
check=hejka-view-check
[ -d "$here/../../crates/hejka-wasm" ] && check="cargo run -q -p hejka-view-check --"
check=${HEJKA_VIEW_CHECK:-$check}
in=$(realpath "$in")
tmp="$here/.shot-$$.json"; look="$here/.look-$$.json"; ui=(); skin=(); q=
if [ -n "${UI:-}" ]; then
  ui=(--ui "$(realpath "$UI")")
  [ -n "${SKIN:-}" ] && skin=(--skin "$(realpath "$SKIN")")
  id=$(python3 -c 'import json,sys;print(json.load(open(sys.argv[1]))["id"])' "$UI/addon.json")
  q="&style=$(basename "$look")&plugin=$id"
fi
trap 'rm -f "$tmp" "$look"; [ -n "${srv:-}" ] && kill "$srv" 2>/dev/null' EXIT
(cd "$here/../.." && $check --json "${ui[@]}" "$in") > "$tmp"
[ -n "$q" ] && (cd "$here/../.." && $check --style "${ui[@]}" "${skin[@]}") > "$look"
port=$((20000 + RANDOM % 20000))
python3 -m http.server -b 127.0.0.1 -d "$here" "$port" >/dev/null 2>&1 & srv=$!
sleep 0.6
size=${SIZE:-860,620}; [ "$mode" = phone ] && size=${SIZE:-400,780}
url="http://127.0.0.1:$port/frame.html?file=$(basename "$tmp")&mode=$mode$q&do=$(python3 -c 'import sys,urllib.parse;print(urllib.parse.quote(sys.argv[1]))' "$steps")"
"${CHROME:-google-chrome}" --headless=new --disable-gpu --hide-scrollbars --force-device-scale-factor=1 \
  --window-size="$size" --virtual-time-budget=4000 --screenshot="$out" "$url" >/dev/null 2>&1
echo "$out"
