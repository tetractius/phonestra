#!/usr/bin/env bash
# Render assets/icon/phonestra.svg into Phonestra.icns (macOS) and phonestra-1024.png (README,
# Linux later). Needs rsvg-convert (Homebrew: librsvg) and iconutil (Xcode CLT). The outputs are
# committed, so building the app does not need rsvg-convert.
set -euo pipefail
cd "$(dirname "$0")"
SVG="${1:-phonestra.svg}"
SET="$(mktemp -d)/Phonestra.iconset"; mkdir -p "$SET"
for s in 16 32 128 256 512; do
  rsvg-convert -w "$s" -h "$s" "$SVG" -o "$SET/icon_${s}x${s}.png"
  rsvg-convert -w $((s * 2)) -h $((s * 2)) "$SVG" -o "$SET/icon_${s}x${s}@2x.png"
done
iconutil -c icns "$SET" -o Phonestra.icns
rsvg-convert -w 1024 -h 1024 "$SVG" -o phonestra-1024.png
rm -rf "$(dirname "$SET")"
echo "wrote $(pwd)/Phonestra.icns and phonestra-1024.png from $SVG"
