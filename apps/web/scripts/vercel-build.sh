#!/usr/bin/env bash
# Vercel build: the app needs only the core's ui-spec.json from Rust, not the wasm engine.
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/../../.." && pwd)"
# Plain stable skips the macOS/wasm targets and llvm-tools that native/rust-toolchain.toml adds.
export RUSTUP_TOOLCHAIN=stable
if ! command -v cargo >/dev/null; then
  curl -sSf https://sh.rustup.rs | sh -s -- -y --profile minimal --default-toolchain stable
  source "$HOME/.cargo/env"
fi

# Previews pair with the dev extension; only production must match the store's.
if [ "${VERCEL_ENV:-}" = production ]; then
  (cd "$ROOT/apps/web" && bun scripts/check-store-version.ts)
fi

mkdir -p "$ROOT/packages/core-wasm/pkg"
(cd "$ROOT/native" && cargo run -q -p bolty-model --example ui_spec) > "$ROOT/packages/core-wasm/pkg/ui-spec.json"
cd "$ROOT/apps/web" && bun run build
# .github/workflows/deploy-web.yml reads this to see whether production lags main.
bun -e 'import { WEB_PROTOCOL } from "@bolty/bridge"; await Bun.write("dist/version.json", JSON.stringify({ protocol: WEB_PROTOCOL }));'
