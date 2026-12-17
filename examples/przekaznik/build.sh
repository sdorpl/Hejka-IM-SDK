#!/bin/sh
# Buduje moduł WASM i paczkę przekaznik.hjk (wymaga: rustup target add wasm32-unknown-unknown).
set -eu
cd "$(dirname "$0")"
cargo build --release --target wasm32-unknown-unknown
out="$(mktemp -d)"
trap 'rm -rf "$out"' EXIT
cp addon.json "$out/"
cp target/wasm32-unknown-unknown/release/przekaznik.wasm "$out/"
python3 -I ../../tools/pack-addon.py "$out" przekaznik.hjk
echo "Gotowe: $(pwd)/przekaznik.hjk"
