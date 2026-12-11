#!/usr/bin/env bash
# Phase 0 / step 1: virtual-display presets x densities.
# For each WxH/dpi: start a new display, wait for DeX to settle, capture the desktop
# (recording frame + dumpsys), then run the spike AnimActivity on that display to
# measure the fps the encoder sustains (--max-fps=120 --print-fps).
#
#   phase0/10-presets.sh                          # all combos, HEVC
#   CODEC=h264 phase0/10-presets.sh 3840x2160/320 # selected combos
#   DUR=30 SETTLE=8 phase0/10-presets.sh
source "$(dirname "$0")/lib.sh"
require_scrcpy
require_device
ensure_spike_apk

OUT="$(out_dir 10-presets)"
CODEC="${CODEC:-h265}"
DUR="${DUR:-25}"        # total seconds per run (scrcpy --time-limit)
SETTLE="${SETTLE:-7}"   # seconds before snapshotting the desktop
BUFFER="${BUFFER:-0}"   # --video-buffer ms (0 = USB default)
if [ $# -gt 0 ]; then COMBOS="$*"; else COMBOS="${COMBOS:-\
1920x1200/160 1920x1200/200 1920x1200/240 \
1920x1080/160 1920x1080/200 1920x1080/240 \
1280x720/160 1280x720/213 \
3840x2160/320 3840x2160/400 3840x2160/480}"; fi

SUMMARY="$OUT/summary-$CODEC-$PHONESTRA_TRANSPORT_ACTUAL.tsv"
printf 'combo\tcodec\ttransport\tbuffer_ms\tvd_id\thome_activity\tsettings_mode\tanim_fps\trec\tvd_during\tvd_after\n' >"$SUMMARY"

# task_mode <dumpsys-activities file> <package>: windowing mode of that package's task
task_mode() { grep -E '^ *\* Task\{.*'"$2" "$1" | grep -o 'mode=[a-z_-]*' | head -1 | cut -d= -f2; }

for combo in $COMBOS; do
  tag="$(echo "$combo" | tr '/' '_')_${CODEC}_${PHONESTRA_TRANSPORT_ACTUAL}"
  rec="$OUT/$tag.mkv"; logf="$OUT/$tag.log"
  log "=== $combo ($CODEC, $PHONESTRA_TRANSPORT_ACTUAL)"
  rm -f "$rec"
  if ! start_session "$logf" --new-display="$combo" --video-codec="$CODEC" --max-fps=120 \
        --video-buffer="$BUFFER" --no-audio --window-title="phonestra-p0 $combo $CODEC" \
        --record="$rec" --time-limit="$DUR"; then
    printf '%s\t%s\t%s\t%s\t-\t-\t-\tFAILED\t-\t-\t-\n' "$combo" "$CODEC" "$PHONESTRA_TRANSPORT_ACTUAL" "$BUFFER" >>"$SUMMARY"
    stop_session; continue
  fi
  sleep "$SETTLE"
  t_desk="$(now_s)"
  ashell dumpsys display >"$OUT/$tag.dumpsys-display.txt" 2>&1
  ashell dumpsys window displays >"$OUT/$tag.dumpsys-window.txt" 2>&1
  vd_during="$(grep -c 'virtual:com.android.shell,2000,scrcpy' "$OUT/$tag.dumpsys-display.txt" || true)"

  # DeX check: which home activity runs on the display, and does a normal app get a
  # freeform (desktop) window there?
  ashell am start --display "$VD_ID" -a android.settings.SETTINGS >/dev/null 2>&1 || true
  sleep 3
  t_settings="$(now_s)"
  ashell dumpsys activity activities >"$OUT/$tag.dumpsys-activities.txt" 2>&1
  disp="$(awk -v d="Display #$VD_ID " 'index($0, d) == 1 {on = 1; print; next} /^Display #/ {on = 0} on' "$OUT/$tag.dumpsys-activities.txt")"
  printf '%s\n' "$disp" >"$OUT/$tag.display-tasks.txt"
  home="$(printf '%s\n' "$disp" | grep -o 'type=home I=[^ ]*' | head -1 | sed 's/.*I=//')"
  smode="$(task_mode "$OUT/$tag.display-tasks.txt" 'com.android.settings')"

  # Load test: the spike animation fullscreen (--windowingMode 1) on the same display
  ashell am start --display "$VD_ID" --windowingMode 1 -n "$SPIKE_PKG/.AnimActivity" >/dev/null 2>&1 || log "am start anim failed"
  t_anim="$(now_s)"
  wait "$SESSION_PID" 2>/dev/null || true
  t_end="$(now_s)"

  # Map wall-clock moments onto recording time, counting back from the end of the recording
  dur="$(ffprobe -v error -show_entries format=duration -of csv=p=0 "$rec" 2>/dev/null || echo 0)"
  at() { awk -v d="$dur" -v e="$t_end" -v t="$1" -v off="$2" 'BEGIN { x = d - (e - t) + off; if (x < 0) x = 0; printf "%.2f", x }'; }
  frame_at "$rec" "$(at "$t_desk" -1)" "$OUT/$tag.1-desktop.png"
  frame_at "$rec" "$(at "$t_settings" 0)" "$OUT/$tag.2-settings.png"
  frame_at "$rec" eof "$OUT/$tag.3-anim.png"
  anim_n="$(awk -v a="$t_anim" -v e="$t_end" 'BEGIN { n = int(e - a) - 3; print (n < 1 ? 1 : n) }')"
  fps="$(fps_summary "$logf" "$anim_n")"
  recinfo="$(ffprobe -v error -select_streams v:0 -show_entries stream=codec_name,width,height \
             -of csv=p=0 "$rec" 2>/dev/null | head -1)"
  sleep 1
  vd_after="$(vd_count)"
  log "   home=$home settings=$smode | anim $fps | rec=$recinfo | vd lines during=$vd_during after=$vd_after"
  printf '%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\n' "$combo" "$CODEC" "$PHONESTRA_TRANSPORT_ACTUAL" "$BUFFER" \
    "$VD_ID" "${home:-?}" "${smode:-?}" "$fps" "$recinfo" "$vd_during" "$vd_after" >>"$SUMMARY"
done

log "summary -> $SUMMARY"
column -t -s "$(printf '\t')" "$SUMMARY" 2>/dev/null || cat "$SUMMARY"
