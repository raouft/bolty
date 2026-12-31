#!/usr/bin/env bash
# Deletes regenerable Rust and Xcode build output. Quit the dev app first: it runs from here.
set -euo pipefail
cd "$(dirname "$0")/.."

dirs=(target apps/macos/build apps/macos/BoltyCore/.build)
for dir in "${dirs[@]}"; do
  if [[ -d "$dir" ]]; then
    du -sh "$dir"
    rm -rf "$dir"
  fi
done
