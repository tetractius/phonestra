#!/usr/bin/env bash
# Phase 0 / step 2c (unattended, no window on the computer): with the PR #7055 server and
# mirroring off (restored on exit), measure from Android's own state:
#   A. does an injected mouse drag (what scrcpy's sdk mouse does) on a title bar move a window?
#   B. live preset switch: do `wm density -d` / `wm size -d` change the running display, and do
#      open DeX windows survive it?
source "$(dirname "$0")/lib.sh"
require_scrcpy
require_device

OUT="$(out_dir 26-auto-windows)"
R="$OUT/results.txt"; : >"$R"
SERVER="$TOOLS_DIR/scrcpy-server-$SCRCPY_VERSION-pr7055"
[ -f "$SERVER" ] || "$P0_DIR/spike/build-server-pr7055.sh"
export SCRCPY_SERVER_PATH="$SERVER"
NOTES_CMP="com.samsung.android.app.notes/.memolist.MemoListActivity"

orig_mirror="$(ashell settings get secure mirror_built_in_display | tr -d '\r')"
cleanup() {
  [ -n "${VD_ID:-}" ] && { ashell wm density reset -d "$VD_ID" >/dev/null 2>&1; ashell wm size reset -d "$VD_ID" >/dev/null 2>&1; }
  stop_session
  ashell settings put secure mirror_built_in_display "$orig_mirror" >/dev/null 2>&1 || true
  log "restored mirror_built_in_display=$orig_mirror"
}
trap cleanup EXIT
ashell settings put secure mirror_built_in_display 0

# task_bounds <package>: "l t r b" of that package's task, from dumpsys activity activities
task_bounds() {
  ashell dumpsys activity activities | awk -v pkg="$1" '
    /^ *\* Task\{/ { on = index($0, pkg) > 0 }
    on && /mBounds=Rect\(/ { sub(/.*mBounds=Rect\(/, ""); sub(/\).*/, ""); gsub(/[,-]/, " "); print; exit }' |
    awk '{print $1, $2, $3, $4}'
}
task_mode() { ashell dumpsys activity activities | grep -E "^ *\* Task\{.*$1" | grep -o 'mode=[a-z]*' | head -1 | cut -d= -f2; }
disp_info() { ashell dumpsys display | grep -o "DisplayInfo{\"scrcpy\", displayId $VD_ID[^}]*" | grep -o 'real [0-9]* x [0-9]*\|density [0-9]*' | tr '\n' ' '; }

wake_device
start_session "$OUT/session.log" --new-display=1920x1200/200 --video-codec=h265 --no-audio \
  --no-window --record="$OUT/session.mkv" --time-limit=90 || die "no session"
sleep 6
ashell am start --display "$VD_ID" -n "$NOTES_CMP" >/dev/null 2>&1
sleep 4
echo "Notes task mode: $(task_mode com.samsung.android.app.notes)" | tee -a "$R"

# --- A. injected mouse drag on the title bar -------------------------------------------------
b0="$(task_bounds com.samsung.android.app.notes)"
echo "A. bounds before: $b0" | tee -a "$R"
if [ -n "$b0" ]; then
  set -- $b0
  x=$(( ($1 + $3) / 2 )); y=$(( $2 + 18 ))          # middle of the caption bar
  ashell input mouse -d "$VD_ID" draganddrop "$x" "$y" $((x - 300)) $((y + 150)) 800 2>&1 | head -2 | tee -a "$R"
  sleep 2
  b1="$(task_bounds com.samsung.android.app.notes)"
  echo "A. bounds after injected mouse drag ($x,$y)->($((x - 300)),$((y + 150))): $b1" | tee -a "$R"
  [ "$b0" != "$b1" ] && echo "A. RESULT: window MOVED with injected mouse" | tee -a "$R" \
                     || echo "A. RESULT: window did NOT move with injected mouse" | tee -a "$R"
  ashell input touchscreen -d "$VD_ID" swipe "$x" "$y" $((x + 200)) $((y + 100)) 800 2>/dev/null
  sleep 2
  echo "A. bounds after injected touch swipe: $(task_bounds com.samsung.android.app.notes)" | tee -a "$R"
fi

# --- B. live density / size change ------------------------------------------------------------
echo "B. display before: $(disp_info)" | tee -a "$R"
ashell wm density 160 -d "$VD_ID"; sleep 4
echo "B. after wm density 160: $(disp_info) | Notes: $(task_mode com.samsung.android.app.notes)" | tee -a "$R"
ashell wm density reset -d "$VD_ID"; sleep 3
echo "B. after density reset: $(disp_info)" | tee -a "$R"
ashell wm size 1920x1080 -d "$VD_ID"; sleep 4
echo "B. after wm size 1920x1080: $(disp_info) | Notes: $(task_mode com.samsung.android.app.notes)" | tee -a "$R"
ashell wm size reset -d "$VD_ID"; sleep 3
echo "B. after size reset: $(disp_info)" | tee -a "$R"
stop_session
for t in 10 30 45 60; do frame_at "$OUT/session.mkv" "$t" "$OUT/frame-$t.png"; done
log "results -> $R"
