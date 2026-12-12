# Phase 1 test checklist: Core + Mac video

Phase 1 is done when DeX at 1920x1200@60 over USB is smooth on the Mac, `phonestra-cli` works on
macOS and Linux, and closing removes the phone's virtual display cleanly (ROADMAP).

## Before you start
- Phone: USB debugging on, Auto Blocker off, cable plugged in, "Always allow from this computer" accepted.
- adb installed (`brew install --cask android-platform-tools`).

## A. Install like a user would (release path, D-016)
1. Download `Phonestra-<version>-mac-arm64.zip` and `install-macos.sh` from the GitHub release.
2. `bash ~/Downloads/install-macos.sh`. If macOS asks whether `codesign` may use the key, choose **Always Allow**.
3. Expected: the installer reports "Signed" and "Found …adb", and Phonestra opens.
4. Check: `codesign -dvv /Applications/Phonestra.app 2>&1 | grep Authority` shows `Phonestra Local Signing`.

## B. Use
| # | Do | Expected |
|---|---|---|
| 1 | Open Phonestra (it connects by itself; otherwise Device ▸ Connect, ⌃⌘K (⌘K in 0.1)) | Within ~3 s the window shows the DeX desktop; the title shows your phone's model, 1920×1200 and the fps |
| 2 | Phase 1 has no Mac input yet, so open things from Terminal: `scripts/dex-open.sh https://www.testufo.com` (a motion test), then `scripts/dex-open.sh com.android.settings/.Settings` | Both open as windows in DeX; the UFOs move smoothly; the subtitle shows ~60 fps or more |
| 3 | Resize the window | The aspect ratio stays locked; the picture is never stretched |
| 4 | View ▸ Actual Size (⌃⌘0; ⌘0 in 0.1), then View ▸ Fit to Screen (⌃⌘9) | Actual Size: 1 phone pixel = 1 screen pixel (960×600 points on a Retina screen). Fit: the largest window that fits |
| 5 | Preset ▸ 1920×1080 (⌃⌘2), then back to 1920×1200 (⌃⌘1) | Within ~1 s the picture changes size without reconnecting: full desktop and taskbar, no black band; open DeX windows stay |
| 6 | Close the window | It disconnects within ~2 s |
| 7 | After closing: `adb shell dumpsys display \| grep -c 'virtual:com.android.shell,2000,scrcpy'` | `0` |
| 8 | After closing: `adb shell settings get secure mirror_built_in_display` | Your original value (normally `1`) |
| 9 | Pull the USB cable while connected | The window says the phone disconnected; no crash |
| 10 | Quit with the window open (⌘Q) | Same clean teardown as 6–8 |

## C. Command line (developers)
```bash
cargo run -p phonestra-cli -- devices
cargo run -p phonestra-cli -- stream --seconds 10 --out build/p1/stream.h265
ffprobe -v error -show_entries stream=codec_name,width,height -of compact build/p1/stream.h265
scripts/test-linux.sh --device   # Linux build + CLI against the Mac's adb server (needs `colima start`)
```

## If you see "Complete action using … Just once / Always" on the desktop
On a phone with a Work profile, Android sometimes asks which app is the desktop's home. Choose
**One UI Home → Always** once (with the mouse from 0.2 on; or tap it with
`adb shell input -d <display id> tap X Y`). It doesn't come back.

## Known limits in Phase 1
- No keyboard, mouse or clipboard from the Mac yet (Phase 2): use the phone itself to open apps.
- Image clipboard: Phase 3. Menu bar icon, plug-in detection and system shortcuts: Phase 4. Wi-Fi: Phase 4b.
