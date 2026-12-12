#!/usr/bin/env bash
# Render the PNG app icons in web/public/ from web/public/icon.svg. Run after a change to the SVG and commit the PNGs.
# Needs rsvg-convert (librsvg).
set -euo pipefail
cd "$(dirname "$0")/../web/public"
full=$(sed 's/ clip-path="url(#r)"//' icon.svg)
rsvg-convert -w 180 -h 180 -o icon-180.png <<<"$full" # iOS applies its own mask, so fill the corners
rsvg-convert -w 512 -h 512 -o icon-512.png <<<"$full" # manifest "any" and "maskable"
rsvg-convert -w 192 -h 192 -o icon-192.png icon.svg   # rounded corners for launchers that do not mask
