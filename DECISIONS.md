# Phonestra — decision log

Newest last. Status: **Decided**, **Proposed** (needs your OK), **Open** (needs input), **TODO**.

## D-001 Pin scrcpy v5.0.1 — Decided (2026-12-11)
- Latest release (2026-10-08), tag `v5.0.1`, commit `a60891aea193d92e7e5c3942700eca63f9d19a5f`.
  `SHA256SUMS.txt` GPG-verified against rom1v's key `4569 58E8 5A18 5DD5 C2D1 E4E8 0C82 2B29 8461 FA03`
  (fingerprint from `doc/verify-release.md`). Checksums live in `manifest.toml`.
- Why it matters: 4.0 changed the wire protocol (session metadata on the video stream #6159, flex
  display / client-driven resize #6772). Anything known about the 2.x/3.x protocol is stale;
  PROTOCOL.md will be written only from the `v5.0.1` source checked out in `.ref/` (gitignored).

## D-002 Phase 0 tooling: official release tarball, one adb — Decided
- scrcpy for the spike comes from the official release tarball unpacked into `.tools/` (gitignored),
  not Homebrew: it is exactly the pinned server, and it never touches system paths.
- Three adb builds exist on the Mac: Homebrew 37.0.3, scrcpy-bundled 37.0.1, SDK 35.0.2. Mixing
  them makes each kill the other's adb server. Phase 0 scripts export one `$ADB` (Homebrew's;
  scrcpy honours `$ADB`). The product's resource locator will do the same with the bundled adb.

## D-003 Phase 0 spike built with raw SDK tools — Decided
- `phase0/spike/build.sh` uses javac/d8/aapt2/zipalign/apksigner directly (no Gradle/AGP
  download for throwaway code). Package `phonestra.spike` is deliberately not the product id.
- The shell-user clipboard dumper reuses scrcpy-server's `FakeContext`/`Workarounds` at runtime
  (server jar on the CLASSPATH) instead of copying them. The product helper jar (Phase 3) will
  carry its own minimal copy with Apache-2.0 attribution, built with Gradle as planned.

## D-004 Name check — Decided
"phonestra" is free: no GitHub repo or user/org, no crates.io crate (`phonestra`, `-core`, `-cli`,
`-gtk` all 404), no Homebrew formula or cask (2026-12-11). Near-misses only (`phonestrap`,
`phonestrations`).

## D-005 Device identity = `ro.serialno`, transport is a property of a connection — Decided
(Driven by the plan update adding Wi-Fi to Architecture §2 and Phase 4b.)
- One phone can appear as up to three adb serials at once: USB serial, `ip:5555` (`adb tcpip`),
  `adb-<id>._adb-tls-connect._tcp` (Wireless debugging). Identity is `ro.serialno`; transport is
  `usb` iff `adb devices -l` shows a `usb:` field, else `wifi`.
- Phase 0 `lib.sh` already does this (`list_devices`/`require_device`, preference via
  `PHONESTRA_TRANSPORT=usb|wifi`, exports `ANDROID_SERIAL`, which scrcpy honours:
  `app/src/server.c:1006-1009`).
- Phase 1 core API will model `Device { id: ro.serialno, endpoints: [AdbEndpoint{serial, transport}] }`
  and a session binds to one endpoint. Never persist ports (TLS connect port changes on toggle).

## D-006 Impact of the wireless plan update on work already done — Decided
Re-read the updated plan. The plan file stays `phonestra-opus-prompt.md` (your call, 2026-12-11).
- **Changed**: `phase0/lib.sh` device selection used to abort when more than one serial was
  attached; it now dedupes by `ro.serialno` (D-005). `00-setup.sh` records `ro.serialno`.
  `10-presets.sh` records transport and `--video-buffer` per row so USB and Wi-Fi rows compare.
- **Added**: `phase0/60-wireless.sh` (Phase 0 wireless check + four probes Phase 4b depends on).
- **Unchanged, checked**: `manifest.toml`; the clipboard spike (only uses `adb shell`/`exec-out`,
  transport-agnostic); the decision to pin v5.0.1.
- **Carried into Phase 1 design** (goes into PROTOCOL.md / core API before any parallel work):
  - Tunnel direction is an explicit enum `{Reverse, Forward}`; the core must support both
    (scrcpy server option `tunnel_forward`, `Options.java:414`), default and fallback order to
    be copied from the client source, not assumed.
  - Jitter buffer: config value per transport (USB 0 ms, Wi-Fi 30–50 ms). **Decided in Phase 1
    (D-018)**: implemented once in the core as a pts-paced release queue (0 ms = passthrough).
  - Session restart policy must be able to pass `vd_destroy_content=false` (`Options.java:527`).
- **New risks found** (probed in `60-wireless.sh`, results go to FINDINGS.md):
  - scrcpy creates the virtual display with `VIRTUAL_DISPLAY_FLAG_ALWAYS_UNLOCKED` on Android 13+
    (`NewDisplayCapture.java:224-228`). Phase 4b assumes "DeX shows the lock screen; I unlock from
    the window". It may instead show the desktop without unlocking (a security property you
    should know about), or Samsung may enforce its own lock. Probe C3.
  - `--no-vd-destroy-content` moves apps to the phone's main display when the virtual display
    goes away; nothing guarantees a new virtual display gets them back. Phase 4b's "recover
    without losing my DeX windows" may need explicit task moves. Probe C4.

## D-007 Xcode — Decided
Xcode 27.3 (27C47) installed in /Applications, licence accepted. `xcode-select` still points at
the Command Line Tools; our build scripts set `DEVELOPER_DIR=/Applications/Xcode.app/Contents/Developer`
explicitly (works without sudo, and documents which Xcode a build used). Optional for you:
`sudo xcode-select -s /Applications/Xcode.app/Contents/Developer`.

## D-008 Toolchain hygiene before Phase 1 — Decided (approved 2026-12-11)
- Rust updated: `rustup update stable` → rustc/cargo **1.100.1** (was 1.87.0).
- Android: build scripts set `ANDROID_HOME=~/Library/Android/sdk` themselves (platforms 34/35,
  build-tools up to 36.0.0) instead of relying on the shell's `$ANDROID_HOME` (`~/android-home`,
  API ≤ 34). Your shell profile is untouched.
- Java: Gradle and the spike builds pin JDK 17 (`/usr/libexec/java_home -v 17` → Temurin
  17.0.21.1); the default JDK 27 stays the default.

## D-009 Bundle identifier base: `io.filtri.phonestra` — Decided (2026-12-11)
Reverse-DNS of `filtri.io`, a domain you own (only ownership matters; nothing needs to be served
there). macOS stores TCC permissions (Accessibility, pasteboard) and preferences under the bundle
id, so it must never change once Phase 1 ships.
- macOS app: `io.filtri.phonestra` (CLI tools/helpers inside the bundle: `io.filtri.phonestra.<name>`)
- Companion APK: `io.filtri.phonestra.clipboard`
- Helper jar Java package: `io.filtri.phonestra.helper`
- Linux desktop id stays `phonestra.desktop` as planned (a reverse-DNS `io.filtri.phonestra.desktop`
  would only be required for Flatpak; revisit in Phase 6 if we go that way).
- The Phase 0 spike keeps its throwaway package `phonestra.spike`, deliberately different.

## D-011 Target machines (facts, 2026-12-11)
- Phone: SM-S928B, **Android 17 (SDK 37), One UI 9.0** (`ro.build.version.oneui=90000`), build
  `S928BXXU6EZJB` (2026-10-19), patch 2026-10-05, SoC SM8650. The plan's "One UI 8.5 / Android 16
  QPR2" is out of date; everything is verified against this build.
- Linux: Ubuntu 24.04, Wayland and X11 sessions (GPU still unknown; `50-linux-check.sh` reports it).
  Ubuntu 24.04 ships GTK 4.14, GStreamer 1.24, glibc 2.39.

## D-012 Presets: default 1920x1200, easy switching without losing DeX windows — Decided (approved 2026-12-11; mechanism revised in Phase 1)
You confirmed 1920x1200 as the default (density 200 per FINDINGS §2) and want to switch presets
easily. Restarting the session to switch would destroy the open DeX apps (default
`vd_destroy_content=true`, `Options.java:527`) or dump them on the phone screen.
Proposal, keeping the fixed-preset model (no window-driven resizing):
- Start every session with scrcpy's `flex_display=true` (`Options.java:533`). The server then
  accepts `TYPE_RESIZE_DISPLAY` (= 21, `ControlMessage.java:31`, handled at `Controller.java:413-414`;
  refused on non-flex displays, `NewDisplayCapture.java:329-331`). Our client sends it only on a
  preset change, with the preset's exact size; it never follows window drags.
- Resize keeps the current dpi (`NewDisplayCapture.java:361-371`), so the density part of a preset
  is applied with `adb shell wm density <dpi> -d <displayId>` (to verify in Phase 0).
- **Update after measuring (FINDINGS §2): simpler path verified.** On a normal (non-flex) display,
  `wm size WxH -d <id>` + `wm density <dpi> -d <id>` switch the live display; the server
  re-configures the encoder and open DeX windows survive. **Revised proposal**: use exactly that,
  no flex mode; flex + RESIZE_DISPLAY stays a fallback. The core must handle a mid-stream video
  size change (PROTOCOL.md: document the session/config packets for it).
- Fallback if either fails: restart the session with `vd_destroy_content=false`.
- **Revised again in Phase 1 (2026-12-11): flex + RESIZE_DISPLAY after all.**
  - The `wm size` path produces a wrong picture: a logical-size override over an unchanged
    display buffer, so the stream showed a black band and a cut-off taskbar (FINDINGS §2).
  - The core now starts every session with `flex_display=true`. A preset switch is
    `wm density <dpi> -d <id>` followed by RESIZE_DISPLAY (PROTOCOL.md §7). The server really
    resizes the display; windows survive; ~1 s.
  - The first proposal above was right; the Phase 0 measurement that replaced it was too
    shallow.
- UI: preset menu with shortcuts in the Mac app from Phase 1 (not only the Phase 4 menu bar).

## D-013 Server for DeX windows on Android 17: 5.0.1 + PR #7055 until a release has it — Decided (approved 2026-12-11)
Measured (FINDINGS §2): stock 5.0.1 gives DeX without windows on One UI 9 / Android 17; upstream
PR #7055 (merged 2026-12-10, unreleased) plus `mirror_built_in_display=0` gives real windows.
This conflicts with Architecture §1 ("official server, unmodified, pinned to a release tag").
Options:
- (a) **Recommended**: 5.0.1 + the PR's 2-hunk flag change (+1 constant), built by our pipeline
  from the pinned tag (`third_party/scrcpy/build-server.sh`; the built binary is committed, D-018), version
  string stays 5.0.1 so the protocol is exactly what PROTOCOL.md documents. Apache-2.0 allows it;
  THIRD_PARTY_NOTICES states the change. Switch to the first official release containing #7055
  as soon as it exists (watch scrcpy releases), then the patch is deleted.
- (b) Build upstream master at the merge commit: unmodified code, but not a release, and any
  other protocol changes since 5.0.1 would have to be re-read.
- (c) Wait for the release: blocks Phase 1's "DeX looks right" goal for an unknown time.
Also: Phonestra sets `secure mirror_built_in_display=0` at session start and restores the
previous value at the end (same pattern as scrcpy's stay-awake).
**Approved: option (a).** Consequences:
- Architecture §1 now reads "official scrcpy-server 5.0.1 + PR #7055 (2-hunk flag change), built
  from the pinned tag by our pipeline; replaced by the first official release containing #7055".
- `manifest.toml` pins the tag, the patch file and the patched server's SHA-256; the resource
  locator ships the patched build. PROTOCOL.md stays on 5.0.1 (the patch touches no protocol).
- Phase 6 THIRD_PARTY_NOTICES: scrcpy-server (Apache-2.0), modified, with the diff.
- TODO: watch https://github.com/Genymobile/scrcpy/releases for a release including #7055.

## D-014 Linux verification deferred; Linux build of the core via container — Decided
You have no Ubuntu machine at hand, so Phase 0's Linux check (`50-linux-check.sh`) is skipped and
must run before Phase 5 starts (hardware decode, GStreamer elements and Wayland behaviour can only
be judged on real hardware). Phase 1's "phonestra-cli works on Linux" is covered on this Mac by a
Linux container (colima is installed): build and test `phonestra-core`/`phonestra-cli` for
x86_64/aarch64 Linux, and talk to the phone through the Mac's adb server
(`ADB_SERVER_SOCKET=tcp:<host>:5037`), since USB can't be passed into the colima VM. That proves
the core is portable and that the CLI speaks the protocol on Linux; it proves nothing about GTK,
GStreamer or VA-API.
**Done in Phase 1**: `scripts/test-linux.sh --device` (aarch64 Debian container): lint and tests
pass; the CLI streams from the phone via `ADB_SERVER_SOCKET=tcp:192.168.5.2:5037` and the forward
tunnel. The adb versions must match: both speak "1.0.41"; the script checks.

## D-015 Wi-Fi transport: Wireless debugging (TLS) only — Decided (Phase 4b, see D-023)
Measured in Phase 0 (FINDINGS §8): both `adb tcpip` and Wireless debugging carry DeX fine.
`adb tcpip` sends video and input unencrypted over the LAN and leaves port 5555 open until
`adb usb` or a reboot. Wireless debugging is paired and TLS-encrypted, and reconnects by
itself via mDNS.
Proposal:
- Phonestra offers Wireless debugging only: pair once, then auto-connect.
- Discovery only considers `_adb-tls-connect._tcp` services whose `ro.serialno` matches a
  known device. Your LAN already has another device advertising open adb (`_adb._tcp`).
- Defaults: Wi-Fi jitter buffer 30 ms (adjustable), USB 0 ms. (As built: 50 ms, D-023.)
- On Wi-Fi, keep-active is always on (FINDINGS §5).
- As built (D-023, D-024): `adb tcpip` exists in the core and CLI only; the app's phone scanner
  lists `_adb-tls-connect._tcp` phones (unpaired ones too, to pair them) and never `_adb._tcp`.

## D-016 Releases and an installer from the start (pulled forward from Phase 6) — Decided (2026-12-11)
You asked for end-to-end use and installation now, like `tetractius/claude-code-board`, with an
install script that installs **and code-signs** the app. **Phase 6 is not dropped.** Only the
CI release, the zip + installer and the "personal" signing mode move earlier. Phase 6 still owns:
- the `.dmg` (drag-to-Applications, versioned name, SHA-256);
- the adb redistribution check and bundling;
- Developer ID signing, notarization and stapling;
- the AppImage, the udev rule and the Flatpak comparison;
- `cargo xtask dist` and macOS + Linux CI;
- THIRD_PARTY_NOTICES and the bundled-server version check;
- its "done when" test on another Mac / fresh account and on two Linux distros.

The zip + installer then stay as a fallback next to the `.dmg`.
- **CI**: a tag `v*` builds the app on a GitHub macOS runner (arm64 only, D-011) and publishes a
  zip plus `install-macos.sh` as a GitHub release, the same flow as the board's `release.yml`.
- **Installer** (`scripts/install-macos.sh`) does the following:
  1. find the zip;
  2. check the architecture;
  3. install to `/Applications`;
  4. clear the quarantine flag;
  5. **re-sign the installed app with a local self-signed identity**;
  6. verify the signature;
  7. check for adb;
  8. open the app.
- **Why re-sign locally.** macOS privacy grants (TCC: Accessibility for the Phase 4 shortcut
  capture) are tied to the app's *designated requirement*. An ad-hoc signature's requirement is
  its exact hash (`cdhash`), so every update would lose the grant. A self-signed certificate
  gives `identifier "io.filtri.phonestra" and certificate leaf = H"…"`, which stays the same
  across updates. This is Phase 6's "personal" signing mode.
- **Tested in a throwaway keychain.** The test used a self-signed certificate from LibreSSL
  (`extendedKeyUsage=codeSigning`), imported with `-T /usr/bin/codesign`.
  - `codesign --options runtime` signs with it, even though macOS marks it "not trusted".
    No trust change, admin rights or Apple account are needed.
  - Verification passes with the stable requirement above.
  - The one condition: the keychain must be in the search list. The installer uses your login
    keychain, and creates the identity once ("Phonestra Local Signing").
  - The first signing may show one macOS keychain prompt; click "Always Allow".
- **Security trade-off (stated plainly).** Anything that can run `codesign` as you can then sign
  code as "Phonestra" and inherit Phonestra's Accessibility grant. That is the normal limit of
  local self-signing; Developer ID signing (Phase 6 "release" mode) removes it. The installer
  never handles your password.
- **adb — Proposed.** 0.x releases don't bundle adb: whether Google's platform-tools may be
  redistributed is a Phase 6 check. The app finds adb through the resource locator (bundled,
  then PATH). The installer checks for it and points to
  `brew install --cask android-platform-tools`.

## D-017 Repository: public `tetractius/phonestra`, MIT — Decided (2026-12-11)
- **Public on GitHub**, like `claude-code-board`. Actions minutes are free, and releases
  download without a login, which `install-macos.sh` relies on.
- **MIT** for Phonestra's own code, © 2026 Filippo Trimoldi, the same as the board.
  Third-party parts keep their licences. scrcpy-server is Apache-2.0 and modified (D-013), so
  **from v0.1.0, which bundles it,** the app carries its licence text and a note of the change.
  The full THIRD_PARTY_NOTICES stays in Phase 6.
- **The plan file `phonestra-opus-prompt.md` stays private** (gitignored). `ROADMAP.md` is the
  public summary. Where this log says "the plan", it means that file.
- Phase 0 raw outputs (`phase0/out/`: recordings and frames with notifications and notes) are
  never committed. They have been gitignored since Phase 0.

## D-018 Phase 1 layout and build — Decided (2026-12-11)
- **Rust workspace** (`Cargo.toml`, edition 2024, Rust ≥ 1.85, toolchain 1.100.1):
  - `crates/phonestra-core`: **std only**, no third-party crates. It has its own tiny logging
    and error types instead of `log`/`thiserror`, which avoids new dependencies.
  - `crates/phonestra-cli`: std only.
  - `crates/phonestra-ffi`: the UniFFI bindings. This is a crate the plan didn't list; it keeps
    `uniffi` out of the core, so the core stays portable and the Linux app can link it
    directly. UniFFI is 0.33, the only third-party crate.
- **scrcpy-server**: the patched build is committed as
  `third_party/scrcpy/scrcpy-server-v5.0.1-pr7055`, with its patch, build script, Apache-2.0
  licence and a NOTICE. App builds and CI need no Android SDK. `build-server.sh` rebuilds it
  byte-identically with JDK 17.0.21 + build-tools 36.0.0 (checked). This replaces "Gradle in
  Phase 1": raw SDK tools are enough for a jar (D-003). The Gradle question comes back with the
  APK in Phase 3.
- **The Mac app is a Swift package** (`apps/macos/Package.swift`, executable target
  `Phonestra`), not an `.xcodeproj`.
  - `apps/macos/build-app.sh` assembles `Phonestra.app`: Info.plist, icon, server, licences,
    ad-hoc signature.
  - Xcode opens `Package.swift` for editing and debugging. A hand-written `project.pbxproj` is
    fragile, and XcodeGen would be a new tool dependency.
  - The plan's "Xcode project/target: Phonestra" survives as the target and product name.
- **Protocol facts the code relies on** are in PROTOCOL.md with file:line references.
- **Jitter buffer (D-006)**: decided for the core, as a pts-paced queue (`jitter::Pacer`), with
  0 ms = passthrough.
- **Settings safety**: the core journals every phone setting it changes (today only
  `mirror_built_in_display`) under the app's state folder. It restores them at stop, or at the
  next launch after a crash (`session::repair_settings`).
- **adb lookup** for a Finder-launched app includes the login shell's PATH, because launchd's
  PATH has no Homebrew (`resources.rs`).

## D-019 Swift ↔ Rust boundary and the video path — Decided (2026-12-11)
- **UniFFI for the whole API** (plan, Architecture 3). The surface is `crates/phonestra-ffi/src/lib.rs`.
- **The core hands the app decoder-ready data.**
  - A `VideoConfig` (codec, size, parameter sets without start codes) comes first, then frames
    as 4-byte length-prefixed NAL units: exactly the sample format VideoToolbox takes.
  - The core converts from Annex-B, so the Swift side parses no bitstream.
  - Linux keeps Annex-B for GStreamer.
- **Copies**: a frame crosses as UniFFI `bytes`: Rust `Vec<u8>` → Swift `Data`, one copy, plus
  one into the `CMBlockBuffer`.
  - At 1920x1200 HEVC, frames are tens of kB (key frames a few hundred kB), so memcpy costs
    microseconds.
  - Phase 1 measures the call. A zero-copy C callback for frames is added only if the numbers
    justify it. This is the plan's "without extra copies, and benchmark it", answered with
    data first.
  - **Measured (Phase 1)**: the whole Swift `onVideoFrame` (UniFFI copy + CMSampleBuffer +
    enqueue) averages 50–80 µs per frame at up to 120 fps, i.e. under 1% of a frame interval.
    **No C fast path.**
- **Mac display path**: compressed samples go straight into `AVSampleBufferDisplayLayer`, which
  decodes with VideoToolbox internally, with "display immediately" set. That is the shortest
  path, with no frame queue of our own. The fallback, if latency or control demands it, is an
  explicit `VTDecompressionSession` → `CVPixelBuffer` → layer.

## D-020 Phase 2 input and clipboard design — Decided (2026-12-12; measured on the phone)
The protocol facts are in PROTOCOL.md §6.3. The choices:
- **Mouse: scrcpy's SDK mouse**: absolute positions, pointer id −1, hover on, all buttons
  forwarded (right, middle, back, forward). Phase 0 showed it drags and resizes DeX windows.
  The UHID mouse would need pointer capture, which is wrong for a window app.
  - The host sends positions **normalised to the video picture (0..1)**. The core multiplies by
    the size of the latest session packet, so events never carry a stale size after a preset
    switch (the server drops those).
- **Scroll**: the host converts trackpad and wheel deltas to "notches" (1.0 = one wheel step;
  positive = up). The scale is tuned by feel and is a setting.
- **Keyboard: UHID**, named "Phonestra Keyboard", with scrcpy's 8-byte boot report. It is created
  when the session starts and destroyed at stop. Android does the key repeat, so the computer's
  auto-repeat events are dropped. Caps Lock is synchronised from the LED output report.
- **Two kinds of keys** (core logic, unit-tested; the hosts pass raw events):
  - *Shortcuts and non-printing keys* go by **physical position**: platform key code → HID
    usage. Modifiers are mapped: **Mac ⌘ → Ctrl** (so ⌘C/⌘V/⌘Z/⌘A work), ⌃ → Ctrl,
    ⌥ → Alt; configurable.
  - *Printable characters* typed without ⌘/⌃ go by **character**. The core looks up which HID
    key and modifiers produce that character in the **phone-side layout**, and sends that.
  - This is what makes a **Mac British** keyboard type correctly against Android's
    **English (UK)** layout, which is a PC layout:
    - Shift+2 is `@` on the Mac but `"` on the phone, and Shift+' the other way round;
    - `#` is ⌥3 on the Mac and its own key on the phone;
    - `` ` ``/`~`, `\`/`|` and `§`/`±` are positioned differently.
  - The core ships char→key tables for **English (UK)** (default, matching your Mac and the
    phone's en_GB locale) and **English (US)**.
  - **Your setup**: a UK (ISO) Mac keyboard, the **U.S.** input source most of the time, and
    **British** switched in with Fn/🌐 when you need `£`.
    - Because characters are sent as characters, *whichever input source is active on the Mac*
      is what the phone types. The Fn switch carries over by itself; nothing changes on the
      phone.
    - The phone stays on "English (UK)", which can type every character of the US layout plus
      `£`/`¬`/`€`.
    - Fn/🌐 itself is never forwarded (no HID usage).
  - ⌥ makes Mac special characters (US ⌥3 = `£`) as on the Mac. If a ⌥ character can't be typed
    on the phone, the key goes positionally as Alt+key instead, so Android Alt shortcuts still
    work. Control characters (Tab, Return, Esc, arrows) always go positionally.
  - Characters a table can't produce (`§`, `±`, accents without an AltGr combination) fall
    back to the protocol's INJECT_TEXT, and are logged if that fails too.
- **The phone must have "English (UK)" selected for "Phonestra Keyboard"** (Settings › General
  management › Physical keyboard).
  - **[Phase 2, measured]** Without a choice, Android 17 takes the layout from the *on-screen
    keyboard's language*. SwiftKey en-US gives English (US), and then `"`/`@` and others come out
    wrong.
  - Stock adb has no command for it, but the shell user holds `SET_KEYBOARD_LAYOUT`. A helper
    run with `app_process` (`phase0/spike/helper/…/KbdLayout.java`) calls
    `IInputManager.setKeyboardLayoutOverrideForInputDevice`. It applies immediately and is
    remembered per device name across sessions; it can only be changed, not cleared.
  - **On your phone it is now set to English (UK)** (done during the Phase 2 tests).
  - The Phase 3 helper jar will set it automatically after creating the keyboard. Until then,
    the checklist says where to choose it.
- **Text clipboard, both ways, automatic**: server `clipboard_autosync=true`.
  - Phone → Mac: CLIPBOARD device messages go to NSPasteboard.
  - Mac → phone: when the Mac pasteboard changes (polled `changeCount`, ~4×/s while connected),
    SET_CLIPBOARD with a sequence number.
  - On ⌘V the app first sends any pasteboard change, then the key. **[Phase 2]** No ACK wait: the
    server applies control messages in order, so the paste always sees the new text. Measured;
    the wait only added up to 420 ms of delay.
  - **[Phase 2]** Modifier state follows the flags on every key event, so ⌘ held before the
    window got focus still makes ⌘V a paste.
  - Echo suppression: text just received from the phone is not sent back.
  - Images are Phase 3.
- **Remapped shortcuts [after your first tests]** (all measured on the phone):
  - ⌘⌥Q → Alt+F4 closes the focused phone app;
  - **⌥Tab / ⇧⌥Tab: Phonestra's own app switcher** (your call: "the app switcher is pretty
    fundamental"). One UI has none on this display. Hold ⌥ and press Tab n times; releasing ⌥
    brings the n-th window behind the front one to the front (⇧ goes backwards, Esc cancels).
    It starts the app's launcher activity, which brings its task forward. No on-screen list
    yet. **Planned for Phase 4**: a visual switcher with app icons and names (KDE/GNOME style,
    your wish), fed by the Phase 3 phone helper, which can read labels and icons from
    PackageManager;
  - **⌃⌥Tab: DeX's desktop overview** (`KEYCODE_APP_SWITCH`). One UI never closes it here, so the
    core removes the launcher's recents task after the next click, on Esc, or on a second
    ⌃⌥Tab;
  - **lone ⌘ tap → Meta tap** opens the app drawer with search, as in Phase 0. ⌘+key and
    ⌘-click stay Ctrl.
- **No Services menu**: a macOS Service's key equivalent launched Instruments while you typed.
- **Keyboard focus and app shortcuts**: while the video has focus, every key goes to the phone
  except the app's menu shortcuts. Those move to ⌃⌘ combinations (Connect ⌃⌘K, presets ⌃⌘1–4,
  Actual Size ⌃⌘0, Fit ⌃⌘9); ⌘Q still quits. ⌘Tab and ⌘Space stay with macOS until Phase 4's
  event tap.

## D-021 Phase 3 image clipboard: helper + companion APK — Decided (2026-12-12; measured on the phone)
Phase 0 evidence (FINDINGS §6):
- A shell-user process can read the phone's image clips: the URI, plus the bytes through the
  clipboard's grant.
- An APK's ContentProvider can put a PNG on the phone's clipboard.
- Pasting into apps was untested (being tested now).

The design:
- **Helper** `io.filtri.phonestra.helper` (jar, `app_process`, shell user), started by the core
  next to the scrcpy server. It carries its own minimal copy of scrcpy's `FakeContext` and
  `Workarounds` with Apache-2.0 attribution (D-003). It does not load the scrcpy jar, which
  deletes itself at start.
  - Phone → computer: it watches the clipboard. For an image clip, it reads the bytes and sends
    them to the computer, at most 20 MB, skipping clips that are our own.
  - Computer → phone: it receives an image, writes it into the companion APK's provider, and asks
    the provider to set the clip.
  - It also **sets the "Phonestra Keyboard" layout** at session start (the
    `setKeyboardLayoutOverrideForInputDevice` call found in Phase 2), so nobody has to visit the
    phone's Settings.
  - Later (Phase 4): app labels and icons for the visual ⌥Tab switcher.
- **Transport**: the helper listens on `localabstract:phonestra_helper_<scid>`; the core connects
  through `adb forward`. The forward direction works over USB, Wi-Fi and from the Linux
  container. The framing is ours (PROTOCOL.md §8).
- **Companion APK** `io.filtri.phonestra.clipboard`:
  - one ContentProvider, no activity, no permissions requested;
  - writes and `call`s are accepted only from the shell user;
  - reads are signature-protected, so other apps read only through the clipboard's URI grant
    (`grantUriPermissions`);
  - it keeps one image (the last one set).
- **Installed and updated by Phonestra** at session start: compare the installed versionCode
  with the bundled one, and `adb install -r --user 0` if it differs. On a signature mismatch,
  uninstall and install, which is safe because the APK holds no data.
- **Build**: raw SDK tools (javac/d8/aapt2/zipalign/apksigner), as for the Phase 0 spike and the
  server (D-003, D-018). Gradle isn't used. **This deviates from the plan's "built with Gradle".**
  - Why: two tiny targets with no libraries.
  - No AGP download, and nothing in CI needs the Android SDK.
  - Byte-reproducible, like the server.
  - The built `helper.jar` and the APK are committed with SHA-256s in manifest.toml, like the
    patched server.
  - The APK signing key stays on the build Mac, outside the repo. A lost key only means the
    uninstall-and-install path.
- **Mac side**:
  - Computer → phone: a pasteboard change with an image and *no text* (screenshots, Preview,
    "Copy Image") is sent as PNG. TIFF is converted.
  - Phone → computer: the image goes to NSPasteboard. **Location data (GPS) is stripped by
    default** (Phase 0 found Gallery copies carry it); this is a setting.
  - Text keeps the Phase 2 path. Loops are prevented as for text: the app ignores pasteboard
    changes it made itself, and the helper ignores clips from our provider.
- **Done when** (plan): a macOS screenshot (⌘⌃⇧4) pastes into a DeX app, and an image copied in
  DeX pastes into Preview (File › New from Clipboard), with no loops or duplicate pastes.
- **As built (Phase 3)**:
  - **Forward**: `adb forward tcp:0` (adb picks the port). It is removed after HELLO, as scrcpy
    does, and the connection survives that.
  - **HELLO**: a connection counts only once HELLO arrives, because adb accepts forward
    connections before the helper listens.
  - **Unasked RESULTs**: the helper sends one for a phone image over 20 MB that it skipped. It
    exits if nobody connects within 15 s.
  - **Provider access**: writes and `call`s are accepted from the shell, root or its own uid.
  - **Updates**: the APK is updated when its versionCode **or** the installed `base.apk`'s
    SHA-256 differs. A downgrade or a different key means uninstall and install.
  - **Waiting for the phone**: `set_clipboard_image` waits up to 2 s for the helper's RESULT, so
    a ⌘V right after it pastes the new image. Images use the helper's socket and keys use
    scrcpy's, so nothing else orders them.
  - **Something copied before connecting**: it is sent on the session's first ⌘V, images
    included.
  - **Formats**: png, jpeg, gif, webp, bmp, heic, heif, tiff and avif.
  - **Signing key**: `~/Library/Application Support/Phonestra-dev/apk-signing.keystore` on the
    build Mac. The artefacts rebuild byte-identically.
  - **This supersedes D-003's "built with Gradle as planned"** for the helper.

## D-022 Phase 4 "everyday use" design — Decided (2026-12-12; measured on the phone)
**Plug in → connected**
- The core runs one long-lived `adb track-devices` (adb's own push notification; no polling)
  and reports phone list changes.
- The app connects by itself when a phone *becomes* ready and nothing is connected ("Connect
  Automatically", on by default), and shows a hint when it is unauthorised.
- A phone left plugged in after Disconnect isn't reconnected. Unplugging and plugging it in
  again reconnects (`AutoConnect` in PhonestraKit).

**Menu-bar icon** (NSStatusItem, alongside the Dock icon):
- status: "SM-S928B · 1920×1200 · 60 fps", "Waiting for a phone", "Allow USB debugging on the phone";
- Connect/Disconnect, Show Window, the presets, Connect Automatically, Quit.

**Phone screen off while connected**:
- scrcpy's `SET_DISPLAY_POWER(off)`, which on a virtual-display session targets the phone's main
  display (`S/control/Controller.java:857-870`). scrcpy's CleanUp turns it back on when the
  server ends (`:865-868`).
- Phonestra keeps the phone awake with `keep_active` (FINDINGS §5: screen off + keep-active held
  60 fps).
- Setting "Turn Phone Screen Off", on by default. Pressing the phone's power button turns its
  screen back on as usual.

**System shortcuts** (needs macOS **Accessibility** permission once; the stable local signature
from D-016 keeps it across updates):
- A CGEventTap is active only while Phonestra is frontmost with the phone's desktop focused.
- Under the tap, and only these (a short list on purpose):
  - **⌘Tab / ⇧⌘Tab** → the phone's app switcher (the visual one, as ⌥Tab), so Mac muscle memory
    switches phone apps. ⌘'s release then doesn't count as a lone ⌘ tap
    (`cancel_command_tap`).
  - **⌘Space** → the app drawer with search. Space isn't sent, so ⌘'s release is a lone ⌘ tap.
  - **⌃↑ ⌃↓ ⌃← ⌃→** → Ctrl+arrows on the phone (word and paragraph moves), not Mission Control
    or Spaces.
- **Never captured**:
  - the input-source switch (Fn/🌐, ⌃Space, ⌃⌥Space), which you use to switch to British for `£`;
  - screenshots (⇧⌘3/4/5, ⌃⇧⌘4);
  - Force Quit (⌥⌘Esc);
  - everything else.
- **The tap's thread**: it runs on its own thread and is armed only while Phonestra is frontmost
  with the phone's keyboard. A busy main thread never delays the Mac's keyboard.
- **Asking for the permission**: the app asks once, on the first session after the update. The
  menu item says when the permission is missing.
- **Escape hotkey ⌃⌥⌘Esc** (hard-coded) stops the capture at once until you toggle it back on
  (Keyboard › Capture System Shortcuts).
- Without the permission, everything else works and the menu item explains how to grant it.

**Drag and drop**: files dropped on the window are copied to the phone's `Download` folder
(`adb push`). Then scrcpy's `SCAN_FILE` (type 22, `C/control_msg.c:192-196`) makes them appear in
Gallery and My Files. Progress shows in the window's subtitle; nothing is overwritten (a name
clash gets " (2)").

**Visual app switcher** (your wish; Phase 3's helper makes it possible):
- The helper lists the windows on our display with app labels and 64-px icons
  (PackageManager, as the shell user).
- While ⌥ (or ⌘ under the tap) is held, the app shows a centred panel of icons over the video.
  - Tab / ⇧Tab (or ← →) move the selection.
  - Releasing the modifier activates the window; Return does too.
  - Esc cancels, and a click on a tile picks it.
  - While switching, no other key reaches the phone.
- A quick ⌥Tab, released before the list arrives, switches to the previous window, as in 0.2.4.
- The Mac app never sends ⌥Tab to the core, so the core's "blind" switcher (kept for the CLI and
  Linux) stays idle.
- The state machine is `AppSwitcher` in PhonestraKit, with unit tests.

**Already done**: window size and position, and the preset, are remembered (since 0.1).

**As built (Phase 4)**:
- **Power button**: the server doesn't re-apply "screen off" (`S/control/Controller.java:863`).
  So while connected, the phone's power button first puts it to sleep, which stops the stream,
  and a second press wakes it with the screen on.
- **Startup privacy gate** (the first-frame flash):
  - A new DeX display mirrors the phone's screen for 56–115 ms until DeX draws on it. PR #7055's
    display can't be `OWN_CONTENT_ONLY`.
  - The core drops frames until `dumpsys display` reports content on our display, then sends
    RESET_VIDEO and delivers from the next config.
  - It costs +0.45–0.75 s before the first picture. Kept on by default: privacy first.
- **App info**:
  - one entry per app;
  - 96-px icons from the helper's APP_INFO, cached per session;
  - the helper also runs without the image clipboard (`app_info`, `--no-clipboard`);
  - helper and protocol version 2;
  - apps in a work profile or Secure Folder get no name or icon (user 0 only).
- **Dropped files**:
  - Each file gets its own SCAN_FILE.
  - Characters the phone refuses (`" * : < > ? \ |`) become `_`, and trailing dots are
    removed.
  - Clashes are case-insensitive, so `name (2).ext`. The name is reserved with an exclusive
    create, so nothing is overwritten.
- **Device watcher**:
  - It restarts adb's server if it dies (backoff 0.5–8 s).
  - Only a phone ready over **USB** connects by itself. A Wi-Fi endpoint that adb's mDNS adds on
    its own is listed but waits for Connect (Phase 4b).

## D-023 Phase 4b Wi-Fi design — Decided (2026-12-12)
Builds on FINDINGS §8 (Phase 0 Wi-Fi runs) and the plan's Phase 4b.

**Transport**
- **Wireless debugging (TLS) is the way.**
  - adb's own mDNS ("adb discovery" backend, built into adb 37, no Bonjour/avahi needed on the
    Mac) finds paired phones and connects them by itself.
  - Phonestra offers only paired `_adb-tls-connect._tcp` phones whose `ro.serialno` it knows.
    It never connects to `_adb._tcp`: FINDINGS §8 saw another device on this LAN advertising
    an open adb port.
- **"Wi-Fi through USB" (`adb tcpip`)** stays as an explicit, warned fallback.
  - It is unencrypted, and the port stays open until a reboot.
  - It is offered only in a menu item with a warning.
  - It is closed again (`adb usb`) on disconnect, unless you choose otherwise.

**Pairing (once per Mac)**
- **QR (default)**:
  - The app shows `WIFI:T:ADB;S:phonestra-<random>;P:<random>;;` (Android Studio's format).
  - On the phone: Developer options › Wireless debugging › Pair device with QR code.
  - The phone then advertises `phonestra-<random>._adb-tls-pairing._tcp`. The core sees it in
    `adb mdns services` and runs `adb pair <ip:port> <password>`, retrying once on adb's
    "protocol fault" (FINDINGS §8).
- **Pairing code**: the phone shows a code and its own pairing service. The app finds that
  service by mDNS and asks only for the 6 digits; you can also type the address and port.

**Profiles**
- USB: 0 ms video buffer and the chosen preset.
- Wi-Fi:
  - 50 ms buffer (as built; proposed 30 ms, see the notes below);
  - HEVC 8 Mbit/s;
  - the chosen preset, except 4K, which becomes 1920×1200;
  - Quality › Wi-Fi Bit Rate offers 4, 8, 12 and 16 Mbit/s, applied by a quick reconnect that
    keeps the windows.
- The subtitle and the menu-bar status show the transport, fps and bit rate.

**Robustness**
- **Wi-Fi drop**: the session ends as "disconnected" on the Wi-Fi transport. The app reconnects
  as soon as the phone is back, for up to 2 minutes.
- **Windows survive a reconnect or transport switch**:
  - Sessions run with `vd_destroy_content=false`, so a lost display moves its tasks to the
    phone's own display instead of closing them (FINDINGS §8 C4).
  - The core remembers the task ids on our display. After the new session starts, it moves them
    back (as built: `move-task` plus `resize`, see the notes below).
  - A normal Disconnect still closes them (the D-012 task removal).
- **USB ⇄ Wi-Fi**:
  - Plugging in while on Wi-Fi offers "Switch to USB".
  - Unplugging while on USB offers "Continue over Wi-Fi", when Wi-Fi is available. One click,
    windows kept.
- **Auto-connect**: a paired phone that becomes reachable over Wi-Fi connects by itself, like
  USB, so opening Phonestra at the desk gives DeX in ≤ 5 s. Disconnect is still respected.
- **Gotchas the app explains**:
  - Wireless debugging turned off (network change, reboot) → "On the phone: Settings ›
    Developer options › Wireless debugging: On (same Wi-Fi as this Mac)".
  - Phone locked → unlock it in the window.
  - Image clipboard, APK install and helper over Wi-Fi: verified, not assumed.

**As built** (measurements in FINDINGS §15)
- **Buffer 50 ms, not 30.** At 30 ms the pacer re-anchored on every spike over 60 ms. 50 ms gave
  0–4 hiccups instead of 0–12 and an interval p99 of 21–23 ms instead of up to 79 ms, for
  +0–2 ms median key latency (54 ms against 52–54). One constant: `TransportProfile::WIFI`.
- **Windows come back by task id, not root task.** The DeX `Desk` root task dies with the
  display, while each app window survives as a hidden task on the phone's screen with its id.
  `am display move-stack` fails. The core uses `cmd activity stack move-task <task> <desk>`
  plus `cmd activity task resize` to the old bounds, bottom first.
  - The restore runs in the background after the new session starts (1–2.5 s). The app says when
    windows closed meanwhile.
  - Android itself sometimes closes a window in the desk teardown (1 of 9 moves: Settings, on a
    Wi-Fi → USB switch). That window is reported as closed.
- **Liveness**: a static desktop can send no frame for 8.6 s. The window tracker's `cmd activity
  stack list` every 3 s doubles as the probe: two failures with no video in between end the
  session. A silent stall is noticed in 7.5–9 s; `adb disconnect` and kill-server in ~25 ms.
- **Reconnect after a drop** uses the best transport ready (USB if the cable is in), every 3 s,
  for up to 2 minutes, with the windows kept.
- **Auto-connect over Wi-Fi pauses after Disconnect.** A phone's Wi-Fi endpoint comes and goes
  by itself (sleep, roaming, mDNS re-adding it 1.4–8 s after a drop). After Disconnect or
  Cancel, only plugging in or Connect starts a session again.
- **"Wireless debugging off"**: the core can tell a paired phone that isn't reachable from one
  that was never paired (`adb_known_hosts.pb`, `wifi_status`). The app's hint names the phone
  it last saw over Wi-Fi.
- **tcpip fallback**: the core has `enable_tcpip`/`disable_tcpip` (tested). The app has no menu
  item for it yet: TLS pairing covers every phone with Android 11+, and an unencrypted port
  needs a design for the warning.
- **Locked phone**: the scrcpy display is `ALWAYS_UNLOCKED`, so the lock screen may not cover
  DeX in the window. To be confirmed by hand (checklist 4b).

## D-024 Self-contained adb and a phone scanner — Decided (2026-12-12)
Asked by you after 0.5: "make the package more self standing and redistribute adb", and "a
scanner that scans for local wireless debugger enabled [phones] and allow to connect to it".

**adb: downloaded from Google on first run, never redistributed** (your choice, 2026-12-12)
- Google's Platform-Tools come under the Android SDK License Agreement, which forbids
  redistributing the SDK "or any part" except parts under open-source licences. adb's source is
  Apache-2.0, but the binary is Google's build, so shipping it in a public release is a grey zone.
  Building adb from AOSP ourselves would be clean but is a large build to maintain.
- So, when no adb is found, the window says so and offers **Download adb…**. A dialog names what
  is fetched (Platform-Tools 37.0.3, 16.6 MB, from dl.google.com), where it goes, and links
  Google's terms. The app downloads with URLSession; the core checks the zip's SHA-256 and the
  adb inside it, and keeps only adb, `NOTICE.txt` and `source.properties` in
  `~/Library/Application Support/Phonestra/platform-tools/`.
- The pinned URL and checksums live in manifest.toml `[platform_tools]`. The core embeds them; a
  unit test checks they agree.
- The resource locator tries a downloaded adb **last** (step 7). An adb you already have
  (Homebrew, Android Studio, `$PATH`) wins, so two adb versions don't fight over the adb server.
  The download is the same build Homebrew installs (adb SHA-256 `a1c4253c…`), so they agree
  anyway.
- Linux: Phase 5 (`platform_tools_offer()` returns none there until a Linux zip is pinned).

**Phones on Wi-Fi (scanner)**: Device › Phones on Wi-Fi…, the menu-bar menu, and the "no phone"
placeholder.
- Every 2 s while open: one `adb mdns services`, one `adb devices -l` and adb's known hosts
  (~50 ms). It lists each `_adb-tls-connect._tcp` phone with its serial (from the mDNS name
  `adb-<serial>-<suffix>`), address, model when adb knows it, and whether it is paired,
  connected, or showing a pairing code.
- **Connect** (paired phones): `adb connect` by the core if adb's mDNS hasn't connected it yet,
  then a Wi-Fi session on **that** phone. Sessions now carry a device id, so reconnects and
  switches return to the same phone, and kept windows are only restored to their own phone.
- **Pair…** (unpaired phones): the pairing window, in code mode with the address filled in when
  the phone already shows its pairing code, else QR. Pairing needs the code or QR shown on that
  phone, which is its owner's consent.
- **Never listed**: `_adb._tcp` (open, unencrypted adb). One is a neighbour's device on this LAN
  (FINDINGS §8). The core's `connect_wifi_phone` refuses anything not listed as paired.
- As built, after the first live run (FINDINGS §16): with its screen off, as during a session, the
  phone drops out of `adb mdns services` every few seconds. So a phone adb is connected to over
  Wireless debugging is listed even when its announcement is missed. The window keeps a phone
  for 10 s after the last scan that saw it. `connect_wifi_phone` scans up to 4 times, 0.5 s
  apart.

## D-025 Sound — Decided (2026-12-12)
Asked by you after 0.6: "can we do the sound now?" (it was Phase 7, stretch).

- **The phone's sound plays on the Mac; the phone's speaker is silent while connected.** That is
  scrcpy's `audio_source=output` (REMOTE_SUBMIX), as for a desktop with speakers. The setting is
  Device › Play Phone Sound on This Mac, also in the menu-bar menu, **on by default**. Off means
  `audio=false`, so the phone plays its own sound. Changing it reconnects (about 2 s), keeping
  the windows, because the server chooses its audio at start.
  - Keeping the sound on both (`playback` + `audio_dup`) is possible, but not now: apps can opt
    out of that capture, and it needs Android 13 (PROTOCOL.md §9.1).
- **Opus, 128 kbit/s, on USB and Wi-Fi**, scrcpy's defaults. It costs about 21 kbit/s on average
  (FINDINGS §17). The Mac decodes it with **AudioToolbox's own Opus decoder**, so no new
  dependency. Linux (Phase 5) will use GStreamer's `opusdec`.
- **Core**: a third socket, `audio.rs` (the demuxer), and `SessionEvent::AudioConfig`,
  `AudioPacket` and `AudioUnavailable` from a `phonestra-audio` thread. If the phone can't
  capture (codec id 0) or the audio stream fails, the session goes on without sound
  (scrcpy's client would stop on a configuration error).
- **Mac playback**: `AudioPlayer` (decoder, `AVAudioEngine` source node, output only, so no
  microphone permission) and `AudioRing` (PhonestraKit, unit-tested), which:
  - **buffers 50 ms on USB and 80 ms on Wi-Fi** before playing (measured, FINDINGS §17);
  - **raises the buffer by 10 ms after each dropout** past the first 5 s, up to 150 ms;
  - **skips at once** anything more than 60 ms over the buffer (the start-up backlog, a burst
    after a stall);
  - **follows clock drift** by playing 0.5 % faster or slower while the level stays off target.
- **No lip sync** (as scrcpy): the picture isn't delayed for the sound, because typing and the
  pointer matter more. Both streams carry pts on the phone's monotonic clock, so the app logs
  the offset: sound about 50 ms after the picture on USB, in step on Wi-Fi (where the video
  already waits 50 ms in its jitter buffer).
- **Test tool**: `android/tone` + `scripts/sound-tone.sh` play generated beeps on the phone (not
  part of the app). The CLI's `stream --audio` prints packet and timing figures.

## D-026 Wi-Fi when the network drops the phone's announcements — Decided (2026-12-14)
Found by you on 0.7.0: the phone paired, but Phonestra only offered USB, and `adb connect` by
hand was needed after every Wireless debugging restart. Cause (FINDINGS §18): the phone announces
itself on the Wi-Fi (`dumpsys servicediscovery` shows it) but this network doesn't pass those
announcements to the Mac. adb learns the phone's Wireless debugging port only from them, and the
port is random and changes on every restart.

- **Through the cable, automatically.** 8 s into a USB session, if adb has no Wi-Fi link to the
  phone, the core reads the phone's Wi-Fi address and adbd's listening port from the phone itself
  (`/proc/net/tcp{,6}`, the one listening socket owned by adbd's user) and runs `adb connect`.
  Unplugging then continues over Wi-Fi as on a normal network. No scan; quiet when Wireless
  debugging is off.
- **The address it had, automatically.** Phonestra remembers where it last reached each paired
  phone (`wifi-addresses.tsv` in the state folder: address, port, the phone's MAC address on that
  network, model). A connect that finds no phone, and the reconnect after a Wi-Fi drop, try that
  `ip:port` once (about a second). It is still right whenever Wireless debugging didn't restart.
- **Typed: Device › Connect by Address…** (also in the menu-bar menu, the Phones on Wi-Fi window,
  and the pairing window when the phone isn't heard). The "IP address & Port" the phone shows.
- **A port scan, only after a warning.** The same window offers "Find the Port Automatically…".
  It first says plainly that this is a port scan, that office, school and other managed networks
  may flag it as an attack and alert their administrators, and to type the port instead on a
  network you don't trust (your wording when you asked for it). Cancel is the default button,
  so a stray Return can't start a scan. Then it scans only:
  - the remembered address of a paired phone, never a range of addresses;
  - while the device at that address still has the phone's MAC address (addresses get handed
    out again);
  - the ports Android picks from (32768–60999), the last known port first;
  - 256 at a time, 0.3 s each: the whole range in about 35 s, typically found within 15 s
    (measured, FINDINGS §18).
- **Every path ends the same way, and only at Wireless debugging.** Before adb is asked to
  connect, the port must answer adb's opening message (CNXN) with STLS, which only the encrypted
  Wireless debugging server does; an unencrypted adb port (AUTH/CNXN) is refused. After
  connecting, the phone must be the one expected (`ro.serialno`), else adb disconnects. This
  greeting is the only adb protocol Phonestra speaks itself (one header each way, constants from
  AOSP, PROTOCOL.md §10); connecting stays adb's job, as the plan requires.
- **An endpoint connected by address counts as Wireless debugging** (adb names it `ip:port`,
  like the unencrypted `adb tcpip`): it is listed in Phones on Wi-Fi and preferred like the
  mDNS-named one.
- **Not done**: finding the phone at a new address (that would mean scanning the network for
  it), and anything for phones never connected over Wi-Fi or by cable from this Mac.

Also in 0.7.1, found the same day:
- **adb processes left behind.** Each quit left the device watcher's `adb track-devices` running
  (22 by then). It now runs under a small `sh` holding a pipe from Phonestra, which stops adb
  with KILL as soon as Phonestra is gone, even after a crash (TERM doesn't work: the app runs
  with TERM ignored and adb inherits that). The app also stops the watcher on quit, waiting at
  most 3 s, and no longer hands its log file to the programs it starts.
- **The pairing code in the log.** A failed `adb pair` was logged with its code. Command lines in
  logs and errors now show `******` for it.
- **Pairing window.** Pair is disabled after success (a second press only failed), and the
  message after pairing says whether the Mac can actually hear the phone, offering Connect by
  Address when it can't, instead of promising automatic connections.

## D-027 The phone's own screen, without DeX — Decided (2026-12-29)
Asked by you: "if I connect a Samsung phone can I also use it without DeX?", then "add this option".

- **Device › Show Phone Screen / Show DeX Desktop** (also in the menu-bar menu), saved; DeX stays
  the default. Changing it while connected reconnects on the same link (1–2 s). Going from
  DeX to the phone's screen, DeX's windows stay open on the phone.
- **What it is**: scrcpy's default mirroring. The server gets `display_id=0` and no
  `new_display`, so it streams the phone's own screen at the phone's resolution
  (PROTOCOL.md §2.3). It works with any Android phone, not only Samsungs with DeX.
- **What changes** in that mode:
  - The window is the phone's shape and follows its rotation; when the picture turns between
    portrait and landscape, the window keeps its longer side (`WindowGeometry.adapting`).
  - No DeX setting is touched (`mirror_built_in_display`), no startup gate, no display to
    remove at the end.
  - **Stop never closes, moves or tracks windows**: on display 0 they are the phone's own apps
    (`stop_windows`, unit-tested; without it a normal stop would `am stack remove` them).
  - Presets are greyed out; `set_preset`, the window list and window restore are refused.
  - The ⌥Tab switcher (for DeX windows) is off: ⌥Tab reaches the phone as Alt+Tab, Android's
    own recent apps. No app-info helper for it (the image clipboard helper still runs).
  - **H.264**, not H.265: every Android encoder does H.264 at a phone screen's size, while a weak
    H.265 encoder makes the server shrink the picture to its limits (the emulator's: 230x512
    instead of 1080x2400, FINDINGS §19). At 8 Mbit/s H.264 is plenty for a phone screen.
- **Same as DeX**: keyboard (UHID, on the main display), mouse, clipboard text and images,
  sound, drag-and-drop files, USB and Wi-Fi (including D-026), screen off while connected (the
  server keeps it off after a power key from the Mac), reconnect after a Wi-Fi drop.
- **Not done**: one app alone on its own phone-shaped display (scrcpy's `--new-display` with an
  app); on this Samsung a separate display without the DeX setting just copies the phone
  (FINDINGS §2), so it needs its own test first.

## D-028 Windows and Linux: one Rust app (option A), Windows first — Decided (2026-12-29)
Asked by you: "how hard would be to add a windows version?", for a personal Windows laptop; of
the two ways offered, "ok create a new PR for Option A".

- **One app for Windows and Linux**, in Rust, GTK4 + GStreamer, as the plan already had for
  Linux (`phonestra-gtk`). GStreamer decodes H.265 on Windows through the graphics card (D3D11),
  without Microsoft's paid HEVC extension, and decodes Opus itself. GTK4 and GStreamer also run
  on macOS, so most of the app can be developed and tested on the Mac against the real phone;
  a Windows VM on the Mac and your laptop do the Windows-only parts and the final round. The
  Mac keeps its native Swift app. **Windows first**, since that's the one you'll use.
- **Step 5a, the shared groundwork (this change):**
  - **The core builds, lints and passes its tests on Windows**: a `core-windows` CI job on
    `windows-latest` (with Git's line-ending conversion off), next to Linux and macOS. On the
    Mac, `cargo check --target x86_64-pc-windows-msvc` type-checks it.
  - **One exception to "std only"**: Microsoft's official `windows-sys` bindings, Windows-only
    (`[target.'cfg(windows)']`) and used in one module (`sys.rs`), for what std can't do there:
    - a **job object** that kills adb when Phonestra exits or crashes, the Windows counterpart
      of the Mac's `sh` wrapper (D-026). It allows silent breakaway, so the adb *server* that
      `adb track-devices` may start stays outside the job and outlives Phonestra, as on the
      Mac;
    - the system's **secure random generator** (`BCryptGenRandom`) for the QR pairing password,
      instead of `/dev/urandom`.
    The version is the one already in the lockfile (0.61, through other crates).
  - **No console windows**: every adb command starts with `CREATE_NO_WINDOW` on Windows (std's
    `creation_flags`), or a GUI app would flash one per command.
  - **Paths**: adb's known hosts in `%USERPROFILE%\.android` (adb's own rule), Android
    Studio's SDK in `%LOCALAPPDATA%\Android\Sdk`, the state folder `%LOCALAPPDATA%\Phonestra`.
  - **adb from Google on Windows and Linux too**: Platform-Tools 37.0.3 pinned for both
    (`manifest.toml`; SHA-1 and size checked against Google's `repository2-3.xml`). On Windows
    the two DLLs adb.exe needs are pinned and kept too, and the zip is unpacked with the
    `tar.exe` that ships with Windows 10 and later. Google builds Linux adb for x86-64 only;
    other Linux machines use the system's adb.
  - **MAC addresses** (D-026) are also read from Windows' `arp -a`.
- **Step 5a, a test on your laptop** (asked: "let's do the testing on windows... tell me what I
  need to install"): the `core-windows` job also builds a **Windows test zip** (CI artifact
  `phonestra-cli-windows`). It holds `phonestra-cli.exe` (static C runtime, so no Visual C++
  runtime needed), the server, the helper jar, the APK, the licences and the steps
  (`docs/checklists/windows-cli.md`). Nothing to install:
  - the CLI looks for the phone-side files next to itself first, and for adb also in the state
    folder;
  - a new `get-adb [--yes]` downloads the pinned Platform-Tools with curl (Windows 10 and later
    ship `curl.exe`) and installs it like the Mac app's download button (D-024, every SHA-256
    checked).
- **Step 1, the GTK app** (`crates/phonestra-gtk`, started 2026-12-30; asked: "ok merge and
  start the real app then"):
  - **Dependencies**, the approved GTK 4 and GStreamer bindings only: `gtk4` 0.11 (feature
    `v4_12`, so GTK 4.12 or later), `gstreamer` and `gstreamer-app` 0.25, sharing one GLib
    (0.22). The video widget, `gtk4paintablesink`, is a plugin of the system's GStreamer
    (Homebrew's has it), so the `gst-plugin-gtk4` crate isn't needed. Windows packaging may still
    bundle it (step 3).
  - **What it does**:
    - It finds the phone adb sees (`device::discover`, USB first) and starts a DeX session. When
      the session ends it looks again.
    - Closing the window stops the session, so the phone's settings come back. A session killed
      instead is repaired at the next connection, from the journal.
    - Video: `appsrc` with the core's Annex-B frames (each config packet put in front of the next
      frame) → `decodebin` → `videoconvert` → `gtk4paintablesink` with `sync=false`. decodebin
      picks D3D11 on Windows and VA-API or software on Linux. On the Mac, GStreamer's
      VideoToolbox decoder holds frames back for seconds on an idle desktop, so the app takes it
      out of decodebin's choice and decodes in software (`avdec_h265`, FINDINGS §22). A log line
      every 10 s gives the frames' delay through GStreamer, to catch a decoder like that on the
      other systems.
    - Keyboard: GDK's hardware keycode is the core's platform code (macOS virtual key codes on
      macOS, evdev + 8 on Linux). ⌘ is GDK's Meta on macOS; Linux uses Super. Windows codes come
      in step 3.
    - Mouse: positions as fractions of the letterboxed picture, buttons 1–3, 8 and 9, and scroll
      (wheel notches; 20 trackpad pixels per notch).
  - **Workspace**: it is a member. The core, Windows and Mac CI jobs, the release build and
    `scripts/test-linux.sh` pass `--exclude phonestra-gtk`, so they never need GTK. A `gtk-linux`
    job builds and tests it against Ubuntu's GTK 4 and GStreamer. The Mac app doesn't use it.
  - **State folder**: `resources::default_state_dir()`, moved from the CLI, so the CLI, this app
    and (on macOS) the Mac app share one journal.
  - **Development options**: `PHONESTRA_SNAPSHOT=<file.png>` saves the window's content 3 s
    after the first picture; `PHONESTRA_CLOSE_AFTER=<seconds>` closes the window as the user
    would; `PHONESTRA_DEBUG=1` turns on debug logging.
- **Windows keyboard and stoppable readers** (2026-12-30, while you were away; no phone needed):
  - **Keys.** GTK on Windows reports the virtual-key code (`gdk/win32/gdkevents-win32.c:1750`),
    which follows the layout. The app turns it into the key's scan code with
    `MapVirtualKeyW(vk, MAPVK_VK_TO_VSC_EX)` (`input::windows_scan_code`), so positions are
    right on any layout. The navigation and other extended keys come from a fixed table
    (`windows_fixed_scan_code`) instead: they don't depend on the layout, and `MapVirtualKeyW`
    can't tell them from the keypad. Windows CI measured `VK_LEFT` → 0x4B, keypad 4's code. A new `Platform::Windows` table maps scan codes to HID: an ordinary scan
    code equals its Linux evdev code, so it goes through the Linux table, and 20 extended keys
    (arrows, the navigation block, right Ctrl and Alt, the Windows and Menu keys, keypad Enter
    and /, Pause) get their evdev codes first. The Windows key is ⌘ (the phone's Meta), as on
    Linux. GDK on Windows never reports it in the modifier state
    (`gdk/win32/gdkkeys-win32.c:560-571`), so the app tracks it from key events. AltGr arrives
    as Ctrl+Alt: with a printable character it counts as neither, and the character is sent.
  - **Readers that always stop.** A session's video, control and sound readers and the
    helper's reader are `stoppable::StoppableReader`s. They end once the session's `halt` flag
    is set, by a stop or by the liveness check declaring the phone lost. On Windows they wait
    for data with `WSAPoll`, 250 ms at a time, and read only once it's there. That is not a
    socket read timeout, after which Microsoft calls a TCP socket "indeterminate". On macOS and
    Linux a shutdown already wakes a reader, so reads pass straight through. Before, after a
    silent drop a Windows stop could wait 120 s, and a lost session never ended.
  - `windows-sys` gets two more feature flags (`Win32_UI_Input_KeyboardAndMouse`,
    `Win32_Networking_WinSock`), still used only in `sys.rs`.
- **The Windows package** (2026-12-30; the zip you can run on your laptop):
  - **Built with MSYS2 UCRT64** (preinstalled on GitHub's Windows machines): its Rust (1.101),
    GTK 4.24.2 and GStreamer 1.28.10, the same versions as Homebrew's on the Mac. UCRT64 because
    GStreamer's GTK 4 sink (`gst-plugins-rs`) is built only there and for clang64; MSYS2's own
    Rust keeps one C runtime for everything. CI job `gtk-windows`, artifact `phonestra-windows`.
  - **Layout** (`scripts/package-windows.sh`): `bin/` has the app, the phone-side files and every
    DLL the app and its plugins load, found with `ldd`. `lib/gstreamer-1.0/` has only the 16
    plugins the app uses. The app points GStreamer there, with its registry in Phonestra's state
    folder and plugins loaded in-process (`GST_REGISTRY_FORK=no`).
  - **Licences**: GTK and GStreamer are LGPL and stay separate, replaceable DLLs. Every bundled
    package's licence is in `share/licenses/`, and `SOURCES.txt` lists each package's exact
    version and source. No FFmpeg, and no image loaders: GTK 4.24 draws its own icons, and the
    HEIF loader would have brought GPL encoders (x264, x265). The script stops the build if a
    bundled package is GPL-only, unless it's one of two **hard dependencies of MSYS2's GTK**:
    `jbigkit` (libjbig, GPL-2.0, linked by libtiff) and `lzo2` (GPL-2.0-or-later, linked by
    cairo). Windows loads them with GTK, so leaving them out would mean rebuilding libtiff and
    cairo. **Open, your decision for a release**: accept them (the package then contains two
    GPL libraries, with their sources listed; Phonestra's own code stays MIT), or rebuild those
    two libraries without them. The test build includes them, named in `SOURCES.txt`. Dual
    licences pass on their non-GPL option (freetype's FTL, zstd's BSD).
  - **Codec**: H.265 when a decoder exists (Direct3D 11/12 on the graphics card), else H.264,
    which Windows' Media Foundation decodes on every Windows 10/11 PC.
  - **Checks**: `PHONESTRA_SELFTEST=1` runs the packaged app's self-test from a copy outside
    MSYS2 with a bare PATH: elements, decoders, files; exit 2 = no decoder on this computer. A
    window snapshot follows. The app logs to `phonestra-gtk.log` in the state folder; the
    release build has no console window.
- **Next steps**, each its own change:
  1. the `phonestra-gtk` shell (step 1 above): window, GStreamer video, keyboard and mouse,
     developed on the Mac first;
  2. clipboard, sound, files, Wi-Fi windows, as on the Mac;
  3. Windows specifics: Windows-key and Alt+Tab capture (a low-level keyboard hook), a tray
     icon (GTK4 has none), packaging GTK and GStreamer with the app, the Samsung USB driver note,
     and reader threads that don't rely on a socket shutdown to wake up (on Windows it doesn't:
     FINDINGS §20);
  4. Linux specifics: the udev rule, AppImage (plan).

## D-029 DeX windows on Android 16 (One UI 8) — Decided (2026-12-29)
Found by you on a Galaxy S21 FE (One UI 8, Android 16): "in dex all apps always all full screen".

- **Cause**: the patched server asks for desktop mode only on Android 17: its `contentModeSwitch`
  needs SDK 37 (`third_party/scrcpy/scrcpy-5.0.1-pr7055.patch`). Below that, our display gets
  DeX's launcher and taskbar but no `Desk`, so every app opens full screen. Extending the patch
  to Android 16 is not an option: on this phone's Android 16, bit 17 of the virtual-display flags
  (`VIRTUAL_DISPLAY_FLAG_ALLOWS_CONTENT_MODE_SWITCH` on 17) has a different meaning, one of
  Samsung's own (FINDINGS §21).
- **Fix**: right after the display exists, below SDK 37, the core runs
  `cmd window set-display-windowing-mode -d <id> 5` (freeform) in one `adb shell` that also
  reads `ro.build.version.sdk` (`tasks::freeform_script`, ~0.2 s over USB). DeX then opens apps
  as windows with title bars (move, resize, minimise, maximise, close). Android 17 is left alone.
  If the command fails, apps open full screen as before (a warning in the log).
- **Nothing to undo**: Android keeps no settings for a virtual display; the next one starts full
  screen again (measured), and ours is removed at stop.
- **Bringing windows back** (D-023) on such a display: there is no `Desk` to wait for, and each
  window is its own root task. Per window, bottom first: `cmd activity display move-stack <task>
  <display>`, then `task resize` to its remembered bounds, or to the middle of the display (half
  its width, three quarters of its height) when it has none: Android would keep its
  phone-shaped bounds, partly off the display.
- **Also fixed (both Android versions)**:
  - DeX → phone screen → DeX lost the DeX windows: the phone-screen session was given them, kept
    nothing, and the next DeX session had nothing to restore. Now only a DeX session is given
    them, and a phone-screen session doesn't drop them.
  - Windows that couldn't be moved were reported as "closed on the phone" although they were
    still open on the phone's screen. The notice now tells them apart: "stayed on the phone's
    screen: open the app again to bring it here".

## D-010 App icon — Decided (placeholder, 2026-12-11)
Grey and orange, "a phone seen through a window frame". Source `assets/icon/phonestra.svg`
(variant A: graphite tile, light window, orange phone); `assets/icon/make-icns.sh` renders
`Phonestra.icns` and `phonestra-1024.png`, which are committed. Variants B (orange tile) and C
(orange window frame) are in `assets/icon/variants/`, with `preview.png` comparing them at
256/64/32 px. Swap by copying a variant over `phonestra.svg` and re-running the script.
