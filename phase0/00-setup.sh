#!/usr/bin/env bash
# Phase 0 / step 0: install the pinned scrcpy release locally, check adb,
# then (if a phone is attached) dump device facts, encoders and displays.
#
#   phase0/00-setup.sh            # install + device report
#   phase0/00-setup.sh --no-device  # install only
source "$(dirname "$0")/lib.sh"

OUT="$(out_dir 00-setup)"

# --- 1. scrcpy (official release tarball, checksum pinned in manifest.toml) --------
if [ ! -x "$SCRCPY" ]; then
  tarball="scrcpy-$SCRCPY_PLAT-v$SCRCPY_VERSION.tar.gz"
  dl="$TOOLS_DIR/downloads/scrcpy-v$SCRCPY_VERSION"
  mkdir -p "$dl" "$TOOLS_DIR/scrcpy"
  if [ ! -f "$dl/$tarball" ]; then
    log "downloading $tarball"
    curl -fL --proto '=https' -o "$dl/$tarball" \
      "https://github.com/Genymobile/scrcpy/releases/download/v$SCRCPY_VERSION/$tarball"
  fi
  want="$(manifest_get scrcpy "$SCRCPY_SHA_KEY")"
  got="$(sha256_of "$dl/$tarball")"
  [ "$want" = "$got" ] || die "checksum mismatch for $tarball: want $want got $got"
  tar -xzf "$dl/$tarball" -C "$TOOLS_DIR/scrcpy"
  log "installed scrcpy into $SCRCPY_DIR"
fi
server_sha="$(sha256_of "$SCRCPY_DIR/scrcpy-server")"
[ "$server_sha" = "$(manifest_get scrcpy server_sha256)" ] || die "bundled scrcpy-server checksum mismatch"

{
  echo "== host"; uname -a
  if command -v sw_vers >/dev/null; then sw_vers; else cat /etc/os-release 2>/dev/null | head -4; fi
  echo "== adb: $ADB"; "$ADB" version | head -2
  echo "== scrcpy: $SCRCPY"; "$SCRCPY" --version 2>&1 | head -1
  echo "scrcpy-server sha256 OK ($server_sha)"
} | tee "$OUT/host.txt"

[ "${1:-}" = "--no-device" ] && exit 0

# --- 2. device -----------------------------------------------------------------------
require_device
"$ADB" devices -l | tee "$OUT/devices.txt"
ashell getprop >"$OUT/getprop.txt"
log "key properties:"
for p in ro.serialno ro.product.model ro.product.device ro.build.version.release ro.build.version.sdk \
         ro.build.version.release_or_preview_display ro.build.version.oneui ro.build.display.id \
         ro.build.version.security_patch ro.soc.model ro.product.cpu.abi; do
  printf '  %-45s %s\n' "$p" "$(grep -F "[$p]" "$OUT/getprop.txt" | sed 's/.*: \[\(.*\)\]/\1/')"
done | tee "$OUT/device-summary.txt"

# Settings that plausibly matter for desktop mode / power. Grep, don't guess keys.
{
  echo "== settings global (desktop/dex/freeform/stay_on)"
  ashell settings list global | grep -i -E 'desk|dex|freeform|resizable|stay_on|development' || true
  echo "== settings secure (desk/dex)"
  ashell settings list secure | grep -i -E 'desk|dex' || true
  echo "== settings system (desk/dex/screen_off_timeout)"
  ashell settings list system | grep -i -E 'desk|dex|screen_off_timeout' || true
  echo "== packages matching desktop/dex"
  ashell pm list packages | grep -i -E 'desktop|dex' || true
  echo "== feature flags (freeform / desktop)"
  ashell pm list features | grep -i -E 'freeform|desktop|dex' || true
} | tee "$OUT/desktop-settings.txt"

log "listing encoders / displays via scrcpy"
"$SCRCPY" --list-encoders >"$OUT/encoders.txt" 2>&1 || true
"$SCRCPY" --list-displays >"$OUT/displays.txt" 2>&1 || true
grep -E -- '--video-codec|--audio-codec' "$OUT/encoders.txt" | sed 's/^ *//' || true
cat "$OUT/displays.txt"

# Clipboard: does dumpsys reveal clip types without a helper? (Cheap check.)
ashell dumpsys clipboard >"$OUT/dumpsys-clipboard.txt" 2>&1 || true
ashell service list | grep -i clip >"$OUT/clipboard-services.txt" || true

log "done -> $OUT"
