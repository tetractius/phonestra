#!/usr/bin/env bash
# Phase 0 / step 6: wireless feasibility (feeds Phase 4b; does not implement it).
#
#  A. "USB first, then Wi-Fi": scrcpy --tcpip (plain adb over TCP 5555, unencrypted)
#  B. Android 11+ Wireless debugging: adb pair + mDNS discovery (TLS)
#  For A and B: new display + spike animation with --video-buffer 0/30/50 ms, HEVC 8 Mbps.
#  C. Probes the Phase 4b design depends on:
#     C1 one phone = two adb serials, same ro.serialno (identity dedupe)
#     C2 both tunnel directions over Wi-Fi (default adb reverse, then --force-adb-forward)
#     C3 starting a session while the phone is locked (scrcpy's VD is ALWAYS_UNLOCKED on
#        Android 13+, NewDisplayCapture.java:224-228: does DeX show a lock screen at all?)
#     C4 --no-vd-destroy-content: do DeX windows survive a session restart, and where do they go?
#
#   ONLY=A|B|C  DPI=200  DUR=35  phase0/60-wireless.sh
source "$(dirname "$0")/lib.sh"
require_scrcpy

OUT="$(out_dir 60-wireless)"
DPI="${DPI:-200}"
PRESET="1920x1200/$DPI"
DUR="${DUR:-35}"
BITRATE="${BITRATE:-8M}"
NOTES="$OUT/answers.txt"
ONLY="${ONLY:-}"
echo "# $(date) preset=$PRESET bitrate=$BITRATE" >>"$NOTES"

# sweep <label>: buffer sweep on the currently exported ANDROID_SERIAL
sweep() {
  local label="$1" buf tag
  for buf in 0 30 50; do
    tag="$label-buf$buf"
    log "=== $tag ($ANDROID_SERIAL)"
    start_session "$OUT/$tag.log" --new-display="$PRESET" --video-codec=h265 --video-bit-rate="$BITRATE" \
      --max-fps=120 --video-buffer="$buf" --no-audio --time-limit="$DUR" \
      --window-title="phonestra-p0 $tag" || { stop_session; continue; }
    sleep 3
    start_anim "$VD_ID"
    log "   move the mouse / type / scroll in DeX while it runs (${DUR}s)"
    wait "$SESSION_PID" 2>/dev/null || true
    echo "$tag: $(fps_summary "$OUT/$tag.log" $((DUR - 8)))" | tee -a "$NOTES"
    ask_user "[$tag] latency feel (typing/pointer) and stutter (none/occasional/frequent)?" "$NOTES"
  done
}

usb_serial_for() { list_devices | awk -v id="$1" '$2 == "usb" && $3 == id {print $1; exit}'; }
wifi_serial_for() { list_devices | awk -v id="$1" '$2 == "wifi" && $3 == id {print $1; exit}'; }

# --- A. scrcpy --tcpip ------------------------------------------------------------------
if [ -z "$ONLY" ] || [ "$ONLY" = A ]; then
  PHONESTRA_TRANSPORT=usb require_device
  [ "$PHONESTRA_TRANSPORT_ACTUAL" = usb ] || die "part A starts from USB: plug the phone in"
  ID="$PHONESTRA_DEVICE"; USB_SERIAL="$ANDROID_SERIAL"
  log "A: scrcpy --tcpip (enables adb tcpip 5555 on the phone and connects)"
  "$SCRCPY" --tcpip --new-display="$PRESET" --video-codec=h265 --no-audio --time-limit=8 \
    --window-title="phonestra-p0 tcpip-setup" >"$OUT/A-tcpip-setup.log" 2>&1 || true
  grep -i -E 'tcpip|connect|ip|error' "$OUT/A-tcpip-setup.log" | head -8 | tee -a "$NOTES"
  sleep 1
  echo "C1 identity (serial transport ro.serialno):" | tee -a "$NOTES"
  list_devices | tee -a "$NOTES"
  WIFI_SERIAL="$(wifi_serial_for "$ID")"
  [ -n "$WIFI_SERIAL" ] || die "no Wi-Fi serial for $ID after --tcpip; see $OUT/A-tcpip-setup.log"
  pause_for_user "Unplug the USB cable now (Wi-Fi only from here; replug when asked)"
  export ANDROID_SERIAL="$WIFI_SERIAL"
  sweep A-tcpip

  log "C2: forward tunnel over Wi-Fi (--force-adb-forward)"
  "$SCRCPY" --new-display="$PRESET" --video-codec=h265 --video-bit-rate="$BITRATE" --no-audio --print-fps \
    --force-adb-forward --time-limit=12 --window-title="phonestra-p0 forward" >"$OUT/C2-forward.log" 2>&1 || true
  echo "C2 forward tunnel: $(grep -c 'New display' "$OUT/C2-forward.log") session(s) started; $(fps_summary "$OUT/C2-forward.log")" | tee -a "$NOTES"
  echo "C2 reverse tunnel (default): used by the sweep above" | tee -a "$NOTES"

  log "A: closing the unencrypted tcpip port (adbd back to USB mode)"
  adb_ -s "$WIFI_SERIAL" usb >/dev/null 2>&1 || true
  adb_ disconnect "$WIFI_SERIAL" >/dev/null 2>&1 || true
  unset ANDROID_SERIAL
  pause_for_user "Replug the USB cable"
fi

# --- B. Wireless debugging (TLS, pairing + mDNS) ------------------------------------------
if [ -z "$ONLY" ] || [ "$ONLY" = B ]; then
  { echo "== adb mdns check ($ADB)"; adb_ mdns check 2>&1; } | tee -a "$NOTES"
  if [ -x "$SCRCPY_DIR/adb" ] && [ "$SCRCPY_DIR/adb" != "$ADB" ]; then
    echo "(bundled scrcpy adb: $("$SCRCPY_DIR/adb" version | sed -n 2p); not started here to keep one adb server)" | tee -a "$NOTES"
  fi
  pause_for_user "On the phone: Settings > Developer options > Wireless debugging: ON (same Wi-Fi as this computer), then 'Pair device with pairing code' and leave that dialog open"
  { echo "== adb mdns services (pairing dialog open)"; adb_ mdns services 2>&1; } | tee -a "$NOTES"
  if [ "${NONINTERACTIVE:-0}" != 1 ]; then
    printf '\n??? pairing IP:port shown on the phone > ' >&2; read -r PAIR_ADDR </dev/tty
    printf '??? 6-digit pairing code > ' >&2; read -r PAIR_CODE </dev/tty
    adb_ pair "$PAIR_ADDR" "$PAIR_CODE" 2>&1 | tee -a "$NOTES"
  fi
  log "waiting up to 20 s for mDNS auto-connect (_adb-tls-connect._tcp)"
  i=0; TLS_SERIAL=""
  while [ $i -lt 20 ]; do
    TLS_SERIAL="$(adb_ devices | awk 'NR > 1 && $2 == "device" && $1 ~ /_adb-tls-connect/ {print $1; exit}')"
    [ -n "$TLS_SERIAL" ] && break
    sleep 1; i=$((i + 1))
  done
  { echo "== adb mdns services (after pairing)"; adb_ mdns services 2>&1; echo "== adb devices -l"; adb_ devices -l; } | tee -a "$NOTES"
  if [ -z "$TLS_SERIAL" ]; then
    echo "B: no mDNS auto-connect within 20 s" | tee -a "$NOTES"
    if [ "${NONINTERACTIVE:-0}" != 1 ]; then
      printf '\n??? IP:port under "IP address & Port" on the Wireless debugging screen > ' >&2; read -r CONN_ADDR </dev/tty
      adb_ connect "$CONN_ADDR" 2>&1 | tee -a "$NOTES"; TLS_SERIAL="$CONN_ADDR"
    fi
  else
    echo "B: auto-connected via mDNS after ${i}s as $TLS_SERIAL" | tee -a "$NOTES"
  fi
  echo "C1 identity with TLS transport:" | tee -a "$NOTES"; list_devices | tee -a "$NOTES"
  if [ -n "$TLS_SERIAL" ]; then
    export ANDROID_SERIAL="$TLS_SERIAL"
    pause_for_user "Unplug USB for the TLS runs (optional but more realistic)"
    sweep B-tls
  fi
fi

# --- C3/C4. locked phone, windows across restarts (any transport) --------------------------
if [ -z "$ONLY" ] || [ "$ONLY" = C ] || [ -n "${ANDROID_SERIAL:-}" ]; then
  [ -n "${ANDROID_SERIAL:-}" ] || require_device
  pause_for_user "C3: lock the phone (power button) and wait until it's locked"
  start_session "$OUT/C3-locked.log" --new-display="$PRESET" --video-codec=h265 --no-audio \
    --window-title="phonestra-p0 locked" || true
  sleep 5
  ashell dumpsys window | grep -i -E 'keyguard|mShowingLockscreen|mDreamingLockscreen' | head -8 >"$OUT/C3-keyguard.txt" 2>&1 || true
  ask_user "C3: with the phone locked, what did the window show (DeX desktop / lock screen / black)? Could you unlock from the window?" "$NOTES"
  stop_session

  log "C4: session 1 with --no-vd-destroy-content; start an app on it, then restart"
  start_session "$OUT/C4-s1.log" --new-display="$PRESET" --video-codec=h265 --no-audio \
    --no-vd-destroy-content --window-title="phonestra-p0 restart-1" || true
  start_anim "$VD_ID"
  pause_for_user "C4: also open one DeX app window (e.g. My Files), then press Enter to end session 1"
  stop_session; sleep 2
  ashell dumpsys activity activities >"$OUT/C4-after-s1.txt" 2>&1
  start_session "$OUT/C4-s2.log" --new-display="$PRESET" --video-codec=h265 --no-audio \
    --no-vd-destroy-content --window-title="phonestra-p0 restart-2" || true
  sleep 5
  ashell dumpsys activity activities >"$OUT/C4-in-s2.txt" 2>&1
  ask_user "C4: in session 2, are your windows back in DeX, on the phone screen, or gone?" "$NOTES"
  stop_session
fi
log "notes -> $NOTES"
