## About Phonestra

**Phonestra shows your Galaxy phone's DeX desktop in a normal window on your Mac**, over USB or Wi-Fi, with sound, keyboard, trackpad and copy-paste. It's free and open source (MIT).

This is a **preview**, tested only on a Galaxy S24 Ultra. If you try another phone, please [open an issue](https://github.com/tetractius/phonestra/issues) and say how it went.

![Phonestra's window on a Mac, showing a DeX desktop with Settings, Clock and Calculator open](https://raw.githubusercontent.com/tetractius/phonestra/main/docs/screenshots/mac-window.png)

## What you need

- A phone with DeX on **One UI 8 or later**.
- A Mac with **Apple Silicon** and **macOS 14 or later**.
- adb, Android's debugging tool. If your Mac doesn't have it, Phonestra offers to download it from Google on first launch.

## Install

**On the phone, once:**

1. Turn off **Auto Blocker** (Settings > Security and privacy > Auto Blocker). It blocks commands over the USB cable, which Phonestra relies on. It is a security feature, so turn it back on if you stop using Phonestra.
2. Enable Developer options: in Settings > About phone > Software information, tap **Build number** 7 times.
3. Turn on **USB debugging** in Settings > Developer options.

**On the Mac:**

1. Download `Phonestra-<version>-mac-arm64.zip` and `install-macos.sh` from the list below into your Downloads folder.
2. In Terminal, run:
   ```bash
   bash ~/Downloads/install-macos.sh
   ```
   Don't double-click the script: macOS will block it.
3. Plug in the phone and allow USB debugging for this Mac.

To update, run the installer again with the newer zip.

**What the installer does:** Phonestra isn't notarized by Apple yet, so macOS would block it on first open. The script checks the download, copies the app to `/Applications` (set `PHONESTRA_DEST` to change that), clears the download quarantine flag and signs the app with a certificate created on your Mac, so its permissions survive updates. macOS may ask whether `codesign` can use the new key: choose **Always Allow**. You can [read the script](https://github.com/tetractius/phonestra/blob/main/scripts/install-macos.sh) first, or [build from source](https://github.com/tetractius/phonestra#build-from-source). `SHA256SUMS.txt` has the checksums.

Earlier versions and what comes next: [roadmap](https://github.com/tetractius/phonestra/blob/main/ROADMAP.md). Phonestra is not affiliated with Samsung or Google.
