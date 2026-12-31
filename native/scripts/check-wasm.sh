#!/usr/bin/env bash
# The core must keep building for the browser so the extension runs the same engine.
set -euo pipefail
cd "$(dirname "$0")/.."
cargo build -p bolty-core --target wasm32-unknown-unknown
