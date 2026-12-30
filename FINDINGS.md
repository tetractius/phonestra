# Phase 0 findings

Status: **complete for Phase 0** (2026-12-11). Phase 1 corrections and results are marked
**[Phase 1]**; §11 holds the new measurements. The verdict and the open items, each with the phase that
settles it, are in §10. The Linux check is deferred (§7, D-014).
Raw data: `phase0/out/<step>/` (gitignored; recordings can contain notifications, don't commit them).
Device: SM-S928B, Android 17 / One UI 9.0 (not 8.5 as planned), scrcpy 5.0.1, USB unless stated, Mac M4 Max / macOS 26.7.3.

## 1. Name
"phonestra" is free on GitHub (repos, users/orgs), crates.io (all four crate names) and
Homebrew (formulae + casks). Near-misses only: `phonestrap`, `phonestrations`.

## 2. Virtual display and DeX

Measured 2026-12-11 over USB (`phase0/10-presets.sh`; 25 s per run; fps = scrcpy `--print-fps`
over the ~11 s the spike animation ran fullscreen, `--max-fps=120`, no input, so 60 fps is the
idle rate; see the frame-rate note below). Every run: home activity = DeX `SecondaryLauncher`,
Settings opened maximized, display torn down on exit.

| Preset | dpi | smallest width | Look (Settings, launcher) | HEVC fps (min/median) | H.264 fps |
|---|---|---|---|---|---|
| 1920x1200 | 160 | 1200 dp | tiny text in a window that fits the 14" screen | 59 / 60 | – |
| 1920x1200 | **200** | 960 dp | **≈ macOS point sizes when the window fills the screen** | 58 / 60 | 58 / 60 |
| 1920x1200 | 240 | 800 dp | large, roomy two-pane | 60 / 60 | – |
| 1920x1080 | 160 | 1080 dp | tiny | 59 / 60 | – |
| 1920x1080 | **200** | 864 dp | ≈ macOS sizes | 59 / 60 | – |
| 1920x1080 | 240 | 720 dp | large | 59 / 60 | – |
| 1280x720 | **160** | 720 dp | cramped but tablet (two-pane) layouts | 60 / 60 | – |
| 1280x720 | 213 | 541 dp | **below 600 dp: apps switch to phone (single-pane) layouts** | 59 / 60 | – |
| 3840x2160 | 320 | 1080 dp | same geometry as 1080p/160, unreadably small in a laptop window | 60 / 60 | – |
| 3840x2160 | **400** | 864 dp | same geometry as 1080p/200 at 2× sharpness | 59 / 60 | 59 / 60 |
| 3840x2160 | 480 | 720 dp | same geometry as 720p/160 | 59 / 60 | – |

**Recommended densities**: 1920x1200/**200** (default), 1920x1080/**200**, 1280x720/**160**,
3840x2160/**400**. Reasoning: a 16:10 window filling the 14" MacBook screen (1512x982 pt) is
≈ 1470 pt wide, i.e. 0.76 pt per video pixel; at 200 dpi one Android dp = 1.25 px ≈ 0.95 pt, so
DeX text matches macOS text. Keep smallest width ≥ 600 dp (tablet layouts), which rules out
720p above ~190 dpi. Confirmed by eye: you rated 1920x1200/200 "fine" (`25-windows.sh`).

Caveats: the test animation is visually simple (black, one moving bar, text), so these fps say
the encoder keeps up at every resolution, not that 4K stays sharp at the default 8 Mbps bitrate.
Resolution, not content, bounds a hardware encoder's frame rate; bitrate needs a feel check
with real content (video, scrolling).

What a scrcpy virtual display gets on One UI 9.0:
- **DeX launcher + taskbar: yes.** The display's home activity is
  `com.sec.android.app.launcher/com.honeyspace.dexservice.SecondaryLauncher`; the frame shows
  desktop icons and a DeX taskbar (navigation, search, app drawer, status icons, clock).
- **Windows: not with the stock 5.0.1 server; yes with upstream PR #7055 + mirroring off.**
  - Stock server: the display gets the DeX launcher/taskbar, but every app opens maximized,
    recents is empty, the taskbar shows no running apps (confirmed by you in `20-input.sh`).
    Forcing `--windowingMode 5` gives a frameless window. Cause (upstream PR #7055, merged
    2026-12-10, after 5.0.1): Android 17 only creates desktop "desks" on displays flagged
    `ALLOWS_CONTENT_MODE_SWITCH`; scrcpy sets `SHOULD_SHOW_SYSTEM_DECORATIONS` + `OWN_CONTENT_ONLY`
    (`NewDisplayCapture.java:213-222`), which exclude it.
  - Dead ends: DeX quick-settings tile ("Wireless DeX: No compatible display found"),
    `force_desktop_mode_on_external_displays=1` (no effect without reboot), overlay display
    (`overlay_display_devices`): mirrors the phone, shell may not start apps on it.
  - **Works**: server 5.0.1 + PR #7055 (`third_party/scrcpy/build-server.sh`) **and**
    `settings put secure mirror_built_in_display 0` (Android's "Mirror built-in display" for
    external displays; this phone had 1). The display then hosts DeX `SecondaryLauncher`, Notes
    and My Files open as `freeform` windows with title bars (minimize/maximize/fullscreen/close),
    overlapping, and the taskbar shows them as running. With the patch but mirroring on, the
    display just mirrors the phone.
  - **Confirmed by you** (`25-windows.sh`, 1920x1200/200, both `--mouse=sdk` and `--mouse=uhid`):
    apps open as windows with title bars; drag, resize, minimize, maximize and close all work; the
    taskbar shows running apps; 200 dpi reads "fine". Android counted 4 and 8 `freeform` tasks
    in the two runs. Alt+Tab and right-click: see §4.
  - **Injected mouse events drive title bars** (`26-auto-windows.sh`): `input mouse draganddrop`
    on the Notes caption moved the window by exactly the commanded (−300, +150) px (bounds
    441,131–1479,911 → 141,281–1179,1061). A touch swipe did not. So scrcpy-style sdk (absolute)
    mouse injection is enough for window management; a UHID mouse with pointer capture is not required.
- **Live preset switching without restart works, but not with `wm size`** **[Phase 1
  correction]**.
  - Phase 0 (`26-auto-windows.sh`) saw `wm size 1920x1080 -d <id>` switch the stream to
    1920x1080, with the Notes window surviving, and called that a success.
  - Looking at the picture in Phase 1 showed it was wrong. `wm size` only overrides the
    display's *logical* size; the virtual display's buffer stays 1920x1200. The 1080-line stream
    showed a black band at the top and **the DeX taskbar cut off**.
  - **The fix**, now in the core (D-012 revised): start the display as a *flex* display
    (`flex_display=true`). A preset switch is then `wm density <dpi> -d <id>` plus the protocol's
    RESIZE_DISPLAY message, which really resizes the display (PROTOCOL.md §7).
  - Verified on the phone: the full desktop and taskbar at 1920x1080 and back, windows survive,
    the switch takes ~1 s.
- **Frame rate: 60 fps when nobody is using it, up to 120 fps while you use it** (corrects an
  earlier "fixed at 60 Hz"). `dumpsys display` lists one mode for the virtual display,
  `fps=60.0`, but that is not a cap.
  - The unattended runs had no input and stayed at 60 fps: the table above and §5.
  - The sessions where you were using mouse and keyboard ran at 110–120 fps for long
    stretches: `25-windows` (≈ 50 s at 117–122 fps) and `60-wireless` (median 111–117 fps).
  - Likely cause: virtual displays are composed in step with the phone's own panel, and One UI
    raises the panel to 120 Hz on input.
  - **[Phase 1]** It is not only input. With no input at all, every `KEYCODE_WAKEUP`, activity
    start, window change or display resize was followed by ~3–4 s at 120 fps, then 60 again,
    even with the test animation running at 120 app fps. One UI's refresh-rate policy boosts on
    events and settles to 60.
  - Consequence: the core, the decoders and the bitrate must budget for 120 fps. `max_fps`
    becomes a per-transport setting.
- **DeX "desk" race [Phase 1]**: right after a new display appears, DeX takes ~0.4 s to create
  its `Desk` container. An activity started before that is moved into `MinimizedDesk_N` and
  stopped ~3 s later (the CLI's `--launch` waits for the desk). Users won't hit this, since they
  start apps from the DeX launcher.
- Samsung's own external-display density is `screen_zoom_on_external_desktop_display=160`.
- Teardown is clean: scrcpy's display (`uniqueId virtual:com.android.shell,2000,scrcpy,…`) is
  present during the session and gone 1 s after exit, every run.

## 3. Encoders (phone)
Hardware: `c2.qti.avc.encoder` (H.264), `c2.qti.hevc.encoder` (+ `.cq`, `.hdr` variants).
Software only: AV1, VP8, VP9. Audio: Opus, AAC, FLAC (all software).
scrcpy 5.0.1 on the Mac decodes with VideoToolbox + Metal by default.

## 4. Input (20-input.sh, your answers + logs)
| Keyboard / mouse | Typing | Shortcuts | Pointer | On-screen kbd |
|---|---|---|---|---|
| sdk / sdk | ok for the test string; **`∞` rejected** ("Could not inject char u+221e") | ok | fine | no |
| sdk / uhid | **`£` rejected** ("Could not inject char u+00a3", 15×) | ok | fine | no |
| uhid / sdk | all keys arrive, but **phone layout is US**: Shift+3 gives `#` not `£` | ok | all fine | no |
| uhid / uhid | as above | ok | fine (pointer captured) | no |
- sdk keyboard = scrcpy injects characters via Android's virtual key map: layout-independent
  but cannot produce characters missing from that map (£, ∞, …).
- uhid keyboard = physical keyboard to Android; characters come from the layout chosen *on the
  phone* for that device. Needs English (UK) set there; Mac UK vs PC UK differences (`@`/`"`,
  `#`) still to check (`25-windows.sh` step 6). Our client names the UHID device itself
  (scrcpy's UHID_CREATE carries name/vendor/product from the client), so a stable name lets the
  phone remember the layout.
- Pointer feel: no complaints in any mode; no double cursor reported.
- **UK layout: not solved yet.** In `25-windows.sh` the uhid keyboard still produced only US
  characters. The layout setting for scrcpy's UHID keyboard was not set or not found on the
  phone. The Mac-UK vs PC-UK differences (`@`/`"`, `#`, `§`/`` ` ``) are therefore still
  unmeasured. Phase 2 work: find where One UI 9 lists the layout for a UHID keyboard (it may
  only appear while the device exists, i.e. during a session), and decide between
  - uhid plus a phone-side layout, or
  - sdk text injection with a fallback for characters missing from the virtual key map.
- **Right-click with the sdk mouse is BACK, by scrcpy's default, not a bug in DeX.** For the
  SDK mouse, scrcpy's client maps right/middle/4th/5th click to BACK/HOME/APP_SWITCH/
  notifications and forwards clicks only with Shift held (`app/src/cli.c:3185-3206`; documented
  as "'bhsn:++++' for SDK mouse", `cli.c:599-600`). The uhid mouse forwards all clicks, which is
  why right-click worked there. Phonestra's client forwards real buttons in both modes.
- **Alt+Tab (Option+Tab on the Mac) did nothing** with the uhid keyboard, with either mouse;
  Ctrl+Tab didn't either. Cmd+Tab never reaches the app: macOS takes it before scrcpy
  (Phonestra's CGEventTap can pass it through). The taskbar does list running apps. You didn't
  say whether Recents (`|||`) listed the windows this time. Two possible causes:
  - DeX may bind its switcher only for the default display.
  - The UHID keyboard may not be associated with the virtual display.
  Phase 2: compare `input -d <id> keycombination KEYCODE_ALT_LEFT KEYCODE_TAB` with the UHID
  keyboard. Fallback: a Phonestra shortcut that injects `KEYCODE_APP_SWITCH` on the display.


## 5. Power and audio
Setup (S2–S4 re-run windowless, fps from the recording): phone woken first, then `stay_on_while_plugged_in=0` and a 30 s screen timeout so USB power
alone doesn't keep it awake (as on Wi-Fi/battery); both restored afterwards.
| Case | scrcpy options | Phone over 90 s | DeX stream |
|---|---|---|---|
| S1 | `--turn-screen-off --stay-awake --keep-active` | Awake throughout (5/5 probes) | 60 fps median, min 45 |
| S2 | `--turn-screen-off` only | Awake, then **Dozing** | 60 fps for ~9 s, then **0 fps** (frozen) until woken |
| S3 | `--turn-screen-off --keep-active` | Awake throughout | **60 fps steady for 100 s** |
| S4 | `cmd display power-off 0` + `--keep-active` | Awake throughout | 60 fps steady |
| audio | opus, `--audio-source=output` and `=playback` | heard on the Mac with both, **no lag vs video** noticed (you) | – |

Hard facts from the source and the runs:
- **scrcpy never wakes the phone for a `--new-display` session**: power-on at start only applies
  to display 0 (`Controller.java:231`). `--keep-active` only calls `userActivity` every 4 s
  (`Controller.java:78`, `:251-257`; `Device.java:90-92`), which keeps an awake phone awake but
  does not wake a sleeping one. When the phone dozes, the virtual display stops producing frames
  (0 fps) until it is woken. **Phonestra must send a wake-up itself at session start** (and on
  reconnect), then turn the main screen off.
- **`--keep-active` alone is the Wi-Fi/battery answer**: with stay-awake off and a 30 s timeout,
  screen-off + keep-active kept DeX at 60 fps. Without it the phone dozes within ~10 s of screen-off.
  The Wi-Fi run confirmed it for real (§8):
  - You unplugged the phone at 14:19:46 and it went to sleep at 14:20:16, exactly the 30 s
    timeout (phone event log). The stream froze, and every run after that showed 0 fps until
    you replugged it.
  - scrcpy's `--stay-awake` cannot help on battery: it only sets `stay_on_while_plugged_in`
    (`CleanUp.java:65-68`).
  - In the TLS runs the phone stayed awake on battery for 2+ minutes while you were typing in
    DeX. That is consistent with input on the virtual display counting as user activity. Video
    playing in DeX with no input does not count.
- Android's display state stays `ON` under scrcpy's screen-off (it cuts panel power below the
  power manager), so "is the panel dark" is not observable via dumpsys; confirm by eye once.
- One UI 9 has `cmd display power-off <id>` and `power-reset <id>` (no `power-on`).
- The phone's own setting `stay_on_while_plugged_in=15` already keeps it awake on any power source;
  on Wi-Fi/battery, keep-awake is entirely up to us.
- When the client dies (even SIGKILL), the server still removes the virtual display (0 left after).

## 6. Clipboard
1. **scrcpy's clipboard is text-only (confirmed in source).** `server/.../wrappers/ClipboardManager.java:26-31`
   reads only `getItemAt(0).getText()`; `:34-37` writes only `ClipData.newPlainText`.
   An image clip therefore reads as `null` text and is ignored.
2. **Shell-user process reads clips, including image URIs and their bytes** (automated, phone
   unlocked): the `app_process` dumper (scrcpy's `FakeContext`) sees text clips and image clips
   (`mimes=[image/png]`, `uri=content://…`, `text=null`, which is why scrcpy ignores them);
   `content read --uri` as shell then gets the bytes through the clipboard's URI grant
   (42,801 bytes, identical to the PNG sent from the Mac).
   - **Gallery "Copy" works the same way** (`40-clipboard.sh`, 2 images). The clip is `image/jpeg`
     with an empty label and a MediaStore URI (`content://media/external/images/media/<id>`).
     `content read` returned the **original file**: a 4000x3000 camera JPEG of 3.1 MB / 1.9 MB.
     **It includes full EXIF, GPS location included.** Phone→Mac image sync would carry the
     location to anything you paste into on the Mac. Phase 3 decides whether to strip metadata
     or downscale, with a setting.
   - Not covered:
     - Chrome "Copy image": no new clip appeared, so it is unknown whether it reached the
       clipboard.
     - A screenshot (PNG): the "screenshot" step copied a second Gallery photo instead.
     Both move to Phase 3.
   - **While the phone is locked, the clipboard returns no clip at all** (text or image, no log
     line): sync pauses while locked.
   - Samsung exposes a second clipboard service, `semclipboard`; scrcpy already patches its context
     for it (`FakeContext.java:111-115`, issues #6224/#6523). `dumpsys clipboard` prints nothing as shell.
3. **Computer→phone mechanics work without any Activity or service**: shell `content write` into
   the spike APK's provider + `content call … setClip` sets an `image/png` clip with our own URI
   (writes and calls restricted to the shell uid in code). Echo detection can key on our provider's
   authority.
4. **Pasting that image into apps: failed in all three, but the test was confounded, so the
   question is still open.** You saw nothing in the Samsung Keyboard clipboard panel, Gmail or
   Samsung Notes.
   - The clipboard watcher shows our `image/png` clip being **replaced 29 s later by an empty
     text clip**, and again later. The scrcpy log shows "Device clipboard set" twice.
   - The cause is scrcpy's client: on Ctrl+V it first copies the computer's clipboard *text* to
     the phone, then injects Ctrl+V (`app/src/input_manager.c:681-695`). The Mac's clipboard had
     no text, so the phone received empty text, and Notes/Gmail pasted that.
   - The Samsung Keyboard panel result is unexplained. It may show only items Samsung's own
     `semclipboard` history recorded.
   - Re-test (≈ 1 min, needs you): set the clip, then paste **on the phone's own screen**
     (long-press > Paste) with no scrcpy session running.
   - Phonestra's client owns Ctrl/Cmd+V, so it will push text *or* images before injecting the
     paste. This scrcpy behaviour does not carry over.

## 7. Linux — deferred (no Ubuntu machine at hand, 2026-12-11)
Not verified in Phase 0: stock scrcpy showing DeX on Linux, VA-API HEVC/H.264 decode (`vainfo`),
GStreamer `va`/`gtk4paintablesink` elements, Wayland shortcut inhibition and clipboard behaviour.
`phase0/50-linux-check.sh` is ready; run it before Phase 5 starts. Phase 5 must not begin on
assumptions. The phone side is OS-independent: everything in §2–§6 holds for a Linux client too.
**[Phase 1]** `scripts/test-linux.sh --device` checks what can be checked from the Mac:
- `phonestra-core` and `phonestra-cli` build, lint clean and pass their tests on aarch64 Linux
  (Debian bookworm container, Rust 1.100.1);
- the Linux CLI streamed from the phone through the Mac's adb server, over the forward tunnel:
  1920x1200 HEVC, ~100 fps, clean stop.

## 8. Wireless (60-wireless.sh, stock 5.0.1 server, 1920x1200/200, HEVC 8 Mbps, `--max-fps=120`)
fps = median of the last ~27 one-second samples. "Skipped" = frames decoded but replaced before
they were shown, summed over the run: a rough jitter measure (USB baseline: 70 in a 246 s session).

| Run | adb transport | `--video-buffer` | fps median | skipped | Your feel |
|---|---|---|---|---|---|
| A | `adb tcpip` 5555 (`scrcpy --tcpip`) | 0 | 111 | 57 | "a bit of latency in the moving bar"; first run: "occasional stutter, latency fine" |
| A | tcpip | 30, 50; C2 forward | 0 | – | **invalid: phone asleep** (unplugged, 30 s timeout, §5) |
| B | Wireless debugging (TLS) | 0 | 115 | 85 | "a bit of latency, just a bit of stutter" |
| B | TLS | 30 | 117 | 46 | same |
| B | TLS | 50 | 57¹ | 41 | "same, maybe a bit better" |

¹ The B 50 ms run fell in its second half while you were typing. The window you typed in
probably covered the animation, and fps counts only frames that changed.

- **Both Wi-Fi modes carry DeX** at 1920x1200 and ~115 fps on your network; bandwidth is not a
  problem.
- **Jitter buffer**: 30 ms roughly halves the skipped frames (85 → 46); 50 ms adds little (41).
  The difference you felt was small. Proposed for Phase 4b: Wi-Fi default 30 ms, adjustable;
  USB 0 ms.
- **Identity (C1)**: the phone appeared as two serials at once in both modes:
  - USB serial plus `<ip>:5555`;
  - USB serial plus `adb-<serial>-<suffix>._adb-tls-connect._tcp`.
  `ro.serialno` matched every time, so deduping by it (D-005) works.
- **Pairing (B)**: `adb pair <ip:port> <code>` succeeded on the second try. The first try failed
  with "protocol fault (couldn't read status length)", so the UI needs a retry. After pairing,
  mDNS auto-connect was immediate (0 s). Paired TLS services drop out of `adb mdns services`
  once connected.
- **Security**:
  - **tcpip mode is unencrypted.** Video and input cross your LAN in the clear, and port 5555
    stays open until `adb usb` or a reboot. Connecting still needs an authorised adb key. The
    script closed it again, and `service.adb.tcp.port` is 0 now. Recommendation for 4b:
    Wireless debugging (TLS) only.
  - **Another device on your network advertises an open adb port** (`_adb._tcp`). Discovery
    must only offer paired TLS services whose `ro.serialno` is known, and never auto-connect to
    `_adb._tcp`.
- **Forward tunnel over Wi-Fi (C2): not verified.** It ran while the phone was asleep. The core
  implements both directions anyway (D-006). **[Phase 1]** The forward tunnel works over USB,
  and from the Linux container through the Mac's adb server. Over Wi-Fi it comes in Phase 4b.
- **Locked phone (C3): blank window, but confounded.** After the power button the phone was
  Dozing (always-on display) with the keyguard showing. So C3 repeated the "no wake, no frames"
  case (§5). It doesn't show what DeX on the virtual display does when the phone is **awake on
  its lock screen**, which is what Phonestra will produce, since it wakes the phone. That is a
  Phase 4b probe, with the PR #7055 server.
- **Restart with `--no-vd-destroy-content` (C4): windows did not come back.**
  - The tasks (Gallery and the spike animation) moved to the phone's main display, at the
    bottom of its stack: alive but not visible. That is what you saw as "gone everywhere".
  - The new virtual display started with just the DeX launcher.
  - This build's `am` offers `display move-stack <stackId> <displayId>` (untested), which could
    move them back. That's for Phase 4b.
  - Preset switches don't restart the session (D-012), so this only matters for reconnects.

## 9. Gotchas
- **Window-manager display leak (any server): cause found and fixed [Phase 1]**.
  - Opening *Settings* on the virtual display left an empty display object in WM/AM after the
    session; DisplayManager was clean. On fresh sessions: nothing open → clean, Notes → clean,
    Settings → leaked. 13 had accumulated (ids 7, 11–23) before a reboot cleared them.
  - It happens with the PR #7055 server too.
  - **Cause**: Android reuses the *existing* Settings task from the phone and moves it onto our
    display, inside a DeX `Desk`. Being an old task, it isn't destroyed with the display, and the
    Desk keeps the display object alive.
  - **Fix**: just before stopping, the core removes the display's non-home root tasks
    (`am stack list` → `am stack remove`). After that, a Settings session leaves nothing behind,
    and the removal also released the older leaked displays (6, 7, 32) without a reboot. Stop
    takes ~0.3 s longer.
- `screencap -d <id>` rejects scrcpy's virtual display ids ("Display Id '6' is not valid");
  use frames from a recording instead (that's what the scripts do).
- `pm list packages` as shell errors on secondary users (Secure Folder / work profile ids 11, 150);
  pass `--user 0`.
- scrcpy's shortcut modifier defaults to Alt/Cmd and would eat DeX shortcuts; the scripts use
  `--shortcut-mod=rctrl`. Our own client has no such conflict.
- **Ctrl+V in a scrcpy window overwrites the phone's clipboard** with the Mac's text, empty text
  included (§6.4). Any clipboard test run through scrcpy must avoid Ctrl+V.
- **"Stay awake" was switched off on the phone at 14:18:19 from the Settings app** (Developer
  options; the settings history names `com.android.settings`). That was after the scripts had
  put it back to 15 at 14:14:29, so it was probably flipped while you enabled Wireless
  debugging. It is still 0. I left it alone: switch it back on if that wasn't intended.
- Wireless debugging is still on and the Mac is paired. One UI normally turns it off when the
  phone leaves that Wi-Fi network.
- Phone event log (`adb logcat -b events`: `screen_toggled`, `power_sleep_requested`,
  `battery_status`, `wm_set_keyguard_shown`) is the reliable way to explain a frozen stream after
  the fact. Phonestra's diagnostics should collect it.

## 10. Verdict and what Phase 1 inherits

**Feasible.** The phone side does everything the plan needs, with one change to Architecture §1
(D-013: server 5.0.1 + PR #7055, and `mirror_built_in_display=0` per session):
- DeX with real windows;
- live preset switching;
- keyboard and mouse control;
- audio;
- clipboard reads, text and images;
- Wi-Fi, including keeping the phone awake on battery.

Inputs to Phase 1 (PROTOCOL.md and the core API):
- The stream can change size mid-session (preset switch, D-012). The core must handle the
  session/config packets for that.
- Frame rate runs from 60 to 120 fps. Budget for 120.
- Tunnel direction is an enum, with both directions tested.
- Device identity is `ro.serialno` (D-005).
- The session start sequence:
  1. wake the phone (`KEYCODE_WAKEUP`);
  2. set `mirror_built_in_display=0`;
  3. start the server with keep-active, and on Wi-Fi with screen-off;
  4. restore everything at the end.
- Mouse buttons are forwarded as real clicks.
- The client owns paste.

Open items, each with the phase that settles it:
| Item | Why open | Settled in |
|---|---|---|
| Image paste computer→phone into Samsung Keyboard, Notes, Gmail | test confounded by scrcpy's Ctrl+V (§6.4) | 1-min manual re-test before Phase 3 |
| Chrome image and screenshot clips; EXIF/GPS policy | not covered (§6.2) | Phase 3 |
| UK layout via uhid; Mac-UK vs PC-UK | layout not set on the phone (§4) | Phase 2 |
| Alt+Tab / app switcher | did nothing (§4) | Phase 2 |
| ~~60 vs 120 fps mechanism~~ | **[Phase 1]** answered: event-driven boost to 120 for ~3–4 s, else 60 (§2) | done |
| Forward tunnel over Wi-Fi | **[Phase 1]** works over USB and from Linux; Wi-Fi still untested (§8) | Phase 4b |
| Lock screen on the virtual display with the phone awake; bringing windows back after a reconnect | confounded / untested (§8 C3, C4) | Phase 4b |
| ~~WM display leak with Settings~~ | **[Phase 1]** cause found, fixed in the core (§9) | done |
| Linux GUI, decode, Wayland | no machine (§7). The core and CLI are verified on Linux in a container | before Phase 5 |
| ~~"Complete action using … Just once / Always" chooser on the DeX desktop~~ | **[Phase 1]** cause found. System UI sometimes starts the desktop's home (`SECONDARY_HOME`) without naming an app, and a phone with a **Work profile** offers a second candidate, so Android asks. Choosing One UI Home → Always once fixes it for good (done on this phone over adb on 2026-12-11; reversible in Settings › Apps › Default apps) | done (documented in the checklist) |

## 11. Phase 1 measurements (USB, 1920x1200/200, HEVC 8 Mbps, phone unlocked)
| What | Result |
|---|---|
| Connect (CLI or app → first config) | 0.76–1.04 s. The server jar is pushed only when the phone's cached copy is stale (PROTOCOL.md §2.1) |
| Frame rate | 60 fps steady with a moving test animation; 120 fps for ~3–4 s after any event (§2) |
| Live preset switch (RESIZE_DISPLAY) | new config ~1 s after the request; correct picture; windows survive |
| Decode error → recovery | the app asks for a key frame (RESET_VIDEO); a new config arrives ~0.2 s later, instead of waiting up to 10 s for the encoder's next I-frame |
| FFI frame path (D-019) | Swift's `onVideoFrame` (UniFFI copy + sample buffer + enqueue) averages 50–80 µs per frame, max ~9 ms on the first key frame. No zero-copy C path is needed |
| Stop | 0.35–0.7 s; the display is gone 0.3–0.7 s after a stop or a `kill -9`; settings restored (`repair` after a crash) |
| Release app | 823 KB zip; ad-hoc signed, hardened runtime |
| Install (v0.1.0 zip + fixed installer) | installs, creates "Phonestra Local Signing", signs **with no keychain prompt** (`-T /usr/bin/codesign`); designated requirement = `identifier "io.filtri.phonestra" and certificate root = H"…"`, stable across updates; app connects |
| Bugs found by the end-to-end run, fixed in 0.1.1 | (1) the installer stopped silently before creating the certificate (`tr \| head` under `pipefail`); (2) quitting with the window open exited before the core had restored `mirror_built_in_display` (the journal repaired it). The app now waits for the core's stop |


## 12. Phase 2 measurements (keyboard, mouse, text clipboard; USB, One UI 9)
| What | Result |
|---|---|
| Typing through the Mac app (synthetic Mac key events → app → core → UHID) | `Hello, World! @ # £ " ~ \| \ ` ¬ €` arrived on the phone **exactly**, phone layout English (UK) |
| Same text with the layout Android picks by itself | `Hello, World! " \ # @ \| \| \ ` ~`: a US layout reading UK combinations. Android 17 takes a new keyboard's layout from the on-screen keyboard's language (SwiftKey en-US here). Fixed per device with a shell helper (D-020) |
| Mouse click | lands on the exact pixel (`raw=900,152`). Hover arrives as a mouse; a left click as a finger touch (PROTOCOL.md §6.3) |
| Mac → phone paste (⌘V) | the copied text was pasted, with no ACK wait (the server keeps control messages in order) |
| Phone → Mac | phone clipboard text reaches NSPasteboard |
| Clipboard echo | One UI 9 sends our own SET text back and may report one change twice; the core drops both |
| ⌘ held before the window had focus | ⌘V still pastes: the core reconciles modifiers with each event's flags |
| Teardown with the keyboard | clean; no keyboard or display left; settings restored |
| **Your first hands-on run (0.2.0)** | typing and the rest "better"; four issues, below |
| Option+Tab (Alt+Tab) | arrives correctly: the phone logs `KEY_GESTURE_TYPE_RECENT_APPS_SWITCHER` for our display. But **One UI 9 shows no switcher**, neither on the DeX display nor on the phone's own screen (both captured while Alt was held). **`KEYCODE_APP_SWITCH` does work there**: it opens DeX's window overview (thumbnails, "Close all windows"). 0.2.2 sends that for ⌥Tab. **But the overview never closes by itself on this display** (your test: "sticks on top"). It is the launcher's `com.android.quickstep.RecentsActivity`; Back, Esc, Home, APP_SWITCH and even picking a window leave it up. Only `am stack remove <its root task>` closes it. 0.2.3 does that after a click, on Esc, or on a second ⌥Tab (tested). **Your next test**: that overview is a *desktop* overview, not an app switcher ("a desktop switcher is taking over the app switcher"). So from 0.2.4: **⌥Tab / ⇧⌥Tab = Phonestra's own app switcher**. Tab presses while ⌥ is held are counted; releasing ⌥ brings that window to the front. Order comes from the window manager, front first. It works by starting the app's launcher activity, which brings its existing task forward; `am stack move-task` does not reorder DeX windows. **⌃⌥Tab = the desktop overview**, auto-closed. AppKit swallows ⌃Tab for focus navigation, so the app catches it with a key monitor. All tested on the phone |
| A lone ⌘ tap | in Phase 0 (⌘ → Meta) it opened the DeX app drawer with search. With ⌘ → Ctrl it stopped. **A Meta tap triggers `KEY_GESTURE_TYPE_ALL_APPS` on our display** (measured, the drawer appears). 0.2.2 sends a Meta tap when ⌘ is pressed and released alone; ⌘+key and ⌘-click stay Ctrl |
| Closing an app | **Alt+F4** closes the focused app on DeX (measured; Ctrl+Q, Meta+Q, Ctrl+W and Meta+Ctrl+W don't). Phonestra 0.2.1 maps **⌘⌥Q → Alt+F4**; ⌘Q still quits Phonestra |
| "Instruments.app is damaged" on the Mac | caused by **Phonestra's Services menu**: a macOS Service from Xcode's Instruments (the copy in a Bazel output folder, hence "damaged") matched a key you pressed. The Mac log shows Phonestra invoking it. 0.2.1 has no Services menu |
| Some app windows are black | most likely apps that mark their windows **secure** (`FLAG_SECURE`: banking, authenticators, messengers with "screen security"). Android never lets a shell-created display capture them, which scrcpy documents too. The test: on the phone itself, a screenshot of that app is refused or black. In Signal it's Settings › Privacy › Screen security |
| First frame of a session | for an instant (the first frame only), the stream can show the phone's own screen before DeX takes over the display. Only visible in recordings; noted for Phase 4 (privacy) |
| Not tried on the phone yet (unit tests only) | scroll feel and direction, right/middle/back/forward buttons, Caps Lock sync, Alt+Tab. These are items 4, 2, 10 and 11 of `docs/checklists/phase-2.md`, which need your hands |

**Phase 2 accepted (2026-12-12)** after hands-on use of 0.2.0–0.2.4: typing including `£` via
the British input source, ⌘-shortcuts, browser tabs (⌘W), the app drawer (lone ⌘), app
switching (⌥Tab), closing apps (⌘⌥Q). Your wish for later: an ⌥Tab switcher that *shows* the
app icons while cycling. It is possible, and goes into Phase 4 using the Phase 3 phone helper
for app names and icons.

## 13. Phase 3 measurements (image clipboard; USB, One UI 9)
| What | Result |
|---|---|
| Another app pasting an image from **our** provider (FINDINGS §6.4's open question) | **works**: `PasteTestActivity`, a different uid, read the URI through the clipboard grant; the SHA-256 matched |
| Mac → phone through the app (⌘V into the test activity) | byte-identical (PNG, SHA-256 matched); an image copied *before* connecting is sent on the first ⌘V |
| Phone → Mac through the app | byte-identical on NSPasteboard (PNG); location data removed when present (setting, on by default) |
| Timing | helper ready 0.6–1 s after the session starts (≈ 6 s on the first install, Play Protect scan); first image ≈ 350–400 ms, then 25–60 ms; a 15 MB image ≈ 136 ms |
| Echo / duplicates | none: our own sets don't come back; One UI's double report of a change is collapsed |
| Size cap | a 21.6 MB phone image is skipped with a warning (cap 20 MB) |
| APK lifecycle | installed on first use; skipped when current; updated; downgrade or different key → uninstall and install |
| Keyboard layout | the helper sets "Phonestra Keyboard" to the app's Phone Layout (US/UK) at session start and on change; no visit to phone Settings needed |
| Not tested yet by hand | pasting into real apps (Samsung Notes, Gmail), and copying from the DeX Gallery into Preview: `docs/checklists/phase-3.md` |

**Phase 3 accepted (2026-12-12)**: "it works great". You tested by hand: a Mac screenshot pasted
into DeX apps, and a phone image pasted on the Mac.

## 14. Phase 4 measurements (everyday use; USB, One UI 9)
| What | Result |
|---|---|
| `adb track-devices -l` framing | 4 lowercase hex digits for the length, then `devices -l` lines with no header; an empty list is `0000` |
| `adb kill-server` during a watch | end seen after 34 ms; the watcher restarts the server after 0.5 s; USB goes offline → authorizing → offline → ready in about 1 s |
| Wi-Fi endpoint | a fresh adb server adds the phone's paired Wireless-debugging endpoint by mDNS by itself. It is grouped under the same phone; USB stays preferred |
| `adb -s <usb> reconnect` | the USB transport goes offline, then disappears until the adb server restarts (adb's own behaviour) |
| Auto-connect through the app | launch with the phone plugged in → "phones: SM-S928B (ready)" → connected in about 1.3 s |
| Screen off (SET_DISPLAY_POWER) | panel `powerMode=OFF` from the first frame, power manager `Awake`; no frames lost (60 fps with animation); input works; back ON at stop and within 0.4 s of a `kill -9`; runtime toggle works |
| First-frame flash | the new display mirrors the phone's screen for 56–115 ms until DeX draws ("ContentRecordingSession … mirror content from displayId=0"). The gate drops 20–40 frames, and the first picture comes at 1.37–1.61 s instead of 0.85–0.99 s |
| Window list for the switcher | 102–195 ms warm, 227–256 ms cold; APP_INFO ~30 ms per app cold; icons 96×96 PNG, 4–12 KB; activation 129–145 ms |
| Visual switcher through the app | hold ⌥, Tab Tab, release → 3 windows shown (3 icons), the third came to the front; quick ⌥Tab → previous window; ⌘Tab (as the tap delivers it) → same panel |
| One UI live icons (Clock) | fall back to the static icon: their loader reads a setting the shell user can't |
| Push (drag and drop) | small files 216–366 ms (three adb round trips); 50 MB in 437 ms (~114 MB/s); without SCAN_FILE the MediaStore row stays unscanned |
| Names the phone refuses | `" * : < > ? \ |` fail with "Operation not permitted"; `name.` is stored as `name` |

**Phase 4 accepted (2026-12-12)**: "everything seems to work". The user checked by hand:
- the switcher, ⌘Tab and ⌘Space (with the Accessibility permission);
- the screen off while connected;
- file drop;
- unplug and replug, which reconnected by itself in about 10 s.

## 15. Phase 4b measurements (Wi-Fi; Wireless debugging over TLS, One UI 9, 1920x1200/200, HEVC)
The 60 Hz DeX test animation, 16 s per run. TCP never drops frames, so smoothness is counted as
hiccups (intervals more than twice the median), stalls (> 200 ms) and pacer re-anchors.

**Session start**

| What | USB | Wi-Fi |
|---|---|---|
| Session up, reverse tunnel (n=5) | 954 ms | 1019 ms (933–1074) |
| Session up, forward tunnel (n=5) | 1042 ms | 1178 ms (954–1544) |
| First frame, reverse | 1670 ms | 1601 ms (1516–1873) |
| First picture with the phone's screen turned off | 1439 ms (n=3) | 1672 ms (1493–1825, n=5) |

- Both tunnels work over TLS. The default stays reverse first, then forward.
- Removing adb's tunnel rules mid-session changes nothing (the core removes them once connected).

**Smoothness by video buffer** (fps median 60 in every run)

| Wi-Fi buffer | 0 ms | 30 ms | 50 ms |
|---|---|---|---|
| Hiccups | 17–73 | 0–12 | 0–4 |
| Delivered interval p99 | 39–80 ms | 19–79 ms | 21–23 ms |
| Stalls > 200 ms | 2 (one run) | 1 (one run) | 0 |
| Pacer re-anchors | — | 32–43 in bursty runs | 2 |

- USB baseline at 4, 8 and 12 Mbit/s: 1–2 hiccups, interval p99 24–26 ms.
- Network lateness against the frame timestamps on Wi-Fi: p95 12–99 ms, p99 up to 211 ms.
- 4, 8 and 12 Mbit/s made no consistent difference; the network's spikes dominate. 16 Mbit/s
  wasn't measured.
- **Decision: the Wi-Fi buffer is 50 ms, not 30** (D-023).

**Latency, key press → frame delivered** (40 probes each, typing into a text field)

| | Median | p90 |
|---|---|---|
| USB | 36 ms | 47 ms |
| Wi-Fi, 0 ms buffer | 44 ms | 61 ms |
| Wi-Fi, 30 ms buffer | 52–54 ms | 60–62 ms |
| Wi-Fi, 50 ms buffer | 54 ms | 67 ms |

**Windows across a drop or a switch** (`vd_destroy_content=false`, `S/Options.java:527`)
- DeX keeps each app window as a child task of a `Desk` root task. When the display goes away,
  each window becomes a hidden fullscreen task on the phone's own screen, with the same task id.
- `am display move-stack` fails ("Unknown rootTaskId"): the Desk dies with the display.
- What works: `cmd activity stack move-task <task> <desk> true` (100–130 ms), then
  `cmd activity task resize` to the old bounds (~100 ms), bottom window first to keep the order.
- DeX took windows back by itself in 3 early reconnects but in 0 of 6 controlled ones, with no
  cause found. The core always restores explicitly.

| Case (3 windows) | Stop | New session up | Restore | Windows back |
|---|---|---|---|---|
| Wi-Fi drop (`adb disconnect`) | — | 1.2 s after the endpoint returned (6.8 s) | 2.3 s | 3 of 3, same bounds and order |
| USB → Wi-Fi | 414 ms | 1.5 s | 1.4 s | 3 of 3 |
| Wi-Fi → USB | 771 ms | 814 ms | 0.97 s | 2 of 3: Settings closed by Android's desk teardown (`remove-root-task-through-hierarchyOp`) |

- A normal Disconnect still closes every window and leaves only display 0.

**Drop detection** (the app gets "disconnected" every time)

| Cause | Noticed after |
|---|---|
| `adb disconnect` | 20–26 ms (n=4) |
| `adb kill-server` | 22–26 ms (n=2) |
| Silent stall (adb server frozen 10 s, static desktop) | 7.5–9 s |

- A static desktop can go 8.6 s without a frame, so silence alone means nothing. The window
  tracker's `cmd activity stack list` (77 ms over Wi-Fi, every 3 s) doubles as the liveness probe:
  two failed probes with no video in between end the session.
- After a drop, the core restores the phone's settings through the USB endpoint when the Wi-Fi
  one is gone. If neither answers, the settings journal repairs them at the next start.

**Pairing and discovery**
- QR format checked against Android Studio 2026.2 (`WiFiPairingServiceImplKt`):
  `WIFI:T:ADB;S:%s;P:%s;;`. Studio uses `studio-` plus 10 characters and a 12-character
  password; Phonestra uses `phonestra-` plus 10 random `[a-z0-9]` and 12 random `[A-Za-z0-9]`.
- `adb mdns check`: "adb discovery 0.0.0". `adb mdns services` lists the phone's TLS service even
  while it is connected (§8 said it dropped out).
- After `adb disconnect`, the Wi-Fi endpoint goes offline and vanishes at once; adb's mDNS adds it
  back after 1.4–8 s.
- "Paired with this Mac" can be told from "never paired": `~/.android/adb_known_hosts.pb` lists
  `adb-<serial>-<suffix>` ids that match the phone's mDNS name. `wifi_status` takes ~360 ms.

**`adb tcpip` fallback** (unencrypted)
- On: 946–997 ms, then 60 fps with jitter like TLS. Off: 1553 ms, verified closed.
- `adb usb` answers "error: closed" because adbd restarts first. That is handled.
- Afterwards `service.adb.tcp.port` reads `0` instead of empty. The shell user can't reset it
  (SELinux). adbd treats both as off, and a reboot empties it.

**Phase 3–4 features over Wi-Fi**
- After `adb uninstall`, the companion APK reinstalled in 5.4 s; the helper was up at 6.65 s.
- Image clipboard: Mac → phone, a 297 KB PNG in 412 ms. Phone → Mac, a 249 KB PNG,
  byte-identical (SHA-256).
- Window list: 195 ms cold, 103–122 ms warm; bringing a window to the front: 137 ms.

**Locked phone** (from code and `dumpsys`, not tested by hand)
- The session's `KEYCODE_WAKEUP` turns the screen on but leaves the lock screen up. keep_active
  only pokes user activity (`S/control/Controller.java:78`, `:251-257`).
- Our display has `FLAG_ALWAYS_UNLOCKED`, `OWN_DISPLAY_GROUP` and `TRUSTED`
  (`S/video/NewDisplayCapture.java:224-228`; confirmed in `dumpsys display`). In stock Android
  the lock screen then doesn't cover it, so DeX may be usable from the Mac while the phone is
  locked. Checklist 4b asks you to confirm this; One UI may differ.

**Phase 4b accepted (2026-12-12)**: you have been using Phonestra over Wi-Fi and asked for the
roadmap to be updated. Checklist 4b wasn't reported item by item: the "phone locked on the desk"
case in the "done when" is still unconfirmed by hand.

## 16. Phase 4c measurements (adb download, Phones on Wi-Fi; 2026-12-12)
- **adb download** (dev build with `PHONESTRA_IGNORE_INSTALLED_ADB=1`): Platform-Tools 37.0.3,
  16.6 MB from dl.google.com, plus the checksum checks and unzip, took 1.5 s on this
  connection. The session was up over USB 1.8 s later.
- **mDNS with the screen off**: during a USB session (the phone's screen off), the scanner's
  2-second scans saw the phone's `_adb-tls-connect._tcp` service in only every other scan
  (1, 0, 1, 0, 1, 0, 1 phones over 36 s). This was while adb stayed connected to it over Wi-Fi.
  After the session, 8 of 8 one-second samples listed it. Hence the as-built notes in D-024;
  with them, the list stayed at 1 phone for the whole of the second run.
- **Connect from the list** (same phone, from USB): from the click to the Wi-Fi session up took
  2.0 s, then "2 back by DeX itself" and "windows back: 2 of 2". The phone's settings were
  restored after the final disconnect.
- `phonestra phones` (CLI) on this network: 0.34 s, one phone. The neighbour's open adb port
  was advertised at the time and left out.

**Phase 4c accepted (2026-12-12)**, on Claude's live runs above. From checklist 4c, the download
dialog and its terms link, the pairing-code state, a second phone and turning Wireless debugging
off weren't tried by hand.

## 17. Phase 4d measurements (sound; 2026-12-12)
The test sound was generated beeps (`scripts/sound-tone.sh`: 200 ms at 660 or 880 Hz,
-20 dBFS, every second). The phone's own speaker was silent throughout (`audio_source=output`).

**The stream** (`phonestra stream --audio`, USB, 16 s)
- Opus, 48 kHz stereo, a 19-byte `OpusHead` config, then about 50 packets/s (780 in 15.5 s).
  They decode to 960 frames (20 ms) each; the first is 840.
- **The stream never paused**: with nothing playing, before and after the beeps, packets kept
  coming (0 gaps > 100 ms). The "no packets on silence" case (PROTOCOL.md §9.2) didn't happen on
  this phone. The average was 21 kbit/s, since Opus spends little on silence.
- **Sound and picture arrive together.** For the same phone moment (both pts are on the phone's
  monotonic clock), audio was delivered 2.6 ms *earlier* than video (median; 7.8 ms later
  min-to-min). Its delivery jitter was 0.8 ms (p90-p10).

**In the app** (dev build, whole-app CPU 2.0–3.2 % with video and sound; the Mac's output
latency was 12 ms)

| Link, buffer | Time | Dropouts | Sound after picture | Buffer average |
|---|---|---|---|---|
| USB, 50 ms | 38 s | 0 | +50 to +70 ms | 57–62 ms |
| USB, 30 ms | 35 s | 0 | +22 to +47 ms | 33–35 ms |
| USB, 30 ms (again) | 30 s | 5 (2 ms each) | +21 to +42 ms | 29–33 ms |
| USB, 40 ms, adaptive | 100 s | 3 (1–5 ms); raised to 50, then 60 ms | +42 to +64 ms | 43–63 ms |
| Wi-Fi, 50 ms | 40 s | 15 in the first 5 s, then 3 (2–9 ms) | -16 to +11 ms | 48–70 ms |
| Wi-Fi, 80 ms, adaptive | 53 s | 0 | -4 to 0 ms | 97–101 ms |

- So: **50 ms on USB, 80 ms on Wi-Fi**, raised by 10 ms after a dropout (D-025). On Wi-Fi the
  video's 50 ms jitter buffer puts the picture back in step with the sound.
- Clock drift needed no correction within 100 s. The 0.5 % speed-up and slow-down are
  unit-tested at ±0.3 % drift.
- The first sound plays about 0.5 s after the session starts: the audio config arrives about
  190 ms after it, then the output starts about 290 ms later. The backlog from that wait is
  dropped, not played late.
- Turning Device › Play Phone Sound on This Mac off or on reconnects in about 2 s.

**Phase 4d accepted (2026-12-12)**: "works both over wifi and over usb" (you, by ear). From
checklist 4d, the headphone switch on the Mac and the effect of the phone's own volume weren't
reported.

## 18. A Wi-Fi network that hides the phone (0.7.1, D-026; 2026-12-14)

**What you saw on 0.7.0.** QR pairing hung on the phone at "Pairing device…". Pairing with a
code (address typed) worked, but then Phonestra offered only USB, and `adb connect <ip>:<port>`
by hand was needed every time Wireless debugging restarted.

**Cause: the network drops the phone's announcements.**
- The phone and the Mac were on the same Wi-Fi and subnet. The phone answered pings (4/4,
  16–106 ms), and from Saturday's sessions it had the same address then.
- The phone **was announcing**. Its own log (`dumpsys servicediscovery`, read over the
  hand-made connection) shows `_adb-tls-connect._tcp` registered and "probing finished" on
  `wlan0`, and the QR offer `phonestra-…` as `_adb-tls-pairing._tcp` at the moment of the scan.
  So the QR flow worked on the phone; the Mac never heard the answer.
- The Mac **heard nothing** from the phone, through adb's mDNS (`adb mdns services`: empty) and
  through macOS's own Bonjour (`dns-sd -B` for both services: nothing). It did hear other
  devices (AirPlay, SSH and others), and on Saturday it had also heard the other Android device
  on this network; that one was gone too.
- A unicast mDNS question sent straight to the phone (port 5353) got no answer either.
- So adb never learnt the Wireless debugging port, which it only gets from the announcement.
  Typing it (`adb connect`) worked at once, and the session ran normally over Wi-Fi.

**The port, as the phone sees it.**
- `getprop service.adb.tls.port` is empty: adbd gives the port to the system server, not to a
  property (PROTOCOL.md §10.1).
- `/proc/net/tcp6` is readable over `adb shell`. Among its listening sockets, exactly one
  belonged to uid 2000 (`ps -A -o USER,UID,NAME`: `shell 2000 adbd`), and it was the port the
  phone showed under "IP address & Port". The phone had 7 other listening ports, all apps'
  (uids 1000 and 10xxx).
- `getprop service.adb.tcp.port` was `0`: no unencrypted `adb tcpip` port.

**adb processes left behind (0.7.0).** 22 `adb track-devices -l` were running, from Saturday
afternoon on, one per quit of Phonestra (the user's and Claude's test builds alike), each with
launchd as parent. The app never stopped its device watcher on quit, and a child process outlives
its parent on macOS.
The quit path itself turned out to hang in testing: stopping the watcher closed the wrapper's
pipe and the wrapper sent adb TERM, but adb kept running. The Mac app runs with TERM ignored,
its children inherit that, and a non-interactive `sh` can't undo an ignored signal. Reproduced
outside the app: the same wrapper started from a process ignoring TERM left adb running, and
started from a normal one it ended adb at once. The wrapper now uses KILL. Also seen: the app's
log file was open in every adb it started (FileHandle opens it inheritable); now close-on-exec.

**Wireless debugging over a network with mDNS: the same phone, the same evening.** With the
Mac also on wired Ethernet (a USB 2.5G adapter, now its main link), adb heard the phone's
announcements again and connected it by itself. So the Wi-Fi access point doesn't pass these
announcements between Wi-Fi devices, while the wired side gets them.

**0.7.1 on the phone** (S24 Ultra, One UI 9; the Mac on Ethernet, the phone on Wi-Fi):

| What | Result |
|---|---|
| `ip_local_port_range` on the phone | `32768 60999` (Linux's default; the scan range) |
| `settings get global adb_wifi_enabled` | `1` while on; `persist.adb.tls_server.enable` isn't readable from the shell |
| Port read from the phone (`/proc/net/tcp6`, uid 2000) | Exactly the announced port |
| Greeting on the Wireless debugging port | STLS, in 59 ms |
| A closed port | Refused only after 1.0–1.2 s, every time (5 of 5): the phone ignores the first SYN. An open one answers the first, in ~50 ms |
| Scan, CLI, 256 at a time, 0.3 s per port | Found after 5,189 of 28,232 ports in 6.4 s (~810 ports/s; the whole range ~35 s), then connected: 7.3 s in all |
| Scan in the app (dev build), same settings | Found after 5,376 ports in 6.4 s, 1 open port seen; connected 0.14 s later; the session ran over Wi-Fi 3 s after that |
| Connect by Address, wrong port | "Nothing answers at …" after 1.1 s; nothing connected |
| Remembered address still right | Connected in 0.26 s, no scan |
| Quit, normal | Exits at once, no adb left |
| App force-killed (as a crash) | Its wrapper and adb gone within 1.5 s |
| Warning sheet open, app asked to quit | macOS doesn't quit while it is open (as for any sheet) |

- The app's default scan settings come from this: 256 connections at once, 0.3 s per port. A
  Mac app may open only 256 files by default, so it raises its limit at launch (to 4096); the
  core waits for a free socket rather than skip a port.
- In the first test run the warning's default button was Scan, and a stray Return (you were
  typing as the test window came forward) started a scan. Return now means Cancel.
- Not tested here: setting up Wi-Fi through the USB cable on a network that hides the phone
  (with the Ethernet in, adb had the phone already). Its two halves were tested: reading the
  port from the phone, and connecting by address.

## 19. The phone's own screen (0.8, D-027; Android 16 emulator, 2026-12-29)

Tested on the Android Emulator (API 36, Google Play image, arm64, 1080x2400 at 420 dpi), a
device made for Phonestra's tests, with the Mac's other emulators untouched. Your phone test is
still to come (checklist 0.8).

| What | Result |
|---|---|
| CLI, `--phone-screen`, H.265 | Server: "Capture/encoding error", "Applying video encoder constraints": **230x512**, the emulator's H.265 encoder limit |
| CLI, `--phone-screen --codec h264` | **1080x2400**, first frame 352 ms after start |
| App, phone mode (H.264) | Session up in ~0.4 s on display 0; first config 1080x2400 0.25 s after start; sound (Opus) on |
| Rotation (`user_rotation` 1, then 0) | New configs 2400x1080 and back to 1080x2400; the window went 751x1698 → 1670x780 px (long side kept) → back |
| Keyboard (Mac → phone) | `--type-at keys` into a search field: Android's UI dump shows `text="keys"` |
| Mouse | A click on the field's × at (0.912, 0.073) cleared it (`text="Search…"`) |
| Switch to DeX and back, connected | 1.3 s to DeX, 0.8 s back (action to session started). DeX on the emulator: a display (8), H.265 constrained to 512x512 (no real DeX there) |
| Stop (phone mode) | `display_removed: None` (no display of ours), `kept_window_tasks: []`, settings restored; nothing closed on display 0 |
| After the tests | No adb left running; the emulator's rotation and (absent) DeX setting as before; no scrcpy display left |

- Before the guard, a normal stop would have closed the phone's apps: Phonestra's
  `am stack remove` of "every non-home task on our display" lists the phone's own apps for
  display 0 (the unit test's sample has one, task 802).
- ⌥Tab: forwarded to the phone as Alt+Tab (the app's switcher is off in this mode). Not looked
  at on the emulator.

## 20. The core on Windows (D-028, step 5a; GitHub's `windows-latest`, 2026-12-29)

- The whole workspace builds and lints with no warnings for `x86_64-pc-windows-msvc` (on the Mac
  with `cargo clippy --target`, and in CI), and its tests pass on Windows: core 169 (+1 ignored,
  it needs a phone; the Unix-only tests are left out there), CLI 10, FFI 5.
- **The adb job object works**: `tied_child_ends_adb_when_released_on_windows` starts a
  long-running program in a kill-on-close job, closes the job, and the program is gone.
- **A socket shutdown doesn't wake a blocked reader on Windows.** Two helper tests that shut
  the core's end down while their fake helper kept its end open finished after exactly 120 s on
  Windows (under a second on macOS and Linux): Windows' FIN_WAIT_2 timeout, not the shutdown,
  ended the read. In real use the peer closes (the phone helper, or adb's tunnel once the server
  exits), which does wake the reader, so the tests now close their end as the real helper does.
  **For the Windows app**: after a silent drop (Wi-Fi gone, nobody closes), a stop that joins
  its reader threads could wait up to 120 s. The liveness check, which ends a lost session the
  same way, would never end it. **Fixed** (D-028): the readers wait with `WSAPoll` and check a
  stop flag every 250 ms (`stoppable::StoppableReader`). Not a read timeout: after a timed-out
  receive Microsoft calls the socket's state "indeterminate", with "a potential for data
  loss". `a_stop_ends_a_read_on_a_silent_connection` checks it on every OS, in under 1.5 s.
- Platform-Tools 37.0.3 for Windows and Linux: each zip's SHA-1 and size match Google's
  `repository2-3.xml`, and `source.properties` says `Pkg.Revision=37.0.3`. The Windows zip has
  `adb.exe` (8.7 MB) and the two DLLs it loads, `AdbWinApi.dll` and `AdbWinUsbApi.dll`.

**First run on your Windows laptop** (2026-12-29, the test zip of
`docs/checklists/windows-cli.md`, a Galaxy SM-S9110 over Wi-Fi):
| What | Result |
|---|---|
| The zip's `phonestra-cli.exe` | Ran as is; it imports only Windows system DLLs (static C runtime) |
| Server push | From the folder next to the exe (a `\\?\C:\…` path) to the phone's cache |
| Session | `scrcpy-server` up and connected 2.2 s after the push, reverse tunnel over Wi-Fi; "session up in 3272 ms" |
| Video | DeX desktop 1920x1200, H.265; first frame 4.0 s after the session start; up to 64 fps, 0 fps while the desktop was idle |
| Sound | Opus, 48 kHz stereo, configured |
| Ctrl+C at ~10 s | The tool ended. Leftover adb and `repair`: not yet reported |

**Second run** (the S24 Ultra, over Wi-Fi, `stream --seconds 20 --stats --audio`): session up in
2.4 s, H.265 1920x1200 and Opus, then **the session ended at 15.0 s** with `I/O error … (os
error 10060)`, WSAETIMEDOUT. The desktop had sent no frame for about 5 s before that (0 fps
from t=10 s), which is normal for an idle desktop. Then the stop itself took 0.45 s: server
exited cleanly, display removed, settings restored.
- **Cause**: the codec-id read (`CODEC_ID_TIMEOUT`, 5 s) set the read timeout on the video
  socket, cloned it for the demuxer's reader, then cleared the timeout on the original only. On
  macOS and Linux the clone shares the setting, so it came off both; on Windows the clone kept
  its own 5 s limit. The first 5 s without a frame then timed out the read. The first run never
  had a 5 s gap.
- **Fix**: `session::open_video` sets the limit on the reader's own descriptor and clears it
  there (`Demuxer::get_ref`). Tests: `open_video_limits_the_wait_for_the_codec_id`,
  `open_video_leaves_no_time_limit_on_the_stream`, and
  `a_cloned_socket_keeps_its_own_read_timeout_only_on_windows`, which checks the platform fact
  itself in the Windows CI job.

**Third run, with the fix** (same phone and command): the full 20 s, then a **normal stop in
0.8 s** (server exited cleanly, display removed, settings restored). Session up in 1.9 s; 299
frames; 1,020 Opus packets with no gap over 100 ms. The longest pause between frames was 1.8 s,
so this run didn't reach the old 5 s trigger itself; the CI tests above cover that. A normal
stop doesn't hang on Windows because the server closes its sockets when it exits.

## 21. DeX on Android 16: Galaxy S21 FE, One UI 8 (D-029, 2026-12-29)

Phone: Galaxy S21 FE (SM-G990B2), Android 16 (SDK 36), One UI 8.0, build
`G990B2XXSLIZK1`, over USB. The first phone besides the S24 Ultra. Tested by you, with me
reading the phone's state over adb.

**What 0.8 did there**
| What | Result |
|---|---|
| First connection | "Allow USB debugging" accepted; the companion APK installed; DeX desktop 1920x1200, H.265, sound |
| Show Phone Screen | 1080x2340, H.264, 2.3 s from the menu to the picture; clicks and scrolling worked |
| Back to DeX | 1.8 s; settings restored |
| DeX windows | **None: every app full screen**, no title bars (your screenshot) |

**Why** (`dumpsys activity activities`, `dumpsys display`, `dumpsys window`)
- Our display gets DeX's `SecondaryLauncher` and taskbar, but no `Desk`. Every task on it is
  `mode=fullscreen`, and so is the display. Display 0 does have two freeform desk root tasks
  (`dw=activatable`, `dw=minimized`), so Android 16's desktop windowing exists on this phone,
  just not for our display.
- The display's flags are `PRESENTATION, SHOULD_SHOW_SYSTEM_DECORATIONS, TRUSTED,
  OWN_DISPLAY_GROUP, ALWAYS_UNLOCKED, TOUCH_FEEDBACK_DISABLED, OWN_FOCUS`, i.e. the stock
  server's: the PR #7055 path only runs on SDK 37.
- This phone's `framework.jar` has `Display.FLAG_ALLOWS_CONTENT_MODE_SWITCH` but no
  `DisplayManager.VIRTUAL_DISPLAY_FLAG_ALLOWS_CONTENT_MODE_SWITCH`. Its `services.jar`
  (`VirtualDisplayAdapter$VirtualDisplayDevice.getDisplayDeviceInfoLocked`, read with
  `dexdump`) does test bit 17 (`0x20000`) of the virtual-display flags, but for something
  Samsung-specific (it sets other display flags and checks for a "HiddenSpaceApp" display name).
  So setting that bit on Android 16 would not mean "desktop mode".

**What works**
| Command | Result |
|---|---|
| `cmd window set-display-windowing-mode -d <id> 5` | The display's tasks turn `freeform`. DeX draws its windows: a caption (`Caption of Task=…`), resize borders (`DragResizeInputListener`) and an outline. You confirmed overlapping windows with title bars (… — ⤢ ×) |
| Same on the next display | Not inherited: the next display started full screen (Android keeps no settings for a virtual display, `hasStableUniqueId()` is false) |
| `cmd activity display move-stack <task> <display>` | A hidden fullscreen root task on display 0 moved onto the freeform display in 77 ms and became freeform, at phone-shaped bounds partly off the display (bottom at y=1710 of 1200) |
| The fix in the app | "Android SDK 36: display 10 switched to freeform windows", 0.19 s after the session started |
| DeX → phone screen → DeX (after the fix) | 2 windows kept; "2 moved, 0 gone, 0 failed", 1.8 s; you saw them back where they were |

**Before the fix**, the restore after a reconnect waited 8 s for a `Desk` that never came, then
reported the 3 windows as "closed on the phone" while they were still open there (fixed by
D-029).

**USB reset when the phone is unlocked (not fixed, not confirmed)**: at 14:42:58 the phone's log
shows Samsung's USB restriction event (`usb_notify … TYPE=usbrestrict WORDS=securerelease`), then
`USB_STATE=DISCONNECTED`. The session ended ("Disconnected") and Phonestra reconnected over USB
14 s later. Neither `system_server` nor `adbd` restarted. "securerelease" looks like the phone
being unlocked; that it was is not confirmed.

## 22. The GTK app on the Mac (D-028 step 1, 2026-12-30)

Homebrew's GTK 4.24.2 and GStreamer 1.28.10, which has every element the app uses: `appsrc`,
`h265parse`, `vtdec_hw`, `avdec_h265`, `videoconvert`, `opusdec`, `gtk4paintablesink`. Tested
against the Android 16 emulator, so no personal data was involved.

| What | Result |
|---|---|
| Start | Resources found (the repository's server, helper and APK); session on the emulator's display |
| Decoder | decodebin chose `h265parse` and **`vtdec_hw`** (VideoToolbox, hardware) |
| Picture | 512x512 (the emulator's H.265 limit, as in §19), centred with black bars in the 1280x800 window; checked with `PHONESTRA_SNAPSHOT`. First picture 0.42–0.44 s after the stream started |
| Close | `PHONESTRA_CLOSE_AFTER`: the session stopped in 0.3–0.8 s; server exited cleanly, display removed, `mirror_built_in_display` back to `null` |
| Killed instead (first try) | The setting stayed `0`; `repair` put it back from the journal. The app now repairs at the next connection |
| Freeform switch (D-029) | Refused by the emulator (no freeform windows): a warning, as expected for a phone without DeX |

- **GLib's whole-second timers don't fire under GTK on macOS.** While the window was open and
  idle, `timeout_add_seconds_local_once` (3 s, 12 s) never ran; the main thread sat in
  NSApplication's event loop (`sample`). Millisecond timers (`timeout_add_local`, 50 ms and
  3 s) do run. The app uses only those.

**On the S24 Ultra** (One UI 9, USB, 1920x1200), tested by you:
- Mouse, clicks, right-click, dragging windows, scrolling and resizing worked from the start.
- **Typing was slow ("he" at once, "llo" about 7 s later) and sometimes came out doubled.**
  - Not the keyboard path. The app's log and the phone's own kernel log (`getevent -lt` on
    Phonestra's UHID keyboard) agree to the millisecond: one press and one release per key,
    on time. The core handles a key in under 0.1 ms, and the GTK main thread was never busy.
  - **It was the video decoder.** A probe on the sink's pad measured each frame's time from
    `push_buffer` to the sink: 0.3 s at the start, then 1–1.6 s, then 10 s for the last frames,
    which only came out when the window closed. GStreamer's VideoToolbox decoder (`vtdec_hw`)
    keeps a reorder queue the size of the stream's picture buffer and has no setting to turn
    it off. An idle desktop sends one or two frames per keystroke, so the last letters waited
    for frames that came much later. The mouse looked instant only because the Mac draws its
    own pointer. The Mac app uses VideoToolbox directly, without such a queue.
  - **Fix**: on start the app takes `vtdec_hw` and `vtdec` out of decodebin's choice
    (`video::avoid_frame_holding_decoders`, when `avdec_h265` and `avdec_h264` exist), so
    decodebin picks `avdec_h265`. Delay through GStreamer: a median of 3 ms (max 42–75 ms) at
    startup, 6 ms (max 12 ms) while typing and scrolling. Typing: "much better"; 17 key presses
    sent, 17 received, none doubled. The GTK app on a Mac is a development build, so software
    decoding is fine there.
  - The doubled letters (two runs before the fix, every character twice in Termux) haven't
    come back since and weren't caught by the phone's key log, which only ran after the fix.
    The usual Mac app typed into Termux fine at the same time.
- The app now logs that delay every 10 s ("video: N frames in 10 s, delay through GStreamer
  median … max …"), so the same problem with Windows' or Linux' decoder shows in the first log.

## 23. The Windows package on GitHub's Windows machine (D-028, 2026-12-30)

`windows-latest` is a Windows Server 2025 image with MSYS2 preinstalled. Four CI rounds:

| Round | Result |
|---|---|
| 1 | MSYS2's core update ends its own shell ("all MSYS2 processes ... will be closed"), failing the step. It now has a step of its own, allowed to end that way |
| 2 | Built and tested with MSYS2's Rust 1.101. The packaged app ran outside MSYS2 with a bare PATH: GTK 4.24.2, GStreamer 1.28.10, every element including `gtk4paintablesink`, the bundled server and helper. **No video decoder**: the machine has no graphics card (no Direct3D decoders) and no Media Foundation, an optional Server feature. Package: **288 MB, 11,804 files**. `pacman -Qi` has no "Base" field, so an empty name made the licence copy take the whole licences folder, once per package |
| 3 | Licences fixed: 241 files, 127 MB, 49 MB zipped. The self-test passes, and accepts "no decoder" (exit 2). The window snapshot shows GTK drawing the status text in Windows' font. **But** gdk-pixbuf's HEIF loader had brought `libx265` (23 MB) and `libx264`, both **GPL**, plus four AV1 codecs |
| 4 | No image loaders, and a guard that stops the build on GPL packages. It stopped the build: freetype (GPL OR FTL) and zstd (BSD OR GPL) are dual-licensed and fine, but **jbigkit** (libtiff's) and **lzo2** (cairo's) are GPL-only hard dependencies of MSYS2's GTK |
| 5 | The guard passes dual licences on their non-GPL option, and lets only jbigkit and lzo2 through, by name and with a note in `SOURCES.txt` (D-028: a decision for a release). **Every step passes. Package: 189 files, 53 MB, 22.7 MB zipped**; the biggest file is GTK itself (12.6 MB). The self-test passes (no decoder on CI, as above); the log has no icon or GTK warnings without the image loaders |

- The Direct3D and Media Foundation decoders can't be tried on CI. Your laptop's first run
  shows which decoder it picked ("video: H.265 (decoders: …)").
- `adb` on CI came from the machine's Android SDK (`C:\Android\android-sdk`), found by the
  core's usual search.

