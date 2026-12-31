#!/usr/bin/env bash
# Builds a Release Bolty from the committed tree, installs it to /Applications and relaunches it.
# Usage: native/scripts/install-macos.sh [--dirty]   (--dirty builds uncommitted changes too)
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
APP_DIR="$ROOT/apps/macos"
DEST="/Applications/Bolty.app"

if [[ "${1:-}" != --dirty && -n "$(git -C "$ROOT" status --porcelain)" ]]; then
  echo "Uncommitted changes. Commit them, or pass --dirty to install them anyway." >&2
  exit 1
fi

# The Keychain lets an app without a Team ID read its items only from the exact build that
# wrote them, so ad hoc and self-signed builds ask again after every install. An Apple
# Development certificate (free with an Apple ID) carries a Team ID that stays the same.
SIGN_HASH="$(security find-identity -v -p codesigning | awk '/"Apple Development: /{print $2; exit}')"
if [[ -z "$SIGN_HASH" ]]; then
  echo "No valid Apple Development certificate. In Xcode: Settings > Accounts > add your Apple ID," >&2
  echo "then Manage Certificates > + > Apple Development." >&2
  exit 1
fi

"$ROOT/scripts/build-macos-core.sh" release
cd "$APP_DIR"
env_value() { grep -h "^$1=" "$ROOT/../.env" "$ROOT/../.env.local" 2>/dev/null | tail -1 | cut -d= -f2-; }
mkdir -p Config
: > Config/Local.xcconfig
for key in BOLTY_RELAY_URL BOLTY_GOOGLE_DESKTOP_CLIENT_ID BOLTY_GOOGLE_DESKTOP_CLIENT_SECRET; do
  printf '%s = %s\n' "$key" "$(env_value "$key" | sed 's|//|/$()/|g')" >> Config/Local.xcconfig
done
xcodegen generate -q

BUILD_NUMBER="$(git -C "$ROOT" rev-list --count HEAD)"
LOG="$APP_DIR/build/install.log"
mkdir -p build
if ! xcodebuild -project Bolty.xcodeproj -scheme Bolty -configuration Release -derivedDataPath build -quiet \
  CODE_SIGN_STYLE=Manual CODE_SIGN_IDENTITY="$SIGN_HASH" CURRENT_PROJECT_VERSION="$BUILD_NUMBER" build >"$LOG" 2>&1; then
  grep -E "error" "$LOG" >&2 || tail -20 "$LOG" >&2
  exit 1
fi
APP="$APP_DIR/build/Build/Products/Release/Bolty.app"
codesign --verify --strict "$APP"

osascript -e 'quit app id "app.bolty.mac"' 2>/dev/null || true
while pgrep -fq "$DEST/Contents/MacOS/Bolty"; do sleep 0.2; done
rm -rf "$DEST"
ditto "$APP" "$DEST"
# Launch Services can refuse the first open of a freshly replaced bundle.
open "$DEST" || { sleep 1; open "$DEST"; }

VERSION="$(defaults read "$DEST/Contents/Info.plist" CFBundleShortVersionString)"
echo "Installed Bolty $VERSION ($BUILD_NUMBER, $(git -C "$ROOT" rev-parse --short HEAD)) to $DEST"
