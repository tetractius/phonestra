#!/usr/bin/env bash
# Phase 0 / step 2 (interactive): keyboard sdk vs uhid, mouse sdk vs uhid, inside DeX.
# scrcpy's shortcut modifier is moved to Right-Ctrl so Cmd/Alt/Ctrl combos reach DeX.
#
#   PRESET=1920x1200/200 phase0/20-input.sh
source "$(dirname "$0")/lib.sh"
require_scrcpy
require_device

OUT="$(out_dir 20-input)"
PRESET="${PRESET:-1920x1200/200}"
NOTES="$OUT/answers.txt"
echo "# $(date) preset=$PRESET transport=$PHONESTRA_TRANSPORT_ACTUAL" >>"$NOTES"

cat >&2 <<'EOF'

Each run opens DeX in a scrcpy window. In it, please:
  1. Open Samsung Notes (or Gmail compose) and type: Hello, città! @#[]{}|\~ €
     (accents/symbols reveal layout mismatches between the Mac and the phone)
  2. Try Ctrl+C / Ctrl+V, Ctrl+A, Alt+Tab (DeX app switcher), Ctrl+Z.
  3. Mouse: hover over taskbar icons, right-click the desktop, two-finger scroll a long page
     (smoothness? direction?), drag a window, resize a window from its edge.
  4. Notice: is an on-screen keyboard popping up? Do you see one cursor or two?
     Does the DeX cursor lag behind your finger?
  5. Windows: apps open maximized on this display (measured). Can you get a floating
     window with a title bar you can drag/resize/close? Try: right-click an app in the
     taskbar or app drawer, a window/restore button at the top of a maximized app,
     or Settings > Connected devices > DeX.
  (uhid mouse is relative: scrcpy captures the pointer; press Right-Ctrl to release.)
EOF

for kb in sdk uhid; do
  for mouse in sdk uhid; do
    tag="kb-${kb}_mouse-${mouse}"
    log "=== $tag"
    start_session "$OUT/$tag.log" --new-display="$PRESET" --video-codec=h265 \
      --keyboard="$kb" --mouse="$mouse" --no-audio --window-title="phonestra-p0 $tag" || { stop_session; continue; }
    sleep 3
    ashell dumpsys input >"$OUT/$tag.dumpsys-input.txt" 2>&1
    pause_for_user "[$tag] test typing, shortcuts and pointer in the window, then come back here"
    ask_user "[$tag] typing correct? (accents/symbols/@)" "$NOTES"
    ask_user "[$tag] shortcuts (Ctrl+C/V, Alt+Tab) OK?" "$NOTES"
    ask_user "[$tag] pointer feel (lag, double cursor, hover, right-click, scroll smoothness)" "$NOTES"
    ask_user "[$tag] on-screen keyboard appeared?" "$NOTES"
    [ "$tag" = kb-sdk_mouse-sdk ] && ask_user "floating windows possible? how (which click/menu)?" "$NOTES"
    stop_session
  done
done
log "answers -> $NOTES"
cat "$NOTES"
