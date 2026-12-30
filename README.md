# Phonestra

<img src="assets/icon/phonestra-1024.png" width="128" align="right" alt="Phonestra icon: a phone seen through a window">

A native desktop window onto your phone's desktop. Plug the phone in, click, and its desktop
appears in a normal window on your Mac (Linux later). Your keyboard, mouse or trackpad and
clipboard (text and images) drive it. Works with Samsung DeX, and shows any Android phone's own
screen too.

*Phonestra* = phone + *finestra*, Italian for "window".

> **Status: preview (0.8).** The Mac app shows the phone's DeX desktop live (up to 120 fps over
> USB), or the phone's own screen, plays its sound, switches presets without losing windows, takes your Mac keyboard and
> trackpad, shares the clipboard both ways (text and images), connects when you plug the phone
> in, lives in the menu bar, and works over Wi-Fi too. It needs nothing else installed: it can fetch adb
> from Google itself. Windows and Linux come next, as one app ([roadmap](ROADMAP.md)).
> Measurements are in [FINDINGS.md](FINDINGS.md), design choices in [DECISIONS.md](DECISIONS.md).

![Phonestra's Mac window, connected over Wi-Fi, showing the phone's DeX desktop with Settings, Clock and Calculator windows and the ⌥Tab switcher open over them](docs/screenshots/mac-window.png)

*Phonestra on a Mac, connected over Wi-Fi: the phone's DeX desktop at 1920x1200 with three
windows, and ⌥Tab's switcher showing their app icons. Captured with
[`scripts/readme-screenshot.sh`](scripts/readme-screenshot.sh).*

## How it works

The desktop runs **on the phone**. On One UI 8 and later, DeX runs on Android's desktop mode
and can use any virtual display. Phonestra asks the phone for one at a fixed size (default
1920x1200) and shows it in a window. Nothing is installed on the computer apart from the app:
no drivers, no kernel extensions, no virtual display on the Mac.

- **Phone side**: [scrcpy](https://github.com/Genymobile/scrcpy)'s server (Apache-2.0), pushed
  and started over adb. The server is version 5.0.1 plus one small upstream fix that lets DeX
  open real windows on Android 17. That fix is
  [PR #7055](https://github.com/Genymobile/scrcpy/pull/7055), merged but not yet released; see
  [D-013](DECISIONS.md). On Android 16 Phonestra switches its display to windowed mode itself
  ([D-029](DECISIONS.md)).
- **Computer side**: a Rust core that speaks scrcpy's protocol directly (not a wrapper around
  the `scrcpy` command), and a Swift app. The Swift app decodes video with VideoToolbox and
  sends keyboard and mouse input. A GTK4 app for Linux comes later.
- **Image clipboard**: scrcpy's clipboard is text-only, so images go through a small side
  channel (Phase 3).

## What works today (Galaxy S24 Ultra, Android 17 / One UI 9)

- **In the app (0.1)**:
  - DeX in a Mac window, aspect-locked, with Fit and Actual Size (1:1 pixels).
  - Keyboard (characters follow your Mac's input source, e.g. U.S. or British), mouse/trackpad
    with scrolling, and text copy-paste both ways (0.2).
  - Images on the clipboard both ways (0.3): Mac screenshots paste into phone apps, and phone
    images paste on the Mac, with location data removed by default. A tiny companion app is
    installed on the phone automatically.
  - Everyday use (0.4):
    - connects when you plug the phone in, and has a menu-bar icon;
    - ⌥Tab (and ⌘Tab) switches phone apps with a panel of their icons, and ⌘Space opens the
      phone's app drawer (⌘Tab and ⌘Space need the Accessibility permission; ⌃⌥⌘Esc gives them
      back to the Mac);
    - the phone's screen is off while connected;
    - files dropped on the window go to the phone's Download folder.
  - Wi-Fi (0.5), through Android's Wireless debugging (encrypted):
    - pair once with a QR code (Device › Pair Phone over Wi-Fi…), then Phonestra connects
      by itself whenever the phone is on the same Wi-Fi;
    - a Wi-Fi drop reconnects for up to 2 minutes and brings your windows back;
    - Switch to USB / Switch to Wi-Fi keep your windows, and so does unplugging the cable;
    - 4K becomes 1920x1200 on Wi-Fi; Quality › Wi-Fi Bit Rate offers 4 to 16 Mbit/s;
    - on a Wi-Fi network that doesn't pass the phone's announcements (some routers and mesh
      systems), 0.7.1 still gets there: while plugged in it sets up Wi-Fi through the cable,
      it tries the phone's last address, and Device › Connect by Address… takes the "IP address
      & Port" the phone shows. It can also scan the paired phone's address for the port, only
      after warning you that office networks may flag a port scan.
  - Self-contained (0.6):
    - no Homebrew needed: when the Mac has no adb, Phonestra offers to download it from Google
      (see Requirements);
    - Device › Phones on Wi-Fi… lists the phones on your network with Wireless debugging on.
      A paired phone connects with one click (from USB too, keeping your windows); another
      phone pairs first, with the code or QR code shown on it. Devices with an open,
      unencrypted adb port are never listed.
  - Sound (0.7): the phone's sound plays on the Mac (its own speaker is silent meanwhile), about
    50 ms after the picture over USB and in step over Wi-Fi. Device › Play Phone Sound on This
    Mac turns it off.
  - The phone's own screen (0.8): Device › Show Phone Screen shows the phone as it is, in a tall
    window that turns sideways when the phone does, instead of a DeX desktop. It works with any
    Android phone, not only Samsungs with DeX. Keyboard, mouse, clipboard, sound, files and
    Wi-Fi work as on DeX; ⌥Tab goes to the phone's own recent apps. Presets and the DeX window
    switcher don't apply. Device › Show DeX Desktop goes back (it reconnects in a second or two).
  - Presets 1920x1200, 1920x1080, 1280x720 and 3840x2160, switched live without losing open
    windows.
  - Connects in about a second.
  - Clean disconnect: the phone's display and settings are restored, even after a crash.

Details, limits and open questions: [FINDINGS.md](FINDINGS.md).

## Requirements

- A phone with DeX on One UI 8 or later, with USB debugging enabled. Tested on a Galaxy S24 Ultra
  (One UI 9, Android 17) and a Galaxy S21 FE (One UI 8, Android 16). For the phone's own screen
  (0.8), any Android phone with USB debugging; sound and Wireless debugging need Android 11 or
  later. Tested so far on the S21 FE and the Android 16 emulator.
- Samsung's **Auto Blocker** turned off on the phone (Settings > Security and privacy > Auto
  Blocker): it blocks commands over the USB cable, which Phonestra relies on. It is a security
  feature, so turn it back on if you stop using Phonestra.
- A Mac with Apple Silicon and macOS 14 or later.
- adb, Android's debugging tool. If the Mac doesn't have it, Phonestra offers to download it
  from Google on first launch (Platform-Tools 37.0.3, 17 MB, checked against a fixed checksum;
  only adb is kept). Phonestra doesn't redistribute it: Google's terms apply, and you accept
  them there. An adb you already have (Homebrew, Android Studio) is used as is.

## Install

Download `Phonestra-<version>-mac-arm64.zip` and `install-macos.sh` from the
[releases page](https://github.com/tetractius/phonestra/releases), then run
`bash ~/Downloads/install-macos.sh`. The script:

1. installs the app to `/Applications`;
2. clears the download quarantine;
3. signs the app with a certificate created on your Mac, so macOS keeps its permissions
   across updates ([D-016](DECISIONS.md));
4. opens it.

A `.dmg` with Developer ID signing and a Linux AppImage come later (Phase 6).

## Repository layout

| Path | What |
|---|---|
| `crates/phonestra-core` | The portable core (Rust, std only): devices, server launch, stream demux, sessions |
| `crates/phonestra-cli` | Headless client for tests: `devices`, `stream --out file.h265 --switch …` |
| `crates/phonestra-ffi` | Swift bindings of the core (UniFFI) |
| `crates/phonestra-gtk` | The Windows and Linux app in progress (GTK 4 + GStreamer, [D-028](DECISIONS.md)); the Mac keeps its Swift app |
| `apps/macos` | The Mac app (Swift package) and `build-app.sh`, which assembles `Phonestra.app` |
| [`PROTOCOL.md`](PROTOCOL.md) | The scrcpy 5.0.1 protocol as Phonestra uses it, with source references |
| `docs/checklists/` | The test checklist for each phase |
| `phase0/` | Feasibility scripts that produced FINDINGS.md ([how to run](phase0/README.md)) |
| `phase0/spike/` | Throwaway Android spike (clipboard probe, test animation) |
| `android/` | The phone helper (`app_process` jar) and the companion clipboard APK: sources, `build.sh`, committed builds. `tone/`: a test tool that plays generated beeps (`scripts/sound-tone.sh`; not shipped) |
| `third_party/scrcpy/` | The scrcpy-server Phonestra ships: patch, build script, built binary, licence |
| `assets/icon/` | App icon source (SVG) and generated `.icns` |
| `scripts/` | `install-macos.sh` (the installer), `build-ffi.sh`, `test-linux.sh` (Linux build in a container), `dex-open.sh`, `readme-screenshot.sh` |
| `manifest.toml` | Pinned versions and checksums of every third-party artefact |

## Build from source

```bash
apps/macos/build-app.sh --release --zip   # Rust core + Swift app → build/Phonestra.app and a zip
cargo test --workspace --exclude phonestra-gtk   # core, CLI, bindings
cargo run -p phonestra-cli -- devices     # needs adb and a phone with USB debugging
cargo run -p phonestra-gtk                # the Windows/Linux app, in progress (needs GTK 4 and GStreamer)
```
Needs Rust (stable), Xcode, and adb. The GTK app also needs GTK 4.12+ and GStreamer with its
base, good and bad plugins and the GTK 4 plugin (`brew install gtk4 gstreamer` on a Mac).

## Licence

Phonestra is MIT-licensed ([LICENSE](LICENSE)).

scrcpy-server is © Genymobile and Romain Vimont, under the Apache License 2.0. Phonestra
builds it from the `v5.0.1` tag with the change in
[`third_party/scrcpy/scrcpy-5.0.1-pr7055.patch`](third_party/scrcpy/scrcpy-5.0.1-pr7055.patch) applied;
the built server is committed there too, with its licence.

Phonestra is not affiliated with Samsung or Google. Samsung, Galaxy and DeX are trademarks of
Samsung Electronics Co., Ltd.; Android is a trademark of Google LLC.
