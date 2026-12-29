# scrcpy 5.0.1 protocol, as Phonestra uses it

Source: tag `v5.0.1`, commit `a60891aea193d92e7e5c3942700eca63f9d19a5f`, checked out read-only in
`.ref/scrcpy-v5.0.1/`. Every constant below carries `file:line` in that tree. Paths are shortened:
`S/` = `server/src/main/java/com/genymobile/scrcpy/`, `C/` = `app/src/`. **Never add a constant
here without a reference.** When the pinned version changes, re-verify every line (D-001).

The server Phonestra ships is this tag plus PR #7055 (`third_party/scrcpy/`, D-013). The patch
changes only virtual-display flags, so nothing in this document is affected by it.

All integers on the wire are **big-endian**.

## 1. Lifecycle overview

```
client                                   adb                         device
------                                   ---                         ------
push server jar  ───────── adb push ───────────────────────────▶ /data/local/tmp/phonestra/scrcpy-server.jar
open tunnel      ───────── adb reverse localabstract:scrcpy_<scid> tcp:<port>   (or adb forward, §3)
listen 127.0.0.1:<port>  (reverse only)
start server     ───────── adb shell CLASSPATH=… app_process / com.genymobile.scrcpy.Server 5.0.1 k=v …
                                                                  server: create virtual display, log "New display … (id=N)"
accept/connect video socket   ◀────────────────────────────────── server connects (reverse) / accepts (forward)
accept/connect control socket ◀──────────────────────────────────
remove tunnel    ───────── adb reverse --remove … (or forward --remove)
read 64-byte device name (first socket)
video: codec id, session packet, then config/media packets …  (§5)
control: device messages ◀── / control messages ──▶            (§6)
stop: close sockets → server exits, removes the display → wait ≤ 1 s → kill the adb shell process
```

## 2. Starting the server

### 2.1 Push
- scrcpy pushes to `/data/local/tmp/scrcpy-server.jar` (`C/server.c:21`, `C/server.c:57-70`).
  **Phonestra** pushes to `/data/local/tmp/phonestra/scrcpy-server.jar`. The plan puts every
  device-side file under that folder; the path is free because the client chooses `CLASSPATH`.
- **The server deletes its own jar right after starting.**
  - With `cleanup=true` (the default) it starts CleanUp (`S/Server.java:88-91`), whose `main`
    calls `unlinkSelf()` (`S/CleanUp.java:175-181`, called at `:195`).
  - That deletes the first CLASSPATH entry (`S/Server.java:40-45`).
  - So a "skip the push if unchanged" check on the CLASSPATH path never hits.
- **Phonestra** keeps a cached copy at
  `/data/local/tmp/phonestra/cache/scrcpy-server-<first 16 hex of its SHA-256>.jar`.
  - It pushes that copy only when `sha256sum` on the device doesn't match.
  - Before every start it runs `cp` from the cache to the CLASSPATH path (one adb round trip).
  - This matters on Wi-Fi (Phase 1, measured: connect 0.76 s with the cache vs 1.04 s with a
    push).

### 2.2 Command line
`C/server.c:218-253` builds:

```
adb -s <serial> shell CLASSPATH=/data/local/tmp/phonestra/scrcpy-server.jar \
    app_process / com.genymobile.scrcpy.Server 5.0.1 key=value key=value …
```
- `CLASSPATH=` + path: `C/server.c:222`; `app_process`: `:223`; `/` (unused parent dir): `:251`;
  class name: `:252`; then the client version string: `:253`.
- **The version must equal the server's own** `BuildConfig.VERSION_NAME`. Otherwise the server
  throws "The server version … does not match the client" (`S/Options.java:328-331`). Our
  patched build keeps `5.0.1` (D-013).
- Options are `key=value`, parsed in `S/Options.java:336-574`; unknown keys only log a warning
  (`:572`).

### 2.3 Options Phonestra sets (Phase 1)
| Key | Value | Default if absent | Ref |
|---|---|---|---|
| `scid` | 8 hex digits, random 31-bit (`& 0x7FFFFFFF`) | `-1` → socket name `scrcpy` | parse `S/Options.java:345-351`, default `:26`; client `C/scrcpy.c:295-299`, `C/server.c:269` |
| `log_level` | `info` | `DEBUG` | `S/Options.java:25`, `:352` |
| `video_codec` | `h265` (fallback `h264`) | `h264` | `:31`, `:361` |
| `video_bit_rate` | bits/s, e.g. `8000000` | `8000000` | `:36`, `:402-403` |
| `max_fps` | float, e.g. `60` (omit = no cap) | none | `:408-409`; applied as `max-fps-to-encoder`, `S/video/SurfaceEncoder.java:331-336` |
| `audio` | `true` when the session plays the phone's sound (Phase 4d, §9), else `false` | `true` | `:28`, `:358` |
| `audio_codec` | `opus` (written explicitly) | `opus` | `:32`, `:368-373`; ids `S/audio/AudioCodec.java:8-11` |
| `audio_source` | `output` (written explicitly) | `output` | `:34`, `:382-387`; `S/audio/AudioSource.java:8` |
| `audio_bit_rate` | `128000` (written explicitly) | `128000` | `:37`, `:405-406` |
| `control` | `true` (needed for keep-active) | `true` | `:42`, `:422` |
| `new_display` | `<w>x<h>/<dpi>` (DeX desktop); absent for the phone's screen (D-027, below) | none (mirror display 0) | `:524-525`, format `:642-670` |
| `display_id` | `0`, only for the phone's screen (D-027) | `0` | `:43`, `:425-426`; used without `new_display`, `S/Server.java:144-149` |
| `max_size` | only for the phone's screen, when capped (the app doesn't cap) | `0` (native) | `:29`, `:392-393` |
| `keep_active` | `true` | `false` | `:544-545`; effect `S/control/Controller.java:78`, `:251-257` |
| `clipboard_autosync` | `false` in Phase 1 (Phase 2 owns clipboard) | `true` | `:62`, `:459` |
| `tunnel_forward` | `true` only for the forward tunnel (§3) | `false` | `:414-415` |
| `flex_display` | `true`: the only way to really resize the display later (§7) | `false` | `:70`, `:533-534`; effect `S/video/NewDisplayCapture.java:99-115`, `:329-342`, `:356-373` |
| `vd_destroy_content` | `false` since Phase 4b, so a lost display keeps its windows (§7); a normal stop still closes them | `true` | `:68`, `:527`; effect `S/video/NewDisplayCapture.java:218-219` |
| `cleanup` | leave default `true` | `true` | `:64`, `:465` |

**The phone's own screen (D-027).** Without `new_display`, the server mirrors `display_id`
(`ScreenCapture`, `S/Server.java:144-149`) instead of creating a display: the phone's own screen
at its own resolution, on any Android phone. Then `flex_display` and `vd_destroy_content` aren't
sent (they concern a new display), no `New display` line is logged (§2.4, the id is 0), and:
- **Rotation** resets the capture (`S/video/ScreenCapture.java:68`): a new config with the swapped
  size follows (measured on the emulator: 1080x2400 → 2400x1080 → 1080x2400).
- **Screen off** stays off after a power key sent from the computer: the server re-applies it
  when mirroring a real display (`keepDisplayPowerOff`, `S/control/Controller.java:444-446`,
  `:680-683`, `:863`). A press of the phone's own button isn't caught.
- **The keyboard** (UHID) belongs to the main display: no display unique id is passed for 0
  (`S/control/Controller.java:182-209`).
- **Encoder limits**: if the encoder fails before the first frame, the server applies the
  encoder's size limits (`S/video/SurfaceEncoder.java:206-213`) or downsizes. The emulator's
  H.265 encoder took 1080x2400 down to 230x512; H.264 kept the full size (FINDINGS §19). So the
  app uses H.264 for the phone's screen.

With `flex_display=true` the `new_display` size and dpi are still the initial ones
(`S/video/NewDisplayCapture.java:94-115`). They are only constrained by `max_size`, not aligned
(`:135-137`). The display changes size only when the client sends RESIZE_DISPLAY (§6.2, §7).

### 2.4 Server output
- The server logs to the `adb shell` process: INFO and below to **stdout**, WARN and ERROR to
  **stderr**. Every line is prefixed `[server] ` (`S/util/Ln.java:17`, `:70`, `:78`, `:94`).
- **The virtual display id is only reported in the log**:
  `[server] INFO: New display: <w>x<h>/<dpi> (id=<N>)` (`S/video/NewDisplayCapture.java:238`).
  Phonestra parses this line. It needs the id for `wm size/density -d <id>` (§7) and for teardown
  checks. Fallback: the display whose `dumpsys display` uniqueId starts with
  `virtual:com.android.shell,2000,scrcpy` (FINDINGS §2).
- The server never wakes the phone for a new display. Power-on only applies to display 0
  (`S/control/Controller.java:231`), so **Phonestra sends `input keyevent KEYCODE_WAKEUP` first**
  (FINDINGS §5).

## 3. Tunnel and sockets

### 3.1 Socket name
`scrcpy_%08x` of the scid (`S/device/DesktopConnection.java:20`, `:47-54`;
`C/server.c:1074`). It is a Linux abstract socket on the device (`localabstract:`,
`C/adb/adb.c:257`, `:297`).

### 3.2 Reverse (default)
- `adb -s <serial> reverse localabstract:scrcpy_<scid> tcp:<port>` (`C/adb/adb.c:289-310`).
- The client then listens on `127.0.0.1:<port>` with backlog 1 (`C/adb/adb_tunnel.c:11-12`) and
  **accepts** the server's connections.
- The port range is 27183–27199 by default (`app/meson.build:213-214`). On a listen failure the
  reverse rule is removed and the next port is tried (`C/adb/adb_tunnel.c:16-75`).
- Order of the tunnel and the server start: tunnel first (`C/server.c:1083`), then the server
  (`:1091`), then connect (`:1111`). Listening before the server starts means no retry loop is
  needed.

### 3.3 Forward (fallback, or forced)
- `adb -s <serial> forward tcp:<port> localabstract:scrcpy_<scid>` (`C/adb/adb.c:249-270`), and
  the server is started with `tunnel_forward=true`. The server listens on the device and
  **accepts** (`S/device/DesktopConnection.java:64-90`). The client **connects** to
  `127.0.0.1:<port>`.
- A forward connection can succeed before the server listens. So with the default
  `send_dummy_byte=true` (`S/Options.java:87`), the server writes **one 0 byte on the first
  socket only** (`S/device/DesktopConnection.java:68-72`). The client reads that byte to know
  the connection is real. It retries 100 times, 100 ms apart (`C/server.c:489-538`,
  `:663-664`).
- scrcpy falls back from reverse to forward when `adb reverse` fails, e.g. over `adb connect`
  (`C/adb/adb_tunnel.c:125-145`). If `adb forward` fails on one port, it also walks the port
  range (`:78-114`).
- **Phonestra**: `TunnelMode { Auto, Reverse, Forward }`. `Auto` = reverse, then forward
  (D-006). Forward also lets a client in a container reach the Mac's adb server (D-014): set the
  tunnel host to the adb server's host.

### 3.4 Socket order and handshake
- Sockets are opened in the order **video, audio, control**, skipping disabled ones
  (`S/device/DesktopConnection.java:64-100`; client `C/server.c:613-707`). Phonestra Phase 1
  has video + control (audio off); from Phase 4d, video + audio + control when the session plays
  sound (§9). The forward tunnel's dummy byte still goes on the first socket only, video
  (`S/device/DesktopConnection.java:66-78`).
- Nagle is disabled on the control socket (`C/server.c:712`).
- Once all sockets are connected, the tunnel is removed: "we don't need the adb tunnel anymore"
  (`C/server.c:716-718`).
- **Device meta**: on the *first* socket (video for us), the server sends 64 bytes holding the
  device name, UTF-8, NUL-padded (`S/device/DesktopConnection.java:18`, `:155-165`). It is sent
  because `send_device_meta=true` by default (`S/Options.java:85`; `S/Server.java:107-109`). The
  client reads exactly 64 bytes and forces the last one to NUL (`C/server.c:595-610`).

## 4. Teardown
- scrcpy stops by interrupting the sockets (`C/server.c:1131-1146`). It then waits
  `WATCHDOG_DELAY` = 1 s for the server process (`:1149-1150`) and kills it after that ("on some
  devices, closing the sockets is not sufficient … while the device is asleep", `:1153-1162`).
- On the device, a broken pipe ends the encoder without a retry
  (`S/video/SurfaceEncoder.java:156-158`). The server's `finally` stops the processors and closes
  the connection (`S/Server.java:170-194`). The virtual display is released with the capture.
  With `vd_destroy_content=true` its apps are destroyed; otherwise Android moves them to display 0
  (FINDINGS §8 C4).
- Measured (FINDINGS §2, §5): the display is gone ~1 s after exit, even when the client is
  SIGKILLed.
- **Phonestra adds**: restore the settings it changed (`secure mirror_built_in_display`, §7). A
  restore journal on the computer repairs them on the next launch if Phonestra crashed.

## 5. Video stream (video socket)

### 5.1 Stream header
- First come **4 bytes: codec id** (`S/device/Streamer.java:48-55`, written once per stream,
  `S/video/SurfaceEncoder.java:102`), as a big-endian u32 (`C/demuxer.c:56-65`).
  | Codec | id | Ref |
  |---|---|---|
  | H.264 | `0x68323634` ("h264") | `S/video/VideoCodec.java:9`, `C/demuxer.c:21` |
  | H.265 | `0x68323635` ("h265") | `S/video/VideoCodec.java:10`, `C/demuxer.c:22` |
  | AV1 | `0x00617631` | `S/video/VideoCodec.java:12`, `C/demuxer.c:23` |
- Special ids: `0` means the stream is explicitly disabled by the device, and `1` means a
  configuration error, so the session must stop (`S/device/Streamer.java:57-66`,
  `C/demuxer.c:200-212`).
- **In 5.0.1 only the audio stream ever sends them.** `writeDisableStream` is called only from
  `S/audio/AudioEncoder.java:209`, `:271`, `:275` and `S/audio/AudioRawRecorder.java:30`, `:42`.
- A missing video encoder does something else: the server logs `Could not create default video
  encoder for <codec>` (`S/video/SurfaceEncoder.java:305`) and exits before the codec id. The
  client sees a closed socket and the server's last log lines.

### 5.2 Packets
Every packet starts with a **12-byte header** (`C/demuxer.c:12`, `S/device/Streamer.java:26`).
The top bit of byte 0 says which kind it is (`C/demuxer.c:121-124`).

**Session packet** (top bit 1). Video only, header only, no payload (`S/device/Streamer.java:91-105`,
`C/demuxer.c:76-89`, `:126-133`):
```
bytes 0-3   u32 flags: bit 31 = 1 (session), bit 0 = client-resized
bytes 4-7   u32 video width
bytes 8-11  u32 video height
```
- **The first packet after the codec id must be a session packet**, or the client aborts
  (`C/demuxer.c:237-255`). A session packet with width or height 0 is rejected too
  (`:251-255`).
- A session packet is sent every time the encoder (re)starts: at start, and after a capture reset
  (`S/video/SurfaceEncoder.java:106-150`, session meta at `:146`). A reset comes from a display
  property change (`wm size`, rotation) or a client request (`S/video/CaptureControl.java:7-10`;
  `S/video/NewDisplayCapture.java:244-256`).
- `client-resized` is set only for a reset caused by `RESIZE_DISPLAY`, which we don't use
  (`S/video/SurfaceEncoder.java:144-145`).
- **After every session packet, a new codec config packet follows, and the next frame is a key
  frame.** The decoder must be rebuilt from the new parameter sets and size (this is a mid-stream
  size change).

**Media packet** (top bit 0) (`S/device/Streamer.java:107-124`, `C/demuxer.c:91-114`, `:135-183`):
```
bytes 0-7   u64 pts_and_flags
              bit 63 = 0 (media packet)
              bit 62 = CONFIG     (S/device/Streamer.java:18,  C/demuxer.c:14)
              bit 61 = KEY_FRAME  (S/device/Streamer.java:19,  C/demuxer.c:15)
              bits 0-60 = PTS in µs (mask = KEY_FRAME - 1, C/demuxer.c:17)
bytes 8-11  u32 payload length (0 is invalid, C/demuxer.c:141-144)
payload     raw MediaCodec output
```
- A **config packet** (CONFIG set) carries no PTS: its header holds exactly `1<<62`
  (`S/device/Streamer.java:111-112`). For H.264 and H.265 it holds the parameter sets (SPS/PPS,
  plus VPS for HEVC) in **Annex-B** form (start codes), as MediaCodec emits them.
  - scrcpy prepends the config packet to the next media packet for H.26x
    (`C/demuxer.c:277-280`, `:316-323`).
  - **Phonestra** keeps them apart and hands the host a `VideoConfig` (parsed parameter sets +
    size) followed by frames. VideoToolbox needs exactly that: a format description from
    parameter sets, then length-prefixed samples.
- PTS comes from `MediaCodec.BufferInfo.presentationTimeUs` (`S/device/Streamer.java:84-89`).

### 5.3 Encoder settings worth knowing (`S/video/SurfaceEncoder.java`)
- I-frame interval 10 s (`:31`, `:320`).
- Repeat the previous frame after 100 ms (`:32`, `:322`). Despite that, a **static DeX desktop
  produced 0 fps for seconds at a time** (Phase 1, measured). A gap between frames is normal; it
  is not a stall.
- `KEY_FRAME_RATE` 60 is nominal only (`:315`). `KEY_LATENCY` = 1 outputs a frame as soon as one
  is queued (`:327-330`).
- **Size alignment**: the encoder's width and height alignment, or `min_size_alignment` if larger
  (`:79-95`). The display size is aligned to it (`S/video/NewDisplayCapture.java:137-145`), so
  the stream size can differ slightly from the requested preset. **Always trust the session
  packet's size**, not the preset.
- On encoder errors the server may retry, downsizing via `MAX_SIZE_FALLBACK`
  (`:36`, `:155-166`, `:191-200`). That would show up as a session packet with a smaller size.

## 6. Control socket

The control socket carries **device → client messages** that must be read continuously (else the
server blocks), and **client → server messages** (Phase 2+).

### 6.1 Device messages (`S/control/DeviceMessage.java:5-7`, writer `S/control/DeviceMessageWriter.java:13-40`, client parser `C/device_msg.c:19-72`)
| Type | Id | Layout after the type byte |
|---|---|---|
| CLIPBOARD | 0 | u32 length, UTF-8 text (max `(1<<18) - 5`, `DeviceMessageWriter.java:13-14`) |
| ACK_CLIPBOARD | 1 | u64 sequence |
| UHID_OUTPUT | 2 | u16 id, u16 size, data |

Phase 1 reads and logs these. With `clipboard_autosync=false` nothing should arrive.

### 6.2 Control messages (client → server), for Phase 2
Type ids: `S/control/ControlMessage.java:10-32`. Serialisation: `C/control_msg.c:104-209`. Max
size `1<<18` (`C/control_msg.h:15`).
| Message | Id | Layout after the type byte | Ref |
|---|---|---|---|
| INJECT_KEYCODE | 0 | u8 action, u32 keycode, u32 repeat, u32 metastate (14 bytes total) | `control_msg.c:107-112` |
| INJECT_TEXT | 1 | u32 len + UTF-8 (max 300 bytes, `control_msg.h:17`) | `:113-117` |
| INJECT_TOUCH_EVENT | 2 | u8 action, u64 pointer id, position (12), u16 pressure, u32 action button, u32 buttons (32 total) | `:118-127` |
| INJECT_SCROLL_EVENT | 3 | position (12), i16 hscroll, i16 vscroll (fixed point), u32 buttons (21 total) | `:128-141` |
| BACK_OR_SCREEN_ON | 4 | u8 action | `:142-144` |
| GET_CLIPBOARD | 8 | u8 copy key | `:145-147` |
| SET_CLIPBOARD | 9 | u64 sequence, u8 paste, u32 len + UTF-8 | `:148-153` |
| SET_DISPLAY_POWER | 10 | u8 on (**used in Phase 4**: the phone's screen off while connected. With a virtual display it acts on the main display, and scrcpy's CleanUp turns it back on when the server ends; server `S/control/Controller.java:857-870`) | `:154-156` |
| UHID_CREATE | 12 | u16 id, u16 vendor, u16 product, u8 len + name, u16 desc size + report descriptor | `:157-172` |
| UHID_INPUT | 13 | u16 id, u16 size, data | `:173-177` |
| UHID_DESTROY | 14 | u16 id | `:178-180` |
| RESET_VIDEO | 17 | – (**used in Phase 1**: key-frame request after a decode error; server `S/control/Controller.java:337-339`, `:872-877`) | `:202` |
| RESIZE_DISPLAY | 21 | u16 width, u16 height (flex displays only; **used in Phase 1** for presets; server `S/control/ControlMessageReader.java:182-184`, `S/control/Controller.java:413-414`, `:879-882`) | `:188-191` |
| SCAN_FILE | 22 | u32 len + UTF-8 path (max 256 bytes, `control_msg.h:21`). **Used in Phase 4**: after a dropped file is pushed, so MediaStore indexes it. Without it, the row exists but stays unscanned (no size or dimensions) | `:192-196` |

- Position = u32 x, u32 y, u16 screen width, u16 screen height (`control_msg.c:68-73`).
- Pointer ids: mouse `-1`, generic finger `-2`, virtual finger `-3` (`control_msg.h:23-27`).
- Semantics: §6.3.

### 6.3 Input and clipboard semantics (Phase 2)

**Positions.** Every positional message carries `x, y` in **video pixels** plus the video size
it was computed for (`C/control_msg.c:68-73`).
- The server maps the position to the display, and **drops the event if that size isn't the
  current video size** (`S/control/Controller.java:482-509`).
- So after a preset switch (new session packet, §5.2), the client must use the new size.

**Mouse (scrcpy's "SDK mouse")**, `C/mouse_sdk.c`:
- The pointer id is `-1` (mouse, `C/control_msg.h:23`; `S/control/Controller.java:75`).
- **Motion**: with no button held it is sent as `ACTION_HOVER_MOVE` = 7 (`C/android/input.h:256`),
  and only if hover is enabled. With a button held it is `ACTION_MOVE` = 2 (`:224`). Pressure is
  1.0, `buttons` = the current button state (`C/mouse_sdk.c:58-83`).
- **Click**: `ACTION_DOWN` = 0 / `ACTION_UP` = 1 (`C/android/input.h:211`, `:217`).
  - Pressure is 1.0 on down and 0.0 on up.
  - `action_button` is the button that changed; `buttons` is the state after the change
    (`C/mouse_sdk.c:85-105`).
- **Buttons**: PRIMARY 1, SECONDARY 2, TERTIARY 4, BACK 8, FORWARD 16
  (`C/android/input.h:693-701`; mapping `C/mouse_sdk.c:15-34`).
- **How the server injects it** (`S/control/Controller.java:512-620`):
  - A pointer `-1` event becomes a real *mouse* event (`SOURCE_MOUSE`, `TOOL_TYPE_MOUSE`) only
    for hover moves or when a non-primary button is involved. A plain left-button
    press/drag/release is injected as a **finger** on the touchscreen (`:533-544`).
  - In Phase 0 you confirmed that this drags and resizes DeX windows (FINDINGS §2).
  - For mouse events the server also synthesises `ACTION_BUTTON_PRESS` and
    `ACTION_BUTTON_RELEASE` (`:564-616`).
- **Pressure** is u16 fixed point of [0, 1] (`C/util/binary.h:70-78`; decoded at
  `S/control/ControlMessageReader.java:115`).

**Scroll** (`C/control_msg.c:128-141`, decoded at `S/control/ControlMessageReader.java:121-127`):
- `hscroll` and `vscroll` are floats in **[-16, 16]**, divided by 16, clamped and sent as i16
  fixed point of [-1, 1] (`C/util/binary.h:84-93`). The server multiplies by 16 again.
- It injects `ACTION_SCROLL` with `AXIS_HSCROLL`/`AXIS_VSCROLL` as `SOURCE_MOUSE`
  (`S/control/Controller.java:623-645`).
- One unit is one wheel notch; positive `vscroll` scrolls up. scrcpy passes SDL's wheel values
  through unchanged (`C/input_manager.c:1027-1031`). How trackpad deltas convert to notches is
  host tuning, not protocol.

**UHID keyboard** (the plan's keyboard, Architecture 6):
- `UHID_CREATE` (`C/control_msg.c:157-172`): u16 id, u16 vendor, u16 product, u8 name length +
  name (≤ 127 bytes), u16 descriptor size, descriptor.
  - scrcpy sends id `1` (`C/hid/hid_keyboard.h:18`), vendor and product 0 and no name
    (`C/uhid/keyboard_uhid.c:148-152`). The server then names the device "scrcpy"
    (`S/control/UhidManager.java:190`).
  - It creates a `UHID_CREATE2` device on bus `BUS_VIRTUAL` 0x06
    (`S/control/UhidManager.java:27`, `:31`, `:165-207`).
  - **Phonestra** sends the name **"Phonestra Keyboard"**. Android lists physical keyboards by
    name, so the phone-side layout choice sticks to a stable name.
- **Report descriptor**: scrcpy's boot-keyboard descriptor (`C/hid/hid_keyboard.c:54-125`).
  - 8 input modifier bits, 1 reserved byte, 5 LED output bits plus padding, and 6 key slots for
    usages 0 to 0x65 (`SC_HID_KEYBOARD_KEYS` = 0x66, `C/hid/hid_keyboard.h:16`).
- **Input report**: 8 bytes `[modifiers, 0, k1 … k6]` (`C/hid/hid_keyboard.c:18-26`), sent in
  `UHID_INPUT` (u16 id, u16 size, data; §6.2).
  - Modifier bits: LCtrl 0x01, LShift 0x02, LAlt 0x04, LGUI 0x08, RCtrl 0x10, RShift 0x20,
    RAlt 0x40, RGUI 0x80 (`:8-16`).
  - Key slots hold USB HID usage ids, page 7 (SDL scancodes are the same numbers).
  - More than 6 keys means the slots fill with ErrorRollOver 0x01 (`:28-29`, `:285-297`).
- **Key repeat is Android's job**: scrcpy drops the computer's auto-repeat events
  (`C/uhid/keyboard_uhid.c:64-69`).
- **LEDs**: Android writes an output report, which arrives as a `UHID_OUTPUT` device message.
  Byte 0 bit 0x01 is Num Lock and bit 0x02 is Caps Lock (`C/uhid/keyboard_uhid.c:91-100`).
  scrcpy uses it to re-sync Caps/Num Lock with the computer (`:40-51`).
- **The keyboard is tied to our display**, Android 15+: the server waits up to 1 s for the virtual
  display id and associates the UHID input port with its unique id
  (`S/control/Controller.java:182-213`; `S/control/UhidManager.java:272-280`). Confirmed on the
  phone: keys go to the DeX desktop, not the phone's own screen.
- **Characters come from the layout chosen *on the phone* for this keyboard.** A Mac British
  keyboard typed against Android's "English (UK)" layout (a PC layout) disagrees on `@`/`"`,
  `#`, `` ` ``/`§`. The host translates those (DECISIONS, Phase 2).

**Text clipboard** (`S/control/Controller.java`):
- With `clipboard_autosync=true`, the server sends a CLIPBOARD device message whenever the
  phone's clipboard changes (`:144-163`). It is meant to skip the changes it makes itself.
  **On One UI 9 our own text still comes back, and one phone change can be reported twice**
  (Phase 2, measured). The core drops both duplicates.
- **SET_CLIPBOARD** (`S/control/ControlMessageReader.java:138-144`; serialised at
  `C/control_msg.c:148-153`): u64 sequence, u8 paste, text.
  - The server sets the clipboard. If `paste` is set it presses `KEYCODE_PASTE` on our display.
  - **Ordering**: the server handles control messages one at a time, in order. A SET_CLIPBOARD
    written before a UHID Ctrl+V report is applied before the key reaches the app, with no need
    to wait for the ACK. scrcpy relies on the same (`C/uhid/keyboard_uhid.c:137-139`).
    If the sequence isn't `SEQUENCE_INVALID` = 0 (`S/control/ControlMessage.java:34`) it
    answers ACK_CLIPBOARD with that sequence (`S/control/Controller.java:707-727`).
  - Text is at most `(1<<18) - 14` bytes (`S/control/ControlMessageReader.java:16`).
- **GET_CLIPBOARD** (copy key: NONE 0, COPY 1, CUT 2; `S/control/ControlMessage.java:36-38`):
  - The server first presses `KEYCODE_COPY`/`KEYCODE_CUT` if asked.
  - With autosync on, the resulting change arrives as a normal CLIPBOARD message
    (`S/control/Controller.java:687-705`).
- **While the phone is locked, its clipboard reads as empty** (FINDINGS §6).

## 7. What Phonestra does around the protocol (not scrcpy)
| Step | Command | Why | Evidence |
|---|---|---|---|
| Wake | `adb shell input keyevent KEYCODE_WAKEUP` | The server doesn't wake for a new display | §2.4, FINDINGS §5 |
| Desktop mode | `settings get secure mirror_built_in_display` → remember → `settings put … 0`; restore at stop | Without it the patched display mirrors the phone | FINDINGS §2, D-013 |
| Windows below Android 17 | right after the display exists: `getprop ro.build.version.sdk`; below 37, `cmd window set-display-windowing-mode -d <id> 5` | The PR #7055 desktop flag is Android 17 only; without this DeX opens every app full screen there. Nothing to undo (no settings kept for a virtual display) | FINDINGS §21, D-029 |
| Preset switch | `adb shell wm density <dpi> -d <id>`, then RESIZE_DISPLAY `<w>,<h>` (§6.2) | The server resizes the flex display (`virtualDisplay.resize(w, h, current dpi)`, `S/video/NewDisplayCapture.java:356-373`); its encoder restarts → session packet with the client-resized bit (§5.2). Windows survive | FINDINGS §2, D-012 |
| ~~Preset switch with `wm size`~~ | (Phase 0 approach, **wrong**) | `wm size` only overrides the *logical* size. The display buffer stays at the old size, so the stream shows a cropped, offset picture: a black band at the top and the taskbar cut off | FINDINGS §2 |
| Before stop | `am stack list`, then `am stack remove <id>` for each non-home root task on the display | A task that existed before the session (Android reuses e.g. Settings) is moved onto our display inside a DeX "Desk". It survives the display's removal and leaks a window-manager display until reboot | FINDINGS §9 |
| Launching on a new display (tests) | wait until DeX's `Desk` task exists on the display, then `am start --display <id>` | An activity started earlier is moved into `MinimizedDesk_N` and stopped ~3 s later | FINDINGS §2 |
| Keep awake | server option `keep_active=true` | userActivity every 4 s | FINDINGS §5 |
| Identity | `adb -s <serial> shell getprop ro.serialno` | One phone = several serials | D-005 |
| Window tracking (Phase 4b) | `cmd activity stack list` every 3 s and after clicks: the app tasks inside our display's `Desk` | The windows to bring back after a drop or switch. Also the liveness probe: two failures with no video between end the session | FINDINGS §15, D-023 |
| Stop keeping windows (switch) | refresh the list, then stop without the task removal above | With `vd_destroy_content=false`, Android moves each window to display 0 as a hidden task with the same id | FINDINGS §15 |
| Restore windows | wait for the new display's `Desk`, then per window, bottom first: `cmd activity stack move-task <task> <desk> true`, `cmd activity task resize <task> <l t r b>` | `am display move-stack` fails ("Unknown rootTaskId"): the old Desk is gone | FINDINGS §15 |
| Restore windows below Android 17 | no `Desk` to wait for; per window, bottom first: `cmd activity display move-stack <task> <display>`, then `task resize` (remembered bounds, else the middle of the display) | Each window is its own root task on a freeform display | FINDINGS §21, D-029 |
| Wi-Fi transport | the phone's `adb-<serial>-<id>._adb-tls-connect._tcp` endpoint, which adb's mDNS connects by itself once paired. Never `_adb._tcp` | Encrypted, no port left open | D-023, FINDINGS §8, §15 |
| QR pairing | show `WIFI:T:ADB;S:phonestra-<10 a-z0-9>;P:<12 A-Za-z0-9>;;`; poll `adb mdns services` for `<name>._adb-tls-pairing._tcp`; `adb pair <ip:port> <password>` (retried once on "protocol fault") | Android Studio's format (`WiFiPairingServiceImplKt`) | FINDINGS §15 |

## 8. Phonestra helper protocol (ours, Phase 3, D-021)

Not scrcpy: this is between the core and our own helper jar, so there are no source references.
Everything is big-endian.
- **Start**:
  `adb shell CLASSPATH=/data/local/tmp/phonestra/helper.jar app_process / io.filtri.phonestra.helper.Main <version> <socket name> [--no-clipboard]`.
  `--no-clipboard`: app info only (Phase 4); the clipboard isn't watched and the APK isn't needed.
  The helper exits if `<version>` isn't its own. It logs to stdout with the prefix `[helper] `.
- **Socket**: the helper listens on `localabstract:phonestra_helper_<scid as %08x>`. The core runs
  `adb forward tcp:0 localabstract:…` (adb picks the port) and connects, retrying for up to 5 s.
  - adb accepts a forward connection before the helper listens, so **a connection counts only
    once HELLO has arrived**.
  - The forward is removed after HELLO, and the connection survives that.
  - One connection. The helper exits when it closes, or after 15 s with no connection.
- **Frame**: `u8 type, u32 length, payload[length]`. Unknown types are skipped.

| Type | Dir | Payload |
|---|---|---|
| 1 HELLO | helper → core | u32 protocol version (2 since Phase 4), UTF-8 helper version |
| 2 CLIP_IMAGE | helper → core | u8 mime length, mime (e.g. `image/jpeg`), image bytes (≤ 20 MB) |
| 3 SET_CLIP_IMAGE | core → helper | u8 mime length, mime, image bytes |
| 4 SET_KEYBOARD_LAYOUT | core → helper | u8 name length, device name ("Phonestra Keyboard"), UTF-8 layout descriptor |
| 5 RESULT | helper → core | u8 request type, u8 ok, UTF-8 message (errors are for the log). Also sent unasked with request type 2 when a phone image over 20 MB was skipped |
| 6 APP_INFO | core → helper | u16 icon size in px (16–512; the core asks for 96), u16 count, count × (u8 length, package name). A malformed request gets RESULT(6, ok=0) |
| 7 APP_INFO reply | helper → core | u16 count, count × (u8 length, package, u16 length, UTF-8 label, u32 length, PNG icon), in request order. Unknown packages get an empty label and icon. Icons are drawn on a transparent square (adaptive icons keep their shape) |

## 9. Audio stream (audio socket, Phase 4d)
Phonestra plays the phone's sound on the computer: `audio=true`, `audio_codec=opus`,
`audio_source=output`, `audio_bit_rate=128000` (§2.3). The server picks its capture and encoder in
`S/Server.java:119-136`.

### 9.1 Capture
- `output` records Android's REMOTE_SUBMIX (`S/audio/AudioSource.java:8`) through an AudioRecord
  (`S/audio/AudioDirectCapture.java:39-53`). While it records, **the phone's own speaker is
  silent**: the sound goes to the computer instead (FINDINGS §5: heard on the Mac with no lag
  noticed). It needs Android 11 or later (`S/audio/AudioDirectCapture.java:108-113`).
- (Not used) `playback` with `audio_dup=true` keeps the sound on the phone too, through an audio
  policy with `ROUTE_FLAG_LOOP_BACK_RENDER` (`S/audio/AudioPlaybackCapture.java:89-94`). It needs
  Android 13 (`:130-135`).
- Format, fixed: 48 kHz, stereo, 16-bit PCM in (`S/audio/AudioConfig.java:6-11`), read in
  blocks of at most 1024 frames (`:16`). The client assumes stereo 48 kHz too
  (`C/demuxer.c:261-264`).

### 9.2 Stream
- **Codec id** first: 4 bytes, big-endian (`S/device/Streamer.java:39-46`, written by the encoder's
  output thread, `S/audio/AudioEncoder.java:118`). Opus is `0x6f707573` ("opus",
  `S/audio/AudioCodec.java:8`; `C/demuxer.c:26`). AAC `0x00616163`, FLAC `0x666c6163`, raw
  `0x00726177` (`S/audio/AudioCodec.java:9-11`).
- Instead of a codec id, the server may write **`0`: audio is off for this session** (capture
  failed or unsupported; video goes on, `S/audio/AudioEncoder.java:207-210`, `:269-271`;
  `C/demuxer.c:199-205`). Or **`1`: configuration error** (`S/audio/AudioEncoder.java:273-275`;
  `C/demuxer.c:207-212`). scrcpy then stops. Phonestra keeps the video and reports no sound.
- **No session packet** on the audio stream: only video has one (`C/demuxer.c:236-259`).
- Packets use the video packet header (§5.2): u64 pts and flags, u32 size, big-endian
  (`S/device/Streamer.java:107-124`). The **first packet is a config packet** (flag bit 62). For
  Opus, the server has already cut it down to the 19-byte `OpusHead` (`S/device/Streamer.java:126-167`).
  The rest are Opus packets, about 20 ms each.
- **pts** is the phone's CLOCK_MONOTONIC in µs: AudioRecord's timestamp
  (`S/audio/AudioRecordReader.java:38-41`), or its estimate (`:42-52`), kept increasing
  (`:54-61`). Android's own Opus encoder rewrites pts as "now − packet duration"
  (`S/audio/AudioEncoder.java:134-150`, `:222-226`), monotonic too. Video pts come from the
  display's frame timestamps on the same clock, so audio and video pts can be compared directly.
- **Silence**: the Opus encoder produces **no packets** while nothing plays ("hard silences",
  `S/audio/AudioEncoder.java:222-224`). A gap in the stream is normal, not a loss.
- An audio I/O error on the phone ends the whole server, so the session ends like a video loss
  (`S/audio/AudioEncoder.java:164-169`; `S/Server.java:48-65`). A capture failure doesn't
  (`S/audio/AudioEncoder.java:162-163`).

### 9.3 Playback (scrcpy's client, for reference)
- Decodes with FFmpeg and plays through SDL with a target buffer of **50 ms** (120 ms for FLAC,
  `C/cli.c:3088-3099`) and a 10 ms output buffer (`C/options.c:72`).
- Clock drift between the phone and the computer is absorbed by resampling a little faster or
  slower to hold the target (`C/audio_regulator.c:35-60`). It waits for the target before playing (`:77-79`) and inserts silence on underflow (`:105`).
- No lip sync: audio plays as soon as its buffer allows; video is shown on arrival.


## 10. Finding Wireless debugging without mDNS (ours, D-026)
Not scrcpy: adb's own daemon. Source: AOSP `platform/packages/modules/adb`, `main` at commit
`1cf2f017d312f73b3dc53bda85ef2610e35a80e9`, kept read-only in `.ref/aosp-adb-1cf2f01/` (`A/`
below). For a network that doesn't pass the phone's mDNS announcements (FINDINGS §18).

### 10.1 The port
- Turning Wireless debugging on creates `TlsServer(0)` (`A/daemon/adb_wifi.cpp:157`): it binds
  **port 0**, so the kernel picks a free port (`:88`, read back with `socket_get_local_port`,
  `:94-99`). The port is therefore random, from `net.ipv4.ip_local_port_range`, and new each time
  Wireless debugging starts.
- adbd announces it as `_adb-tls-connect._tcp` (`:167`) and hands it to the system server
  (`adbd_send_tls_server_port`, `:169`), which shows it under "IP address & Port". **No system
  property holds it** (`service.adb.tls.port` was empty on the phone). The on/off switch is the
  property `persist.adb.tls_server.enable` (`:150`).
- Read on the phone (any `adb shell`, e.g. over USB), Phonestra takes: the listening sockets
  (`st` `0A`) in `/proc/net/tcp6` and `/proc/net/tcp` owned by adbd's user, uid 2000 (`shell`;
  FINDINGS §18), minus `getprop service.adb.tcp.port` (the unencrypted `adb tcpip` port, if any);
  `settings get global adb_wifi_enabled` (1 while on); `ip -f inet addr show wlan0`.

### 10.2 Telling Wireless debugging from anything else
One header each way, then Phonestra closes; connecting is `adb connect`'s job.
- Sent: adb's **CNXN** message. Header `struct amessage` (`A/types.h:148-155`): six u32,
  little-endian: `command` `A_CNXN` = `0x4e584e43` (`A/adb.h:43`), `arg0` `A_VERSION` =
  `0x01000001` (`A/adb.h:58`), `arg1` max payload `1024*1024` (`A/adb.h:34`), `data_length` 7,
  `data_check` (the payload's byte sum; ignored from version `0x01000001`, `A/adb.h:57`), `magic`
  = `command ^ 0xffffffff`. Payload `host::\0`.
- adbd's answer (`handle_new_connection`, `A/adb.cpp:407-433`):
  - on a **Wireless debugging (TLS) transport**: **`A_STLS`** = `0x534C5453` (`A/adb.h:49`) with
    `arg0` `A_STLS_VERSION` (`A/adb.cpp:420-424`, `send_tls_request` `:318-325`). Its transports
    are created with `use_tls` (`A/daemon/adb_wifi.cpp:142-144`).
  - on a plain transport (`adb tcpip`): `A_AUTH` = `0x48545541` (`A/adb.h:48`), or `A_CNXN` when
    authentication is off (`A/adb.cpp:425-430`). **Phonestra never connects to these.**
- Anything else, a bad `magic`, or no answer within the timeout: not adb.
