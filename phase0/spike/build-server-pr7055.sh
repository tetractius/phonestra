#!/usr/bin/env bash
# Phase 0 spike: scrcpy-server 5.0.1 + upstream PR #7055 (merged 2026-12-10, not yet released).
# The PR makes Android 17 treat --new-display as desktop-capable (FLAG_ALLOWS_CONTENT_MODE_SWITCH
# instead of SHOULD_SHOW_SYSTEM_DECORATIONS + OWN_CONTENT_ONLY). Combined with
# `settings put secure mirror_built_in_display 0`, One UI 9 DeX gets real windows.
# Output: .tools/scrcpy-server-5.0.1-pr7055 (version string unchanged: 5.0.1).
source "$(dirname "$0")/../lib.sh"
REF="$REPO_ROOT/.ref/scrcpy-v$SCRCPY_VERSION"
[ -d "$REF/server" ] || git clone --quiet --depth 1 --branch "v$SCRCPY_VERSION" https://github.com/Genymobile/scrcpy.git "$REF"
W="$(mktemp -d)"; trap 'rm -rf "$W"' EXIT
cp -R "$REF/server" "$W/"
# Complete delta vs v5.0.1: PR #7055's two hunks + the API_37_ANDROID_17 constant it relies on
# (present on upstream master, absent in 5.0.1). Pinned in manifest.toml [scrcpy_server_patched].
PATCH="$REPO_ROOT/$(manifest_get scrcpy_server_patched patch)"
[ "$(sha256_of "$PATCH")" = "$(manifest_get scrcpy_server_patched patch_sha256)" ] || die "patch checksum mismatch"
(cd "$W" && git apply -p1 "$PATCH")
SDK="$HOME/Library/Android/sdk"; [ -d "$SDK/platforms/android-35" ] || SDK="${ANDROID_HOME:?}"
JH="$( (/usr/libexec/java_home -v 17) 2>/dev/null || echo "${JAVA_HOME:-}")"
mkdir -p "$W/out"
(cd "$W/server" && ANDROID_HOME="$SDK" ANDROID_PLATFORM=35 ANDROID_BUILD_TOOLS=36.0.0 BUILD_DIR="$W/out" \
   JAVA_HOME="$JH" PATH="$JH/bin:$PATH" bash ./build_without_gradle.sh >/dev/null)
cp "$W/out/scrcpy-server" "$TOOLS_DIR/scrcpy-server-$SCRCPY_VERSION-pr7055"
log "built $TOOLS_DIR/scrcpy-server-$SCRCPY_VERSION-pr7055"
