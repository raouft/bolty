#!/usr/bin/env bash
# Divergence gate: shared packages must stay surface-agnostic.
#  1. No chrome.*/browser.* API usage outside apps/extension.
#  2. No node: imports in shared packages or the extension.
# Comments are allowed (they reference the extension behavior being mirrored).
set -euo pipefail
cd "$(dirname "$0")/.."

SHARED="packages/ui/src"
FAIL=0

# Strip line comments / block-comment-ish lines before matching.
strip_comments() {
  grep -vE ':[0-9]+:\s*(//|\*|/\*)'
}

echo "== gate 1: chrome.*/browser.* outside apps/extension =="
HITS=$(grep -rn --include='*.ts' --include='*.svelte' -E '\b(chrome|browser)\.(runtime|storage|tabs|alarms|identity|notifications|action|windows|scripting|offscreen)\b' \
  $SHARED 2>/dev/null | strip_comments || true)
if [ -n "$HITS" ]; then
  echo "$HITS"
  FAIL=1
else
  echo "clean"
fi

echo "== gate 2: node: imports in shared code =="
HITS=$(grep -rn --include='*.ts' --include='*.svelte' -E "from ['\"](node:)" \
  $SHARED apps/extension/src 2>/dev/null | grep -v '\.test\.ts' | strip_comments || true)
if [ -n "$HITS" ]; then
  echo "$HITS"
  FAIL=1
else
  echo "clean"
fi

if [ "$FAIL" -ne 0 ]; then
  echo "DIVERGENCE GATE FAILED" >&2
  exit 1
fi
echo "divergence gate passed"
