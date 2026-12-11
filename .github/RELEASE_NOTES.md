## Install (macOS, Apple Silicon)

Download **`Phonestra-<version>-mac-arm64.zip`** and **`install-macos.sh`** into the same folder,
or just leave both in `~/Downloads`, then run:

```bash
bash ~/Downloads/install-macos.sh
```

Run it with `bash`; don't double-click it (a downloaded `.sh` opened from Finder hits a
Gatekeeper prompt of its own).

The installer:
1. checks the download;
2. installs to `/Applications` (set `PHONESTRA_DEST` to change);
3. clears the quarantine flag;
4. **signs the app with a certificate created on your Mac** ("Phonestra Local Signing", in your
   login keychain). macOS then keeps Phonestra's permissions across updates;
5. checks for adb and opens the app.

Re-running it with a newer zip upgrades in place. The first time, macOS may ask whether
`codesign` may use the new key: choose **Always Allow**.

Phonestra needs **adb**: `brew install --cask android-platform-tools`.

On the phone (once):
- enable Developer options and **USB debugging**;
- turn **Auto Blocker** off;
- plug in the cable and allow this Mac.

`SHA256SUMS.txt` lists the checksums of the release files.

## Requirements

- A phone with DeX on One UI 8 or later. Tested on a Galaxy S24 Ultra, One UI 9 / Android 17.
- macOS 14 or later on Apple Silicon.

Pre-1.0 releases are previews; see the
[roadmap](https://github.com/tetractius/phonestra/blob/main/ROADMAP.md) for what each one does.
