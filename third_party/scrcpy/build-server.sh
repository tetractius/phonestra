#!/usr/bin/env bash
# Build the scrcpy-server Phonestra ships: tag v5.0.1 + upstream PR #7055 (D-013).
#
# PR #7055 (merged upstream 2026-12-10, not in a release yet) makes Android 17 treat a
# --new-display as desktop-capable (VIRTUAL_DISPLAY_FLAG_ALLOWS_CONTENT_MODE_SWITCH instead of
# SHOULD_SHOW_SYSTEM_DECORATIONS + OWN_CONTENT_ONLY). The patch file is the complete delta vs the
# tag: the PR's two hunks plus the API_37_ANDROID_17 constant they need. The version string stays
# 5.0.1, so the wire protocol is exactly PROTOCOL.md's.
#
# The result is committed next to this script (scrcpy-server-v5.0.1-pr7055), with its SHA-256 in
# manifest.toml, so app builds and CI don't need the Android SDK. Re-run this script only when the
# patch or the toolchain changes, then update manifest.toml.
#
#   third_party/scrcpy/build-server.sh            # build, compare with the committed binary
#   third_party/scrcpy/build-server.sh --install  # build and replace the committed binary
#
# Needs: git, JDK 17, Android SDK platform 35 + build-tools 36.0.0 (D-008).
set -euo pipefail
HERE="$(cd "$(dirname "$0")" && pwd)"
ROOT="$(cd "$HERE/../.." && pwd)"
TAG=v5.0.1
PATCH="$HERE/scrcpy-5.0.1-pr7055.patch"
OUT="$HERE/scrcpy-server-v5.0.1-pr7055"
REF="$ROOT/.ref/scrcpy-$TAG"

mget() { awk -v s="[$1]" -v k="$2" '$0 == s {on=1; next} /^\[/ {on=0} on && $1 == k {gsub(/"/, "", $3); print $3; exit}' "$ROOT/manifest.toml"; }
sha() { shasum -a 256 "$1" | cut -d' ' -f1; }
die() { echo "error: $*" >&2; exit 1; }

[ "$(sha "$PATCH")" = "$(mget scrcpy_server_patched patch_sha256)" ] || die "patch checksum differs from manifest.toml"
if [ ! -d "$REF/server" ]; then
  git clone --quiet --depth 1 --branch "$TAG" https://github.com/Genymobile/scrcpy.git "$REF"
fi
[ "$(git -C "$REF" rev-parse HEAD)" = "$(mget scrcpy commit)" ] || die "$REF is not at the pinned commit"

SDK="${ANDROID_SDK_FOR_PHONESTRA:-$HOME/Library/Android/sdk}"
[ -d "$SDK/platforms/android-35" ] || SDK="${ANDROID_HOME:-}"
[ -d "$SDK/platforms/android-35" ] && [ -d "$SDK/build-tools/36.0.0" ] ||
  die "need Android SDK platform 35 and build-tools 36.0.0 (set ANDROID_SDK_FOR_PHONESTRA)"
JH="${JAVA17_HOME:-$( (/usr/libexec/java_home -v 17) 2>/dev/null || true)}"
[ -x "$JH/bin/javac" ] || die "need JDK 17 (set JAVA17_HOME)"

W="$(mktemp -d)"; trap 'rm -rf "$W"' EXIT
cp -R "$REF/server" "$W/"
(cd "$W" && git apply -p1 "$PATCH")
mkdir -p "$W/out"
(cd "$W/server" && ANDROID_HOME="$SDK" ANDROID_PLATFORM=35 ANDROID_BUILD_TOOLS=36.0.0 BUILD_DIR="$W/out" \
   JAVA_HOME="$JH" PATH="$JH/bin:$PATH" bash ./build_without_gradle.sh >/dev/null)

NEW="$(sha "$W/out/scrcpy-server")"
echo "built: $NEW"
if [ "${1:-}" = --install ]; then
  cp "$W/out/scrcpy-server" "$OUT"
  echo "installed $OUT; set built_sha256 = \"$NEW\" in manifest.toml"
elif [ -f "$OUT" ]; then
  OLD="$(sha "$OUT")"
  [ "$OLD" = "$NEW" ] && echo "identical to the committed binary" ||
    echo "differs from the committed binary ($OLD); the build is not byte-reproducible or inputs changed"
fi
