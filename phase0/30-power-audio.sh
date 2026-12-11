#!/usr/bin/env bash
# Phase 0 / step 3: screen-off / keep-awake behaviour with a virtual display, then audio.
#
# To make sleep happen inside the test window, this temporarily sets the phone's
# screen_off_timeout to 30 s and stay_on_while_plugged_in to 0 (so USB power alone doesn't
# keep it awake, as on Wi-Fi/battery), and restores both on exit (trap).
#
#   WAIT=120 PRESET=1920x1200/200 phase0/30-power-audio.sh
#   CASES="S2 S3 S4" AUDIO=0 NONINTERACTIVE=1 phase0/30-power-audio.sh   # unattended subset
# Power cases run with --no-window (control still works, app/src/cli.c:3050-3055) and measure
# fps from the recording, so nothing steals focus on the computer.
source "$(dirname "$0")/lib.sh"
require_scrcpy
require_device
ensure_spike_apk

OUT="$(out_dir 30-power-audio)"
PRESET="${PRESET:-1920x1200/200}"
WAIT="${WAIT:-120}"
NOTES="$OUT/answers.txt"
echo "# $(date) preset=$PRESET transport=$PHONESTRA_TRANSPORT_ACTUAL" >>"$NOTES"

orig_timeout="$(ashell settings get system screen_off_timeout | tr -d '\r')"
orig_stay="$(ashell settings get global stay_on_while_plugged_in | tr -d '\r')"
echo "original screen_off_timeout=$orig_timeout stay_on_while_plugged_in=$orig_stay" | tee -a "$NOTES"
restore() {
  ashell settings put system screen_off_timeout "$orig_timeout" >/dev/null 2>&1 || true
  ashell settings put global stay_on_while_plugged_in "$orig_stay" >/dev/null 2>&1 || true
  ashell cmd display power-reset 0 >/dev/null 2>&1 || true   # "power-on" doesn't exist on One UI 9
  wake_device
  log "restored screen_off_timeout=$orig_timeout stay_on_while_plugged_in=$orig_stay"
}
trap restore EXIT
ashell settings put system screen_off_timeout 30000
ashell settings put global stay_on_while_plugged_in 0

power_probe() { # <file>
  {
    echo "--- $(date +%T)"
    ashell dumpsys power | grep -E 'mWakefulness=|mHoldingDisplaySuspendBlocker=|mStayOn=|mScreenOffTimeoutSetting=' || true
    ashell dumpsys display | grep -E 'mGlobalDisplayState=|mState=' | head -6 || true
  } >>"$1" 2>&1
}

run_power_case() { # <tag> <extra-cmd or -> <scrcpy args...>
  local tag="$1" extra="$2"; shift 2
  log "=== power: $tag (watching ${WAIT}s)"
  wake_device   # every case starts from an awake phone, then the options do their thing
  case " ${CASES:-S1 S2 S3 S4} " in *" ${tag%%-*} "*) ;; *) log "skip $tag"; return ;; esac
  rm -f "$OUT/$tag.mkv"
  start_session "$OUT/$tag.log" --new-display="$PRESET" --video-codec=h265 --no-audio \
    --no-window --record="$OUT/$tag.mkv" "$@" || { stop_session; return; }
  sleep 4
  start_anim "$VD_ID"
  [ "$extra" != - ] && { log "running: $extra"; ashell "$extra" || log "  (failed)"; }
  local t=0
  while [ "$t" -lt "$WAIT" ]; do power_probe "$OUT/$tag.power.txt"; sleep 20; t=$((t + 20)); done
  ask_user "[$tag] phone's own screen: off / on / dim?" "$NOTES"
  stop_session
  # fps from the recording: last 30 s, and per-second series to see when it stopped
  echo "$tag: last-30s $(rec_fps "$OUT/$tag.mkv" 30) | wakefulness: $(grep -o 'mWakefulness=[A-Za-z]*' "$OUT/$tag.power.txt" | cut -d= -f2 | tr '\n' ' ')" | tee -a "$NOTES"
  echo "$tag: after exit stay_on_while_plugged_in=$(ashell settings get global stay_on_while_plugged_in | tr -d '\r')" | tee -a "$NOTES"
}

run_power_case S1-off-awake-active - --turn-screen-off --stay-awake --keep-active
run_power_case S2-off-only        - --turn-screen-off
run_power_case S3-off-active      - --turn-screen-off --keep-active
# Android 15+: power off the main display via the platform command instead of scrcpy
run_power_case S4-cmd-power-off   "cmd display power-off 0" --keep-active
ashell cmd display power-reset 0 >/dev/null 2>&1 || true

# --- audio --------------------------------------------------------------------------
[ "${AUDIO:-1}" = 1 ] || exit 0
for src in output playback; do
  tag="audio-$src"
  log "=== $tag"
  wake_device
  start_session "$OUT/$tag.log" --new-display="$PRESET" --video-codec=h265 \
    --audio-codec=opus --audio-source="$src" --window-title="phonestra-p0 $tag" || { stop_session; continue; }
  pause_for_user "[$tag] in DeX, play something with sound (YouTube in Chrome, Samsung Music)"
  ask_user "[$tag] heard on the Mac? lag vs video? phone speaker also playing?" "$NOTES"
  stop_session
  grep -i -E 'audio|error|warn' "$OUT/$tag.log" | head -10 | sed "s/^/$tag log: /" >>"$NOTES" || true
done
cat "$NOTES"
