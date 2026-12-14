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
TARGET_DIR="${CARGO_TARGET_DIR:-target}"
mkdir -p "$HOME/.local/bin"
install -m 0755 "${TARGET_DIR}/release/folio" "$HOME/.local/bin/folio"

echo "==> Installing and restarting systemd user service"
mkdir -p "$HOME/.config/systemd/user"
cp scripts/folio.service "$HOME/.config/systemd/user/folio.service"
systemctl --user daemon-reload
systemctl --user enable --now folio.service
systemctl --user restart folio.service

PORT="$(grep -E '^port\s*=' "${FOLIO_CONFIG:-$HOME/.config/folio/config.toml}" 2>/dev/null | sed -E 's/.*=\s*([0-9]+).*/\1/' || echo 7795)"
PORT="${PORT:-7795}"
echo "==> Verifying http://127.0.0.1:${PORT}/api/health"
HEALTH_OK=0
for _ in $(seq 1 60); do
  if curl -fsS "http://127.0.0.1:${PORT}/api/health"; then
    echo ""
    HEALTH_OK=1
    break
  fi
  sleep 0.25
done
if [ "$HEALTH_OK" -ne 1 ]; then
  echo "Health check failed after 15s" >&2
  exit 1
fi

if command -v design >/dev/null 2>&1 && design verify-video --help >/dev/null 2>&1; then
  VIDEO_REPORT_URL="$(python3 - "$PORT" <<'PY'
import json, sys, urllib.request

port = sys.argv[1]
base = f"http://127.0.0.1:{port}"
try:
    with urllib.request.urlopen(f"{base}/api/reports", timeout=5) as r:
        reports = json.loads(r.read()).get("reports", [])
except Exception:
    sys.exit(0)

for rep in reports[:25]:
    rid = rep.get("id")
    if not rid:
        continue
    try:
        with urllib.request.urlopen(f"{base}/api/reports/{rid}/videos", timeout=5) as r:
            vids = json.loads(r.read()).get("videos", [])
        if vids:
            print(f"{base}/api/reports/{rid}/raw")
            break
    except Exception:
        continue
PY
)"
  if [ -n "$VIDEO_REPORT_URL" ]; then
    echo "==> Verifying live video report: $VIDEO_REPORT_URL"
    design verify-video --skip-playback "$VIDEO_REPORT_URL"
  fi
fi
