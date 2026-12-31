#!/usr/bin/env bash
# Runs bolty-relay locally with the BOLTY_RELAY_* values from the monorepo .env.
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
while IFS= read -r line; do
  export "${line?}"
done < <(grep -h '^BOLTY_RELAY_' "$ROOT/../.env" "$ROOT/../.env.local" 2>/dev/null || true)
export BOLTY_RELAY_ADDR="${BOLTY_RELAY_ADDR:-127.0.0.1:8790}"
export BOLTY_RELAY_DATABASE="${BOLTY_RELAY_DATABASE:-$ROOT/target/bolty-relay-dev.db}"
cd "$ROOT"
exec cargo run -q -p bolty-relay
