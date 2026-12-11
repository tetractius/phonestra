#!/usr/bin/env bash
# Phase 0 / step 4: image clipboard spike.
#  (1) scrcpy clipboard is text-only: proven from source (see FINDINGS.md); nothing to run.
#  (2) phone -> computer: a shell-user process (app_process + scrcpy's FakeContext) watches
#      the clipboard; for each image clip we try `content read --uri` as shell.
#  (3) computer -> phone: the spike APK's provider receives a PNG via `content write`,
#      sets it as the primary clip; you paste it into Samsung Keyboard / Gmail / Notes.
source "$(dirname "$0")/lib.sh"
require_scrcpy
require_device
ensure_spike_apk

OUT="$(out_dir 40-clipboard)"
PRESET="${PRESET:-1920x1200/200}"
NOTES="$OUT/answers.txt"
DEV_DIR=/data/local/tmp/phonestra
echo "# $(date) transport=$PHONESTRA_TRANSPORT_ACTUAL" >>"$NOTES"

[ -f "$P0_DIR/spike/build/clipdump.jar" ] || "$P0_DIR/spike/build.sh" >&2
ashell mkdir -p "$DEV_DIR"
adb_ push -q "$SCRCPY_DIR/scrcpy-server" "$DEV_DIR/scrcpy-server.jar" >/dev/null
adb_ push -q "$P0_DIR/spike/build/clipdump.jar" "$DEV_DIR/clipdump.jar" >/dev/null
CP="CLASSPATH=$DEV_DIR/scrcpy-server.jar:$DEV_DIR/clipdump.jar"
clipdump() { ashell "$CP app_process / phonestra.spike.ClipDump $*"; }

# DeX session so copies happen in DeX, as in real use
start_session "$OUT/session.log" --new-display="$PRESET" --video-codec=h265 --no-audio \
  --window-title="phonestra-p0 clipboard" || die "no session"
trap 'stop_session; kill "$WATCH_PID" 2>/dev/null || true' EXIT

# --- (2) phone -> computer ------------------------------------------------------------
log "starting clipboard watcher (shell user)"
"$ADB" shell "$CP app_process / phonestra.spike.ClipDump watch" >"$OUT/watch.log" 2>&1 &
WATCH_PID=$!
sleep 2
head -3 "$OUT/watch.log" >&2

fetch_new_uris() { # <label>
  local n=0
  grep '^URI ' "$OUT/watch.log" | sed 's/^URI //' | tr -d '\r' | sort -u | while read -r uri; do
    [ -f "$OUT/fetched.list" ] && grep -qxF "$uri" "$OUT/fetched.list" && continue
    echo "$uri" >>"$OUT/fetched.list"
    n=$((n + 1))
    local f="$OUT/$1-$n.bin"
    if adb_ exec-out content read --uri "$uri" >"$f" 2>"$f.err" && [ -s "$f" ]; then
      echo "$1: READ OK $uri -> $(wc -c <"$f" | tr -d ' ') bytes, $(file -b "$f" | cut -c1-60), sha256 $(sha256_of "$f" | cut -c1-16)" | tee -a "$NOTES"
    else
      echo "$1: READ FAILED $uri: $(head -c 300 "$f" "$f.err" 2>/dev/null | tr '\n' ' ')" | tee -a "$NOTES"
    fi
  done
}

for what in "gallery: open an image in Gallery (in the DeX window) and use Copy (share sheet / menu / right-click)" \
            "chrome: in Chrome, right-click / long-press an image on a web page and choose 'Copy image'" \
            "screenshot: take a DeX screenshot if your setup copies it to the clipboard (skip otherwise)"; do
  label="${what%%:*}"
  pause_for_user "$what"
  sleep 1
  grep -E '^(CLIP|ITEM|ERROR)' "$OUT/watch.log" | tail -4 | sed "s/^/$label watcher: /" | tee -a "$NOTES"
  fetch_new_uris "$label"
done
ashell dumpsys clipboard >"$OUT/dumpsys-clipboard.txt" 2>&1 || true

# --- (3) computer -> phone ------------------------------------------------------------
log "generating a test PNG and setting it as the phone's clipboard via the spike APK"
ffmpeg -y -loglevel error -f lavfi -i "testsrc2=size=800x450" -frames:v 1 "$OUT/test.png"
adb_ push -q "$OUT/test.png" "$DEV_DIR/test.png" >/dev/null
ashell "content write --uri content://$SPIKE_PKG.clip/clip.png < $DEV_DIR/test.png" 2>&1 | tee -a "$NOTES"
ashell content call --uri "content://$SPIKE_PKG.clip" --method setClip --arg clip.png 2>&1 | tee -a "$NOTES"
sleep 1
echo "after setClip, watcher saw:" | tee -a "$NOTES"
grep -E '^(CLIP|ITEM)' "$OUT/watch.log" | tail -2 | tee -a "$NOTES"
echo "echo detection by authority possible: $(grep -c "content://$SPIKE_PKG.clip" "$OUT/watch.log") watcher lines name our provider" | tee -a "$NOTES"

for app in "Samsung Keyboard clipboard panel (tap a text field, open the keyboard clipboard)" \
           "Gmail compose body (right-click / long-press > Paste)" \
           "Samsung Notes (Ctrl+V or long-press > Paste)"; do
  pause_for_user "Paste the test image (colour bars) into: $app"
  ask_user "pasted into $app? (yes/no/what happened)" "$NOTES"
done

kill "$WATCH_PID" 2>/dev/null || true
log "notes -> $NOTES"
