#!/usr/bin/env bash
# Rebuilds the Rust core + macOS app and relaunches it.
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
APP_DIR="$ROOT/apps/macos"

"$ROOT/scripts/build-macos-core.sh" debug
cd "$APP_DIR"
# Relay URL and Google Desktop OAuth client come from the monorepo .env.
env_value() { grep -h "^$1=" "$ROOT/../.env" "$ROOT/../.env.local" 2>/dev/null | tail -1 | cut -d= -f2-; }
mkdir -p Config
: > Config/Local.xcconfig
for key in BOLTY_RELAY_URL BOLTY_GOOGLE_DESKTOP_CLIENT_ID BOLTY_GOOGLE_DESKTOP_CLIENT_SECRET; do
  # `//` starts a comment in xcconfig; `/$()/` is the standard escape.
  printf '%s = %s\n' "$key" "$(env_value "$key" | sed 's|//|/$()/|g')" >> Config/Local.xcconfig
done
xcodegen generate -q
xcodebuild -project Bolty.xcodeproj -scheme Bolty -configuration Debug -derivedDataPath build -quiet build 2>&1 | grep -E "error|warning: .*Bolty/" || true
test -d build/Build/Products/Debug/Bolty.app
APP="$APP_DIR/build/Build/Products/Debug/Bolty.app"
pkill -f "$APP" || true
while pgrep -f "$APP" >/dev/null; do sleep 0.2; done
sleep 0.5
open "$APP" || { sleep 1; open "$APP"; }
