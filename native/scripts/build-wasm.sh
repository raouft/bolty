#!/usr/bin/env bash
# Builds the core for the browser into packages/core-wasm/pkg.
# Usage: scripts/build-wasm.sh [release|debug]
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
PROFILE="${1:-release}"
OUT="$ROOT/../packages/core-wasm/pkg"

cd "$ROOT"
flags=(-p bolty-wasm --target wasm32-unknown-unknown)
dir=debug
if [[ "$PROFILE" == release ]]; then
  flags+=(--profile wasm-release)
  dir=wasm-release
fi
cargo build "${flags[@]}"
wasm-bindgen --target web --out-dir "$OUT" "target/wasm32-unknown-unknown/$dir/bolty_wasm.wasm"
# Written aside and moved in, so dev watchers never read a half-written file.
cargo run -q -p bolty-model --example ui_spec > "$OUT/ui-spec.json.tmp"
mv "$OUT/ui-spec.json.tmp" "$OUT/ui-spec.json"
