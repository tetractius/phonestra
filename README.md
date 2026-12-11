# Phonestra

<img src="assets/icon/phonestra-1024.png" width="128" align="right" alt="Phonestra icon: a phone seen through a window">

A native desktop window onto your phone's desktop. Plug the phone in, click, and its desktop
appears in a normal window on your Mac (Linux later). Your keyboard, mouse or trackpad and
clipboard (text and images) drive it. Works with Samsung DeX.

*Phonestra* = phone + *finestra*, Italian for "window".

> **Status: pre-alpha — nothing to download yet.** The feasibility phase is done
> ([findings](FINDINGS.md)); the first release comes at the end of Phase 1
> ([roadmap](ROADMAP.md)). Design choices are logged in [DECISIONS.md](DECISIONS.md).

![The phone's DeX desktop at 1920x1200 / 200 dpi with three overlapping windows: Settings, Clock and Calculator](docs/screenshots/desktop.png)

*The phone's desktop as Phonestra receives it: DeX at 1920x1200, 200 dpi, with three freeform
windows. This is a frame of the video stream. It was captured with the Phase 0 setup
([`scripts/readme-screenshot.sh`](scripts/readme-screenshot.sh)), since the app itself doesn't
exist yet.*

## How it works

The desktop runs **on the phone**. On One UI 8 and later, DeX runs on Android's desktop mode
and can use any virtual display. Phonestra asks the phone for one at a fixed size (default
1920x1200) and shows it in a window. Nothing is installed on the computer apart from the app:
no drivers, no kernel extensions, no virtual display on the Mac.

- **Phone side**: [scrcpy](https://github.com/Genymobile/scrcpy)'s server (Apache-2.0), pushed
  and started over adb. The server is version 5.0.1 plus one small upstream fix that lets DeX
  open real windows on Android 17. That fix is
  [PR #7055](https://github.com/Genymobile/scrcpy/pull/7055), merged but not yet released; see
  [D-013](DECISIONS.md).
- **Computer side**: a Rust core that speaks scrcpy's protocol directly (not a wrapper around
  the `scrcpy` command), and a Swift app. The Swift app decodes video with VideoToolbox and
  sends keyboard and mouse input. A GTK4 app for Linux comes later.
- **Image clipboard**: scrcpy's clipboard is text-only, so images go through a small side
  channel (Phase 3).

## What Phase 0 showed (on a Galaxy S24 Ultra, Android 17 / One UI 9)

These are measurements with test scripts; the app does not exist yet.

- DeX with real, overlapping windows (title bars, drag, resize) at 1920x1200, 200 dpi.
- Switching resolution or density live, without closing the open windows.
- 60 fps at rest, up to 120 fps while in use, over USB and over Wi-Fi (Wireless debugging).
- Keyboard and mouse control; audio; reading image clips from the phone's clipboard.
- The phone can stay awake with its own screen off, also on battery.

Details, limits and open questions: [FINDINGS.md](FINDINGS.md).

## Requirements (planned)

- A phone with DeX on One UI 8 or later, with USB debugging enabled. Only a Galaxy S24 Ultra on
  One UI 9 has been tested.
- A Mac with Apple Silicon.
- adb: 0.x releases don't bundle it (`brew install --cask android-platform-tools`).

## Install

Not available yet. From the first release, each GitHub release will carry a zip and
`install-macos.sh`. The script:

1. installs the app to `/Applications`;
2. clears the download quarantine;
3. signs the app with a certificate created on your Mac, so macOS keeps its permissions
   across updates ([D-016](DECISIONS.md));
4. opens it.

A `.dmg` with Developer ID signing and a Linux AppImage come later (Phase 6).

## Repository layout

| Path | What |
|---|---|
| `phase0/` | Feasibility scripts that produced FINDINGS.md ([how to run](phase0/README.md)) |
| `phase0/spike/` | Throwaway Android spike: a clipboard probe and the build of the patched scrcpy-server |
| `assets/icon/` | App icon source (SVG) and generated `.icns` |
| `scripts/` | Repo tooling (README screenshot; later the installer and release scripts) |
| `manifest.toml` | Pinned versions and checksums of every third-party artefact |

## Licence

Phonestra is MIT-licensed ([LICENSE](LICENSE)).

scrcpy-server is © Genymobile and Romain Vimont, under the Apache License 2.0. Phonestra
builds it from the `v5.0.1` tag with the change in
[`phase0/spike/scrcpy-5.0.1-pr7055.patch`](phase0/spike/scrcpy-5.0.1-pr7055.patch) applied.

Phonestra is not affiliated with Samsung or Google. Samsung, Galaxy and DeX are trademarks of
Samsung Electronics Co., Ltd.; Android is a trademark of Google LLC.
