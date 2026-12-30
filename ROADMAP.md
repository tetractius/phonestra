# Roadmap

Every phase ends with something that builds and runs, plus a test checklist. Decisions along the
way go to [DECISIONS.md](DECISIONS.md), measurements to [FINDINGS.md](FINDINGS.md).

| Phase | Scope | Done when | Release |
|---|---|---|---|
| **0 — Feasibility** ✅ | Scripts that probe presets, input, power, audio, clipboard and Wi-Fi with stock scrcpy | [FINDINGS.md](FINDINGS.md) written | – |
| **1 — Core + Mac video** ✅ | Rust core (device discovery, server launch, stream demux), `phonestra-cli`, Swift app showing the phone's desktop in an aspect-locked window; preset menu; CI release + installer (D-016) | 1920x1200 at 60 fps is smooth over USB; the CLI works on macOS and Linux; closing removes the phone's virtual display cleanly | v0.1.0 (view-only) |
| **2 — Input + text clipboard** ✅ | Keyboard (UHID, phone-side layout), mouse/trackpad with precise scrolling, all buttons, text copy-paste both ways | An email can be written on the phone's desktop using only the Mac keyboard and trackpad, at any window size | v0.2.0 (first usable) |
| **3 — Image clipboard** ✅ | Helper on the phone (shell user) + companion APK + pasteboard bridge; the app installs/updates the APK itself | A macOS screenshot pastes into an app on the phone, and an image copied there pastes into Preview, with no loops | v0.3.0 |
| **4 — Everyday use** ✅ | Plug-in detection, menu-bar icon, remembered window and preset, system-shortcut capture with an escape hotkey, phone screen off but awake, drag-and-drop files to the phone; **a visual ⌥Tab app switcher with app icons and names** (KDE/GNOME style), fed by the Phase 3 phone helper | | v0.4.0 |
| **4b — Wireless** ✅ | Wireless debugging (pair once, mDNS auto-connect), per-transport quality profiles, jitter buffer, reconnect without losing windows, USB ⇄ Wi-Fi switch | After pairing once, Phonestra gets the desktop in ≤ 5 s with the phone locked on the desk, and survives a short Wi-Fi drop | v0.5.0 |
| **4c — Self-contained** ✅ | adb downloaded from Google on first run when missing (D-024; never redistributed), **Phones on Wi-Fi** scanner: connect to a paired phone, pair a new one | A Mac without Homebrew gets to DeX from the app alone; a second phone on the Wi-Fi can be picked from a list | v0.6.0 |
| **4d — Sound** ✅ | The phone's sound on the computer (Opus, decoded by the OS), buffered per transport with automatic adjustment; on by default, with a menu switch (D-025) | Music and videos on the phone play on the Mac without dropouts, close enough to the picture | v0.7.0 |
| **4e — Wi-Fi without announcements** | For networks that don't pass the phone's mDNS: Wi-Fi through the cable (the port read from the phone), the last address, Connect by Address, and a warned port scan of the paired phone (D-026); no adb processes left after quitting | On such a network the phone works over Wi-Fi without `adb connect` by hand | v0.7.1 |
| **4f — Phone screen** | Device › Show Phone Screen: the phone's own screen (display 0) instead of a DeX desktop, for any Android phone; rotation, keyboard, mouse, clipboard, sound; H.264 there (D-027) | A non-Samsung phone (and the emulator) can be used from the Mac | v0.8.0 |
| **5 — Windows and Linux** | One Rust app for both (D-028, option A): GTK4, GStreamer decode (D3D11 on Windows, VA-API on Linux), input, clipboard, tray; Windows first. **5a ✓**: the core builds and passes its tests on Windows (CI), adb tied to Phonestra with a job object, adb downloads pinned for Windows and Linux. **5b ✓** (PR #5): the GTK app shell (`crates/phonestra-gtk`): window, GStreamer video, keyboard and mouse, developed on the Mac, tested on the S24 Ultra. **5c (in progress)**: Windows keys (scan codes, AltGr, the Windows key) and readers that always stop. Then: the Windows package, sound/clipboard/files, Wi-Fi and menus, Windows specifics (Windows-key capture, tray, packaging, Samsung USB driver), Linux specifics (udev rule) | Phase 1–4 tests pass on Windows 11 and Ubuntu 24.04 | |
| **6 — Packages** | `.dmg` with Developer ID signing and notarization, AppImage, adb as downloaded in 4c (D-024), third-party notices, one-command builds and CI for both platforms | The `.dmg` and AppImage install and connect on machines other than the developer's | |
| **7 — Stretch** | Seamless USB ⇄ Wi-Fi hand-over, per-app shortcut presets, file clipboard | | |

Ground rules: the scrcpy protocol is documented from the pinned source with file and line
references before any protocol code exists. The core stays portable: std only, except Microsoft's
`windows-sys` bindings in one Windows-only module (D-028). Every
bundled artefact is pinned in [`manifest.toml`](manifest.toml).
