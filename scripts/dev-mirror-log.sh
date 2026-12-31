#!/usr/bin/env bash
# Runs a root script locally and mirrors its output to another machine over SSH, so an agent there can read it.
set -euo pipefail

host="${BOLTY_LOG_HOST:?Set BOLTY_LOG_HOST to the SSH host that receives the log}"
remote_log="${BOLTY_LOG_PATH:-.local/state/bolty/mac-dev.log}"
script="${1:-dev}"

ssh "$host" "mkdir -p \"\$(dirname \"$remote_log\")\" && : > \"$remote_log\""
echo "Mirroring output to $host:~/$remote_log"

FORCE_COLOR=1 bun run "$script" 2>&1 \
  | tee >(ssh "$host" "sed -u 's/\x1b\[[0-9;]*[A-Za-z]//g' >> \"$remote_log\"")
