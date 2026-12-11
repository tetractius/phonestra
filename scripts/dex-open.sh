#!/usr/bin/env bash
# Open something on the phone's DeX desktop while Phonestra is connected. Useful until Phase 2
# brings keyboard and mouse: Phase 1 is view-only.
#
#   scripts/dex-open.sh https://www.testufo.com      # a URL (motion test: judge smoothness)
#   scripts/dex-open.sh com.android.settings/.Settings  # an activity (package/class)
#
# Finds Phonestra's virtual display ("scrcpy" in dumpsys display) and starts the intent on it.
set -euo pipefail
ADB="${ADB:-adb}"
target="${1:?usage: $0 <url | package/activity>}"
id="$("$ADB" shell dumpsys display | grep -o 'DisplayInfo{"scrcpy", displayId [0-9]*' | tail -1 | grep -o '[0-9]*$' || true)"
[ -n "$id" ] || { echo "No Phonestra display on the phone: connect first." >&2; exit 1; }
case "$target" in
  *://*) "$ADB" shell am start --display "$id" -a android.intent.action.VIEW -d "$target" >/dev/null ;;
  */*)   "$ADB" shell am start --display "$id" -n "$target" >/dev/null ;;
  *)     echo "Give a URL or package/activity." >&2; exit 1 ;;
esac
echo "Opened on display $id: $target"
