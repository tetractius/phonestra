#!/usr/bin/env bash
# Capture the README screenshot: the phone's DeX desktop at 1920x1200/200 with three windows
# that show nothing personal (Settings > Display, Clock timers, Calculator).
# Until the Phonestra app exists, this uses the Phase 0 setup: scrcpy 5.0.1 with the PR #7055
# server and mirroring off (restored on exit). The image is a frame of the recorded stream, i.e.
# exactly the pixels Phonestra will display.
#
#   scripts/readme-screenshot.sh            # -> docs/screenshots/desktop.png
# Always look at the result before committing it: notification icons in the taskbar are the
# phone owner's.
source "$(dirname "$0")/../phase0/lib.sh"
require_scrcpy
require_device

OUT="$(out_dir readme-screenshot)"
DEST="$REPO_ROOT/docs/screenshots"
SERVER="$TOOLS_DIR/scrcpy-server-$SCRCPY_VERSION-pr7055"
[ -f "$SERVER" ] || "$P0_DIR/spike/build-server-pr7055.sh"
export SCRCPY_SERVER_PATH="$SERVER"

orig_mirror="$(ashell settings get secure mirror_built_in_display | tr -d '\r')"
cleanup() { stop_session; ashell settings put secure mirror_built_in_display "$orig_mirror" >/dev/null 2>&1 || true
            log "restored mirror_built_in_display=$orig_mirror"; }
trap cleanup EXIT
ashell settings put secure mirror_built_in_display 0

# task_on_display <package>: id of that package's task on the virtual display
task_on_display() {
  ashell dumpsys activity activities | awk -v d="Display #$VD_ID " -v pkg=":$1" '
    index($0, d) == 1 { on = 1; next }  /^Display #/ { on = 0 }
    on && /^ *\* Task\{/ && index($0, pkg) { sub(/.*#/, ""); sub(/ .*/, ""); print; exit }'
}
place() {  # place <package> <l> <t> <r> <b>
  local id; id="$(task_on_display "$1")"
  [ -n "$id" ] || { log "no task for $1 on display $VD_ID"; return; }
  ashell am task resize "$id" "$2" "$3" "$4" "$5" >/dev/null 2>&1 || log "resize failed for $1 (task $id)"
}

wake_device
start_session "$OUT/session.log" --new-display=1920x1200/200 --video-codec=h265 --video-bit-rate=24M \
  --no-audio --no-window --record="$OUT/session.mkv" --time-limit=45 || die "no session"
sleep 7
ashell am start --display "$VD_ID" -a android.settings.DISPLAY_SETTINGS >/dev/null 2>&1; sleep 3
# Narrow enough (< 600 dp) for a single pane: the two-pane layout shows the account name.
place com.android.settings 70 60 690 1010
ashell am start --display "$VD_ID" -a android.intent.action.SHOW_TIMERS >/dev/null 2>&1 ||
  ashell am start --display "$VD_ID" -n com.sec.android.app.clockpackage/.ClockPackage >/dev/null 2>&1
sleep 3
place com.sec.android.app.clockpackage 760 80 1560 600
ashell am start --display "$VD_ID" -n com.sec.android.app.popupcalculator/.Calculator >/dev/null 2>&1; sleep 3
place com.sec.android.app.popupcalculator 1360 360 1850 1060
sleep 8
ashell dumpsys activity activities | grep -E '^ *\* Task\{' | grep -E 'settings|clockpackage|popupcalculator' |
  grep -o -E '#[0-9]+ type=[a-z]+ A=[^ ]+|mode=[a-z]+' | paste - - >"$OUT/tasks.txt" || true
stop_session
frame_at "$OUT/session.mkv" eof "$OUT/desktop.png"
mkdir -p "$DEST"
log "frame -> $OUT/desktop.png (check it, then copy to $DEST)"
