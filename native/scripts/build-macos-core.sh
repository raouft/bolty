#!/usr/bin/env bash
# Builds the Rust core for macOS and regenerates the BoltyCore Swift package inputs.
# Usage: scripts/build-macos-core.sh [debug|release]
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
PROFILE="${1:-debug}"
PKG="$ROOT/apps/macos/BoltyCore"
GEN="$ROOT/apps/macos/Generated"
export MACOSX_DEPLOYMENT_TARGET=26.0

cd "$ROOT"
# Built without --target so it shares dependencies with tests and tools. The bindgen build also
# writes target/debug/libbolty_ffi.*, so it has to come before the app's library.
cargo build -p bolty-ffi --features bindgen --bin uniffi-bindgen
flags=(-p bolty-ffi)
[[ "$PROFILE" == release ]] && flags+=(--release)
cargo build "${flags[@]}"

LIB_DIR="$ROOT/target/$PROFILE"
rm -rf "$GEN" && mkdir -p "$GEN/headers"
"$ROOT/target/debug/uniffi-bindgen" \
  generate --library "$LIB_DIR/libbolty_ffi.dylib" --language swift --out-dir "$GEN/swift"

# One static lib carries every crate's scaffolding; merge their C modules into one modulemap.
for h in "$GEN"/swift/*FFI.h; do mv "$h" "$GEN/headers/"; done
cat "$GEN"/swift/*FFI.modulemap > "$GEN/headers/module.modulemap"
rm "$GEN"/swift/*FFI.modulemap

rm -rf "$PKG/BoltyCoreFFI.xcframework"
xcodebuild -quiet -create-xcframework \
  -library "$LIB_DIR/libbolty_ffi.a" -headers "$GEN/headers" \
  -output "$PKG/BoltyCoreFFI.xcframework"

rm -rf "$PKG/Sources/BoltyCore" && mkdir -p "$PKG/Sources/BoltyCore"
cp "$GEN"/swift/*.swift "$PKG/Sources/BoltyCore/"
echo "BoltyCore ($PROFILE) ready"
