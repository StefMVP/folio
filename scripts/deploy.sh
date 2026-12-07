#!/usr/bin/env bash
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

echo "==> Building web frontend"
if [ -f web/package.json ]; then
  (cd web && bun install --frozen-lockfile 2>/dev/null || bun install)
  (cd web && bun run build)
fi

echo "==> Building release binary"
cargo build --release

echo "==> Installing binary to ~/.local/bin/folio"
mkdir -p "$HOME/.local/bin"
install -m 0755 target/release/folio "$HOME/.local/bin/folio"

echo "==> Installing and restarting systemd user service"
mkdir -p "$HOME/.config/systemd/user"
cp scripts/folio.service "$HOME/.config/systemd/user/folio.service"
systemctl --user daemon-reload
systemctl --user enable --now folio.service
systemctl --user restart folio.service

PORT="$(grep -E '^port\s*=' "${FOLIO_CONFIG:-$HOME/.config/folio/config.toml}" 2>/dev/null | sed -E 's/.*=\s*([0-9]+).*/\1/' || echo 7795)"
PORT="${PORT:-7795}"
echo "==> Verifying http://127.0.0.1:${PORT}/api/health"
for _ in $(seq 1 60); do
  if curl -fsS "http://127.0.0.1:${PORT}/api/health"; then
    echo ""
    exit 0
  fi
  sleep 0.25
done
echo "Health check failed after 15s" >&2
exit 1
