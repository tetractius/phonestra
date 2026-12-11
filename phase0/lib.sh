# shellcheck shell=bash
# Common helpers for Phase 0 scripts. Source it, don't run it.
# Works on macOS (bash 3.2+) and Linux.

set -euo pipefail

P0_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "$P0_DIR/.." && pwd)"
TOOLS_DIR="$REPO_ROOT/.tools"

# --- manifest ---------------------------------------------------------------
# manifest_get <section> <key>  -> value of key = "value" inside [section]
manifest_get() {
  awk -v sec="[$1]" -v key="$2" '
    $0 == sec { ins = 1; next }
    /^\[/     { ins = 0 }
    ins && $1 == key { sub(/^[^=]*=[ \t]*"/, ""); sub(/".*$/, ""); print; exit }
  ' "$REPO_ROOT/manifest.toml"
}

SCRCPY_VERSION="$(manifest_get scrcpy version)"

# --- platform ---------------------------------------------------------------
case "$(uname -s)-$(uname -m)" in
  Darwin-arm64)  SCRCPY_PLAT="macos-aarch64"; SCRCPY_SHA_KEY="macos_aarch64_sha256" ;;
  Linux-x86_64)  SCRCPY_PLAT="linux-x86_64";  SCRCPY_SHA_KEY="linux_x86_64_sha256" ;;
  *) echo "unsupported platform $(uname -s)-$(uname -m)" >&2; exit 1 ;;
esac
SCRCPY_DIR="$TOOLS_DIR/scrcpy/scrcpy-$SCRCPY_PLAT-v$SCRCPY_VERSION"
SCRCPY="$SCRCPY_DIR/scrcpy"

sha256_of() {
  if command -v sha256sum >/dev/null 2>&1; then sha256sum "$1" | cut -d' ' -f1
  else shasum -a 256 "$1" | cut -d' ' -f1; fi
}

# --- adb ----------------------------------------------------------------------
# One adb for everything (scrcpy honours $ADB too), so two adb versions don't
# keep killing each other's server. Order: $ADB, adb on PATH, scrcpy's bundled adb.
if [ -z "${ADB:-}" ]; then
  if command -v adb >/dev/null 2>&1; then ADB="$(command -v adb)"
  else ADB="$SCRCPY_DIR/adb"; fi
fi
export ADB

adb_() { "$ADB" "$@"; }
ashell() { "$ADB" shell "$@"; }

# --- output -------------------------------------------------------------------
# out_dir <name>  -> creates and echoes phase0/out/<name>
out_dir() { local d="$P0_DIR/out/$1"; mkdir -p "$d"; echo "$d"; }

log() { printf '[%s] %s\n' "$(date +%H:%M:%S)" "$*" >&2; }
die() { log "ERROR: $*"; exit 1; }

# --- preconditions --------------------------------------------------------------
require_scrcpy() {
  [ -x "$SCRCPY" ] || die "scrcpy $SCRCPY_VERSION not installed; run phase0/00-setup.sh first"
}

# --- device identity -----------------------------------------------------------
# One phone can show up as several adb serials at once: the USB serial,
# "ip:port" after `adb tcpip`, "adb-<id>._adb-tls-connect._tcp" from Wireless
# debugging. Identity is ro.serialno; transport is "usb" if `adb devices -l`
# shows a usb: field, else "wifi".
#
# list_devices -> lines "<adb-serial> <usb|wifi> <ro.serialno>" (ready devices only)
list_devices() {
  "$ADB" devices -l | awk 'NR > 1 && $2 == "device" {
      t = "wifi"; for (i = 3; i <= NF; i++) if ($i ~ /^usb:/) t = "usb"; print $1, t }' |
  while read -r s t; do
    printf '%s %s %s\n' "$s" "$t" "$("$ADB" -s "$s" shell getprop ro.serialno </dev/null | tr -d '\r')"
  done
}

# require_device: picks one adb serial and exports ANDROID_SERIAL (honoured by adb
# and by scrcpy, app/src/server.c:1006-1009 in v5.0.1).
#   ANDROID_SERIAL=<serial>          force a specific adb serial
#   PHONESTRA_DEVICE=<ro.serialno>   choose the phone when several are attached
#   PHONESTRA_TRANSPORT=usb|wifi     preferred transport for that phone (default usb)
# Exports PHONESTRA_DEVICE and PHONESTRA_TRANSPORT_ACTUAL.
require_device() {
  local devs ids want cand line
  devs="$(list_devices)"
  if [ -z "$devs" ]; then
    local raw; raw="$("$ADB" devices | awk 'NR > 1 && NF >= 2')"
    case "$raw" in
      *unauthorized*) die "device unauthorized: unlock the phone and accept the USB debugging prompt" ;;
      *no\ permissions*) die "no permissions (Linux): udev rule missing, see phase0/50-linux-check.sh output" ;;
      *offline*) die "device offline: replug / toggle USB debugging" ;;
      *) die "no device. Plug the phone in over USB, unlock it, accept the 'Allow USB debugging' prompt." ;;
    esac
  fi
  if [ -n "${ANDROID_SERIAL:-}" ]; then
    line="$(printf '%s\n' "$devs" | awk -v s="$ANDROID_SERIAL" '$1 == s')"
    [ -n "$line" ] || { printf '%s\n' "$devs" >&2; die "ANDROID_SERIAL=$ANDROID_SERIAL not attached/ready"; }
  else
    ids="$(printf '%s\n' "$devs" | awk '{print $3}' | sort -u)"
    if [ -n "${PHONESTRA_DEVICE:-}" ]; then ids="$PHONESTRA_DEVICE"; fi
    if [ "$(printf '%s\n' "$ids" | wc -l | tr -d ' ')" -gt 1 ]; then
      printf '%s\n' "$devs" >&2
      die "several phones attached; export PHONESTRA_DEVICE=<ro.serialno> (3rd column)"
    fi
    want="${PHONESTRA_TRANSPORT:-usb}"
    cand="$(printf '%s\n' "$devs" | awk -v id="$ids" '$3 == id')"
    line="$(printf '%s\n' "$cand" | awk -v t="$want" '$2 == t' | head -1)"
    if [ -z "$line" ]; then
      line="$(printf '%s\n' "$cand" | head -1)"
      [ -n "$line" ] || die "phone $ids not attached"
      log "no $want transport for $ids; using $(echo "$line" | awk '{print $2}')"
    fi
  fi
  ANDROID_SERIAL="$(echo "$line" | awk '{print $1}')"
  PHONESTRA_TRANSPORT_ACTUAL="$(echo "$line" | awk '{print $2}')"
  PHONESTRA_DEVICE="$(echo "$line" | awk '{print $3}')"
  export ANDROID_SERIAL PHONESTRA_TRANSPORT_ACTUAL PHONESTRA_DEVICE
  log "device $PHONESTRA_DEVICE via $PHONESTRA_TRANSPORT_ACTUAL ($ANDROID_SERIAL)"
}

# pause_for_user <message>: interactive prompt; skipped when NONINTERACTIVE=1
pause_for_user() {
  if [ "${NONINTERACTIVE:-0}" = 1 ]; then log "(non-interactive) $*"; return 0; fi
  printf '\n>>> %s\n    press Enter to continue... ' "$*" >&2
  read -r _ </dev/tty
}

# ask_user <question> <outfile>: records a free-text answer
ask_user() {
  local ans=""
  if [ "${NONINTERACTIVE:-0}" = 1 ]; then ans="(skipped)"
  else printf '\n??? %s\n    > ' "$1" >&2; read -r ans </dev/tty; fi
  printf '%s: %s\n' "$1" "$ans" >>"$2"
}

# --- scrcpy sessions (shared by 10/30/60 scripts) ---------------------------------
SPIKE_PKG="phonestra.spike"

ensure_spike_apk() {
  if ! ashell pm path "$SPIKE_PKG" 2>/dev/null | grep -q package:; then
    [ -f "$P0_DIR/spike/build/phonestra-spike.apk" ] || "$P0_DIR/spike/build.sh" >&2
    log "installing spike APK"
    adb_ install -r "$P0_DIR/spike/build/phonestra-spike.apk" >&2
  fi
}

# start_session <logfile> <scrcpy args...>
# Starts scrcpy in the background (window on, fps printing on, shortcut mod moved to
# RCtrl so Cmd/Alt combos reach DeX). Sets SESSION_PID and VD_ID (from the server log
# line "New display: WxH/dpi (id=N)", NewDisplayCapture.java:238).
start_session() {
  local logf="$1"; shift
  "$SCRCPY" --print-fps --shortcut-mod=rctrl "$@" >"$logf" 2>&1 &
  SESSION_PID=$!
  VD_ID=""
  local i=0
  while [ "$i" -lt 60 ]; do
    VD_ID="$(sed -n 's/.*New display: .*(id=\([0-9][0-9]*\)).*/\1/p' "$logf" | head -1)"
    [ -n "$VD_ID" ] && break
    kill -0 "$SESSION_PID" 2>/dev/null || break
    sleep 0.5; i=$((i + 1))
  done
  if [ -z "$VD_ID" ]; then log "no virtual display id; tail of $logf:"; tail -8 "$logf" >&2; return 1; fi
}

# stop_session: SIGTERM, then SIGKILL after 5 s (scrcpy 5.0.1 was seen ignoring SIGTERM/SIGINT
# with a frozen stream; the server still tears the virtual display down when the client dies).
stop_session() {
  local i=0
  kill -TERM "$SESSION_PID" 2>/dev/null || true
  while kill -0 "$SESSION_PID" 2>/dev/null && [ "$i" -lt 10 ]; do sleep 0.5; i=$((i + 1)); done
  if kill -0 "$SESSION_PID" 2>/dev/null; then
    log "scrcpy ignored SIGTERM; sending SIGKILL"
    kill -KILL "$SESSION_PID" 2>/dev/null || true
  fi
  wait "$SESSION_PID" 2>/dev/null || true
}

# wake_device: scrcpy only powers the device on at start for display 0
# (Controller.java:231), never for --new-display sessions, so wake it ourselves.
wake_device() { ashell input keyevent KEYCODE_WAKEUP >/dev/null 2>&1 || true; sleep 1; }

# start_anim <display-id>: continuous redraw so the encoder always has frames
start_anim() { ashell am start --display "$1" -n "$SPIKE_PKG/.AnimActivity" >/dev/null 2>&1 || log "am start failed"; }

# fps_summary <logfile> [last-n]: stats over scrcpy's once-per-second "N fps" lines
# (fps_counter.c:52-55). With last-n, only the last n samples (e.g. the animation phase);
# otherwise all samples minus the first two (start-up ramp).
fps_summary() {
  sed -n 's/.*INFO: \([0-9][0-9]*\) fps.*/\1/p' "$1" |
    if [ -n "${2:-}" ]; then tail -n "$2"; else tail -n +3; fi | sort -n |
    awk '{a[NR] = $1; s += $1} END {
      if (NR == 0) { print "fps: no samples"; exit }
      printf "fps: n=%d min=%d median=%d max=%d mean=%.1f\n", NR, a[1], a[int((NR + 1) / 2)], a[NR], s / NR }'
}

# now_s: wall clock with sub-second resolution
now_s() { perl -MTime::HiRes=time -e 'printf "%.2f\n", time' 2>/dev/null || date +%s; }

# vd_count: lines in `dumpsys display` naming scrcpy's virtual display (uniqueId
# "virtual:com.android.shell,2000,scrcpy,..."): >0 while a session runs, 0 after clean teardown
vd_count() { ashell dumpsys display | grep -c 'virtual:com.android.shell,2000,scrcpy' || true; }

# frame_at <recording> <seconds|eof> <png>   (seconds may be fractional)
frame_at() {
  if [ "$2" = eof ]; then ffmpeg -y -loglevel error -sseof -1.5 -i "$1" -frames:v 1 "$3" || true
  else ffmpeg -y -loglevel error -ss "$2" -i "$1" -frames:v 1 "$3" || true; fi
}

# rec_fps <recording> [last-n-seconds]: frames per wall second computed from the recording's
# packet timestamps (works with --no-window, where scrcpy's --print-fps has no window to count).
rec_fps() {
  ffprobe -v error -select_streams v:0 -show_entries packet=pts_time -of csv=p=0 "$1" 2>/dev/null |
    awk -F, '$1 != "" && $1 != "N/A" { b[int($1)]++; if (int($1) > m) m = int($1) }
      END { for (i = 0; i < m; i++) print b[i] + 0 }' |   # drop the last, partial second
    if [ -n "${2:-}" ]; then tail -n "$2"; else cat; fi | sort -n |
    awk '{a[NR] = $1; s += $1} END {
      if (NR == 0) { print "fps: no samples"; exit }
      printf "fps: n=%d min=%d median=%d max=%d mean=%.1f\n", NR, a[1], a[int((NR + 1) / 2)], a[NR], s / NR }'
}
