#!/usr/bin/env bash
# Assemble the Windows app (D-028 step 3) from an MSYS2 UCRT64 build, in MSYS2's UCRT64 shell,
# after `cargo build --release -p phonestra-gtk`:
#
#   build/phonestra-windows/
#     bin/        phonestra.exe, every DLL it and the plugins load (from MSYS2), the phone-side
#                 files (scrcpy-server, the helper jar, the clipboard APK)
#     lib/gstreamer-1.0/   only the GStreamer plugins Phonestra uses; no FFmpeg
#     lib/gdk-pixbuf-2.0/  GTK's image loaders (window-control icons are SVG)
#     share/glib-2.0/schemas/  GTK's settings schemas, compiled
#     share/licenses/      the licence of every bundled package, plus Phonestra's and scrcpy's
#     SOURCES.txt          every bundled MSYS2 package, its version and where its source is (LGPL)
#     HOW-TO-TEST.txt
#
# GTK 4 and GStreamer are LGPL: they stay separate DLLs a user can replace, with their licences
# and sources listed. GPL-only plugins and FFmpeg are left out.
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
OUT="$ROOT/build/phonestra-windows"
PREFIX="${MINGW_PREFIX:-/ucrt64}"
EXE="$ROOT/target/release/phonestra.exe"

# The GStreamer plugins the app uses (lib/gstreamer-1.0/libgst<name>.dll):
PLUGINS=(
  coreelements        # queue, typefind helpers
  app                 # appsrc: the core's frames go in here
  playback            # decodebin
  typefindfunctions
  videoconvertscale   # videoconvert
  videoparsersbad     # h264parse, h265parse
  d3d11 d3d12         # Direct3D 11/12 hardware decoders
  mediafoundation     # Windows' own H.264 decoder: the fallback without H.265 hardware
  gtk4                # gtk4paintablesink (gst-plugins-rs, MPL-2.0)
  opus audioconvert audioresample autodetect wasapi2   # sound (next step)
)

die() { echo "package-windows: $*" >&2; exit 1; }
[ -f "$EXE" ] || die "build first: cargo build --release -p phonestra-gtk"
[ -d "$PREFIX/lib/gstreamer-1.0" ] || die "run in MSYS2's UCRT64 shell with GStreamer installed"

rm -rf "$OUT"
mkdir -p "$OUT/bin" "$OUT/lib/gstreamer-1.0" "$OUT/share/glib-2.0/schemas" "$OUT/share/licenses"

cp "$EXE" "$OUT/bin/"
cp "$ROOT/third_party/scrcpy/scrcpy-server-v5.0.1-pr7055" "$OUT/bin/scrcpy-server"
cp "$ROOT/android/out/phonestra-helper.jar" "$ROOT/android/out/phonestra-clipboard.apk" "$OUT/bin/"
for p in "${PLUGINS[@]}"; do
  cp "$PREFIX/lib/gstreamer-1.0/libgst$p.dll" "$OUT/lib/gstreamer-1.0/" || die "plugin $p is missing"
done

# GTK's image loaders and their cache, with the cache's paths made relative to the prefix.
PIXBUF="lib/gdk-pixbuf-2.0/2.10.0"
if [ -d "$PREFIX/$PIXBUF" ]; then
  mkdir -p "$OUT/$PIXBUF/loaders"
  cp "$PREFIX/$PIXBUF/loaders/"*.dll "$OUT/$PIXBUF/loaders/" 2>/dev/null || true
  win_prefix="$(cygpath -m "$PREFIX")"
  sed -e "s|$win_prefix/||g" -e "s|$PREFIX/||g" "$PREFIX/$PIXBUF/loaders.cache" > "$OUT/$PIXBUF/loaders.cache"
fi
cp "$PREFIX/share/glib-2.0/schemas/"*.xml "$OUT/share/glib-2.0/schemas/" 2>/dev/null || true
glib-compile-schemas "$OUT/share/glib-2.0/schemas"

# Every DLL the app, the plugins and the loaders load from the MSYS2 prefix, transitively
# (ldd lists the whole tree).
mapfile -t binaries < <(find "$OUT/bin" "$OUT/lib" -name '*.exe' -o -name '*.dll' | grep -v "$OUT/bin/lib")
ldd "${binaries[@]}" 2>/dev/null | awk -v p="$PREFIX/" 'index($3, p) == 1 {print $3}' | sort -u | while read -r dll; do
  cp -n "$dll" "$OUT/bin/"
done
# A second pass for the DLLs the first one brought in.
ldd "$OUT"/bin/*.dll 2>/dev/null | awk -v p="$PREFIX/" 'index($3, p) == 1 {print $3}' | sort -u | while read -r dll; do
  cp -n "$dll" "$OUT/bin/"
done

# Which MSYS2 packages the bundle came from: their licences and sources.
{
  echo "Phonestra for Windows bundles these MSYS2 (UCRT64) packages, unmodified, as separate DLLs."
  echo "Each package's licence is in share/licenses/<package>/. Sources, at these exact versions:"
  echo "https://repo.msys2.org/mingw/sources/ (<base>-<version>.src.tar.zst), built from"
  echo "https://github.com/msys2/MINGW-packages."
  echo
} > "$OUT/SOURCES.txt"
find "$OUT/bin" "$OUT/lib" -name '*.dll' | while read -r f; do
  rel="${f#"$OUT"/}"
  pacman -Qqo "$PREFIX/$rel" 2>/dev/null || pacman -Qqo "$PREFIX/bin/$(basename "$f")" 2>/dev/null || true
done | sort -u | while read -r pkg; do
  version="$(pacman -Q "$pkg" | awk '{print $2}')"
  # The source package ("base") is in pacman's local database; pacman -Qi doesn't show it.
  base="$(sed -n '/^%BASE%$/{n;p;q}' "/var/lib/pacman/local/$pkg-$version/desc" 2>/dev/null)"
  realname="${pkg#"${MINGW_PACKAGE_PREFIX:-mingw-w64-ucrt-x86_64}"-}"
  base="${base:-mingw-w64-$realname}"
  licence="$(pacman -Qi "$pkg" | awk -F': ' '/^Licenses/ {print $2}')"
  url="$(pacman -Qi "$pkg" | awk -F': ' '/^URL/ {print $2}')"
  printf '%-48s %-14s %s\n    source: https://repo.msys2.org/mingw/sources/%s-%s.src.tar.zst  upstream: %s\n' \
    "$pkg" "$version" "$licence" "$base" "$version" "$url" >> "$OUT/SOURCES.txt"
  for dir in "$PREFIX/share/licenses/$realname" "$PREFIX/share/licenses/${base#mingw-w64-}"; do
    if [ -n "$realname" ] && [ -d "$dir" ] && [ "$dir" != "$PREFIX/share/licenses/" ]; then
      cp -r "$dir" "$OUT/share/licenses/$realname"
      break
    fi
  done
done

mkdir -p "$OUT/share/licenses/phonestra" "$OUT/share/licenses/scrcpy"
cp "$ROOT/LICENSE" "$OUT/share/licenses/phonestra/LICENSE.txt"
cp "$ROOT/third_party/scrcpy/LICENSE" "$ROOT/third_party/scrcpy/NOTICE.md" "$OUT/share/licenses/scrcpy/"
cp "$ROOT/docs/checklists/windows-app.md" "$OUT/HOW-TO-TEST.txt"

echo "package-windows: $(find "$OUT" -type f | wc -l) files, $(du -sh "$OUT" | cut -f1) in $OUT"
du -sh "$OUT"/bin "$OUT"/lib/* "$OUT"/share/* 2>/dev/null
echo "largest files:"; find "$OUT" -type f -printf '%s %P\n' | sort -rn | head -15
