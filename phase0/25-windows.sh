#!/usr/bin/env bash
# Phase 0 / step 2b (interactive): real DeX windows on One UI 9.
# Uses scrcpy-server 5.0.1 + upstream PR #7055 (phase0/spike/build-server-pr7055.sh) and turns
# Android's "Mirror built-in display" off for the duration (restored on exit).
# Two runs: --mouse=sdk (absolute, no pointer capture) and --mouse=uhid (real HID mouse; scrcpy
# captures the pointer, press Right-Ctrl to release it). Keyboard is uhid in both.
#
#   PRESET=1920x1200/200 phase0/25-windows.sh
source "$(dirname "$0")/lib.sh"
require_scrcpy
require_device

OUT="$(out_dir 25-windows)"
PRESET="${PRESET:-1920x1200/200}"
NOTES="$OUT/answers.txt"
SERVER="$TOOLS_DIR/scrcpy-server-$SCRCPY_VERSION-pr7055"
[ -f "$SERVER" ] || "$P0_DIR/spike/build-server-pr7055.sh"
export SCRCPY_SERVER_PATH="$SERVER"
echo "# $(date) preset=$PRESET server=pr7055 transport=$PHONESTRA_TRANSPORT_ACTUAL" >>"$NOTES"

orig_mirror="$(ashell settings get secure mirror_built_in_display | tr -d '\r')"
restore() { ashell settings put secure mirror_built_in_display "$orig_mirror" >/dev/null 2>&1 || true
            log "restored mirror_built_in_display=$orig_mirror"; }
trap restore EXIT
ashell settings put secure mirror_built_in_display 0

cat >&2 <<'EOF'

In each DeX window, please try:
  1. Open 2-3 apps from the taskbar / app drawer (Notes, My Files, Chrome).
     Do they open as windows with a title bar?
  2. Drag a window by its title bar; resize it from an edge/corner; minimize, maximize, close.
  3. Taskbar: do running apps show up? Recents (|||) and Alt+Tab: do they list your windows?
  4. Right-click on the desktop and on a taskbar icon.
  5. Readability of 200 dpi on this screen (too small / right / too big)?
Optional, keyboard layout (uhid keyboard uses the PHONE's layout setting):
  6. On the phone: Settings > General management > Physical keyboard > (scrcpy keyboard) >
     choose English (UK). Then type £ @ " # in Notes and tell me what comes out.
EOF

for mouse in sdk uhid; do
  tag="mouse-$mouse"
  log "=== $tag"
  wake_device
  start_session "$OUT/$tag.log" --new-display="$PRESET" --video-codec=h265 --keyboard=uhid \
    --mouse="$mouse" --no-audio --window-title="phonestra-p0 windows $tag" || { stop_session; continue; }
  pause_for_user "[$tag] try the list above in the DeX window, then come back here"
  ashell dumpsys activity activities | grep -E '^ *\* Task\{' | grep -o 'mode=[a-z]*' | sort | uniq -c >"$OUT/$tag.task-modes.txt" || true
  ask_user "[$tag] apps open as windows with title bars?" "$NOTES"
  ask_user "[$tag] drag / resize / minimize / maximize / close work?" "$NOTES"
  ask_user "[$tag] taskbar shows running apps? recents and Alt+Tab list windows?" "$NOTES"
  ask_user "[$tag] right-click desktop / taskbar icon?" "$NOTES"
  [ "$mouse" = sdk ] && ask_user "200 dpi readability (too small / right / too big)?" "$NOTES"
  [ "$mouse" = uhid ] && ask_user "UK layout set on phone? what do £ @ \" # type?" "$NOTES"
  stop_session
done
log "answers -> $NOTES"
cat "$NOTES"
