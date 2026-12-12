#!/usr/bin/env bash
# Capture the README screenshot: Phonestra's Mac window over Wi-Fi, with the ⌥Tab switcher open
# over three windows that show nothing personal (Settings > Display, Clock timers, Calculator).
# Uses the app's dev actions (PHONESTRA_DEV_ACTIONS) and a window capture, so the image is
# exactly what the app shows. Needs the phone plugged in, paired for Wi-Fi, and DeX's desktop
# shortcuts covered by the Settings window (they are the owner's).
#
#   scripts/readme-screenshot.sh [path/to/Phonestra.app]   # -> docs/screenshots/mac-window.png
# Always look at the result before committing it: the taskbar's notification icons are the
# phone owner's. Quit any other Phonestra first.
set -euo pipefail
REPO="$(cd "$(dirname "$0")/.." && pwd)"
APP="${1:-$REPO/build/Phonestra.app}"
OUT="$REPO/docs/screenshots/mac-window.png"
: "${ANDROID_SERIAL:=$(adb devices -l | awk '/ usb:/ {print $1; exit}')}"
export ANDROID_SERIAL
[ -n "$ANDROID_SERIAL" ] || { echo "Plug the phone in." >&2; exit 1; }
TMP="$(mktemp -d)"; trap 'rm -rf "$TMP"' EXIT

# The app's window id, for `screencapture -l`.
cat >"$TMP/winid.swift" <<'SWIFT'
import CoreGraphics
let list = (CGWindowListCopyWindowInfo([.optionOnScreenOnly, .excludeDesktopElements], kCGNullWindowID) as? [[String: Any]]) ?? []
if let w = list.first(where: { ($0[kCGWindowOwnerName as String] as? String) == "Phonestra" && ($0[kCGWindowLayer as String] as? Int) == 0 }) {
    print(w[kCGWindowNumber as String] as? Int ?? 0)
}
SWIFT
xcrun swiftc -O "$TMP/winid.swift" -o "$TMP/winid"

t0=$(date +%s)
at() { local now=$(( $(date +%s) - t0 )); if [ "$1" -gt "$now" ]; then sleep $(( $1 - now )); fi; }
vd() { adb shell dumpsys display | grep -o 'DisplayInfo{"scrcpy", displayId [0-9]*' | tail -1 | grep -o '[0-9]*$'; }
task_of() {  # task_of <display> <package>
  adb shell dumpsys activity activities | awk -v d="Display #$1 " -v pkg=":$2" '
    index($0, d) == 1 { on = 1; next }  /^Display #/ { on = 0 }
    on && /^ *\* Task\{/ && index($0, pkg) { sub(/.*#/, ""); sub(/ .*/, ""); print; exit }'
}
place() {  # place <display> <package> <l> <t> <r> <b>
  local id; id="$(task_of "$1" "$2")"
  if [ -n "$id" ]; then adb shell am task resize "$id" "$3" "$4" "$5" "$6" >/dev/null; else echo "no task for $2" >&2; fi
}

# Connects over USB at launch, then switches to Wi-Fi; holds ⌥ and presses Tab for the switcher.
PHONESTRA_DEV_ACTIONS="5:switchToWifi,33:optionDown,33.5:tab,38:escape,38.5:optionUp,42:disconnect,46:quit" \
  "$APP/Contents/MacOS/Phonestra" >/dev/null 2>&1 &
at 16; D="$(vd)"; [ -n "$D" ] || { echo "No Phonestra display on the phone." >&2; exit 1; }
adb shell am start --display "$D" -a android.settings.DISPLAY_SETTINGS >/dev/null
at 19; adb shell am start --display "$D" -a android.intent.action.SHOW_TIMERS >/dev/null 2>&1 ||
  adb shell am start --display "$D" -n com.sec.android.app.clockpackage/.ClockPackage >/dev/null
at 22; adb shell am start --display "$D" -n com.sec.android.app.popupcalculator/.Calculator >/dev/null
at 25
# Settings narrow enough (< 600 dp) for a single pane: the two-pane layout shows the account name.
place "$D" com.android.settings 70 60 690 1010
place "$D" com.sec.android.app.clockpackage 760 80 1560 600
place "$D" com.sec.android.app.popupcalculator 1360 360 1850 1060
at 35; screencapture -x -o -l"$("$TMP/winid")" "$OUT"
wait
echo "Saved $OUT: look at it before committing."
