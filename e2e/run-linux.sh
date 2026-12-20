#!/usr/bin/env bash
# Builds the player, CLI and examples, then runs the e2e tests under a private X server, D-Bus session and tauri-driver.
set -euo pipefail
cd "$(dirname "$0")/.."
(cd crates/blok-player && bun run build:web)
cargo build -p blok-player -p blok-cli
[ "${SKIP_EXAMPLES:-}" = 1 ] || bun run examples
unset WAYLAND_DISPLAY
export WEBKIT_DISABLE_COMPOSITING_MODE=1
# The tests turn outside access on and off; keep that away from the settings of whoever runs them.
export BLOK_SETTINGS="$(mktemp -d)/settings.json"
exec dbus-run-session -- xvfb-run -a -s "-screen 0 1280x900x24" bash -c '
  tauri-driver --port 4444 >/tmp/tauri-driver.log 2>&1 &
  driver=$!
  trap "kill $driver" EXIT
  sleep 1
  bun test ./e2e --timeout 120000 "$@"
' bash "$@"
