#!/usr/bin/env bash
# Phase 0 / step 5: run this ON THE LINUX MACHINE (x86_64), from a clone of the repo.
# Reports the desktop stack and hardware decode capabilities, then checks that the
# stock pinned scrcpy shows DeX there too (with and without its VA-API decoder).
# Paste the final report (phase0/out/50-linux/report.txt) back to me.
#
#   phase0/50-linux-check.sh            # full
#   phase0/50-linux-check.sh --no-device
source "$(dirname "$0")/lib.sh"
[ "$(uname -s)" = Linux ] || die "run this on the Linux machine"

OUT="$(out_dir 50-linux)"
R="$OUT/report.txt"
: >"$R"
sec() { printf '\n== %s\n' "$*" >>"$R"; }
run() { { echo "\$ $*"; "$@" 2>&1 | head -"${LINES_MAX:-40}"; } >>"$R" 2>&1 || true; }
has() { command -v "$1" >/dev/null 2>&1; }

sec "system"
run cat /etc/os-release
run uname -r
run ldd --version
echo "XDG_SESSION_TYPE=${XDG_SESSION_TYPE:-} XDG_CURRENT_DESKTOP=${XDG_CURRENT_DESKTOP:-} WAYLAND_DISPLAY=${WAYLAND_DISPLAY:-} DISPLAY=${DISPLAY:-}" >>"$R"

sec "GPU"
if has lspci; then run sh -c "lspci -nnk | grep -A3 -E 'VGA|3D|Display'"; fi
run sh -c 'ls -l /dev/dri/'
if has glxinfo; then run sh -c "glxinfo -B | grep -E 'renderer|version'"; fi

sec "VA-API (vainfo: look for VAProfileH264*/VAProfileHEVCMain*/VAProfileAV1 with VAEntrypointVLD)"
if has vainfo; then LINES_MAX=80 run vainfo; else echo "vainfo missing (Debian/Ubuntu: vainfo; Fedora: libva-utils)" >>"$R"; fi

sec "GStreamer elements"
if has gst-inspect-1.0; then
  run gst-inspect-1.0 --version
  for e in vah264dec vah265dec vaav1dec vaapih264dec vaapih265dec nvh264dec nvh265dec \
           v4l2slh264dec avdec_h264 avdec_h265 gtk4paintablesink glsinkbin waylandsink h264parse h265parse; do
    if gst-inspect-1.0 "$e" >/dev/null 2>&1; then echo "  $e: yes" >>"$R"; else echo "  $e: no" >>"$R"; fi
  done
else echo "gst-inspect-1.0 missing" >>"$R"; fi

sec "libraries"
if has pkg-config; then
  for m in gtk4 libadwaita-1 gstreamer-1.0 gstreamer-video-1.0 libva libavcodec; do
    printf '  %-20s %s\n' "$m" "$(pkg-config --modversion "$m" 2>/dev/null || echo '-')" >>"$R"
  done
fi
has flatpak && run sh -c "flatpak --version; flatpak list --runtime --columns=application,branch | grep -i -E 'gnome|freedesktop' | head"

sec "adb / USB access"
run "$ADB" version
run "$ADB" devices -l
run sh -c 'ls /etc/udev/rules.d/ /usr/lib/udev/rules.d/ 2>/dev/null | grep -i -E "android|adb|51-|70-" '
run sh -c 'id; getent group plugdev adbusers'
if has avahi-daemon || has avahi-browse; then run sh -c 'systemctl is-active avahi-daemon; avahi-browse -tr _adb-tls-connect._tcp 2>/dev/null | head'; fi
run "$ADB" mdns check

cat "$R"
[ "${1:-}" = "--no-device" ] && exit 0

# --- stock scrcpy on Linux ------------------------------------------------------------
"$P0_DIR/00-setup.sh" --no-device >/dev/null
require_device
PRESET="${PRESET:-1920x1080/160}"
for hw in auto vaapi disabled; do
  tag="scrcpy-hwdec-$hw"
  log "=== $tag (20 s, watch the window: is it the DeX desktop?)"
  "$SCRCPY" --new-display="$PRESET" --video-codec=h265 --max-fps=120 --print-fps --no-audio \
    --hwdec="$hw" --shortcut-mod=rctrl --time-limit=20 --window-title="phonestra-p0 $tag" \
    >"$OUT/$tag.log" 2>&1 || true
  {
    sec "$tag"
    grep -i -E 'hwdec|hardware|vaapi|decoder|error|warn|New display' "$OUT/$tag.log" | head -12
    fps_summary "$OUT/$tag.log"
  } >>"$R"
done
ask_user "Did the window show the DeX desktop (taskbar + windows)?" "$R"
ask_user "Linux distro / desktop / Wayland or X11 / GPU, in your words (for FINDINGS.md)" "$R"
log "report -> $R  (paste it back)"
