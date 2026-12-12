# Phase 4b test checklist: Wi-Fi

Phase 4b is done when, after pairing once, you open Phonestra on a later day with the phone
locked on your desk, on the same Wi-Fi, and get DeX in ≤ 5 s without touching the phone (as
long as Wireless debugging is still on). Typing and scrolling must feel usable at 1080p, and a
short Wi-Fi drop must recover without losing your DeX windows (plan, D-023).

## Before you start
- Phonestra 0.5 installed. Phone and Mac on the same Wi-Fi.
- On the phone: Settings › Developer options › **Wireless debugging** on. This Mac is already
  paired from Phase 0; test 1 pairs it again, which does no harm.

## Tests
| # | Do | Expected |
|---|---|---|
| 1 | Device › Pair Phone over Wi-Fi…; on the phone: Wireless debugging › **Pair device with QR code**; scan | "✓ Paired" within a few seconds |
| 2 | Same window, "Pairing Code" tab; on the phone: **Pair device with pairing code** | The address fills in by itself; type the 6 digits → "✓ Paired" |
| 3 | Quit Phonestra, unplug the phone, lock it, put it down. Open Phonestra | DeX in ≤ 5 s, over Wi-Fi (subtitle "Wi-Fi · … fps · … Mbit/s"). **Tell me what the window shows**: the lock screen (unlock it there with your PIN), or DeX straight away. Android may not lock Phonestra's display at all (FINDINGS §15); that is a security question for you |
| 4 | Type a paragraph, scroll a long page, drag a window | Usable at 1080p (Preset ▸ 1920×1080); tell me how it feels compared with USB |
| 5 | Quality ▸ Wi-Fi Bit Rate ▸ 4, then 16 | Reconnects in a moment with the same windows; note which feels best |
| 6 | Unplugged, open 3 apps. On the Mac, turn Wi-Fi off for 15 s, then on | "The Wi-Fi connection dropped. Reconnecting… Your windows are kept.", then DeX again **with the same 3 windows** in the same places. Android sometimes closes one in the move; Phonestra then says "1 window closed on the phone…" |
| 7 | While on Wi-Fi, plug in the cable | A bar: "Your phone is plugged in. [Switch to USB]"; click → USB, same windows |
| 8 | While on USB, unplug | "The USB cable was unplugged. Your windows are kept. [Continue over Wi-Fi]"; click → Wi-Fi, same windows |
| 9 | Copy an image on the Mac, ⌘V in Samsung Notes over Wi-Fi; copy text both ways | Works as over USB |
| 10 | ⌥Tab over Wi-Fi | The app icons appear as over USB |
| 11 | Turn Wireless debugging off on the phone | Phonestra says what to tap to turn it back on |
| 12 | Menu-bar icon | "Connected to SM-S928B over Wi-Fi · 1920×1080 · 60 fps · 7.9 Mbit/s" |
| 13 | Over Wi-Fi, Device › Disconnect. Leave it 5 minutes | It stays disconnected (the phone's Wi-Fi coming and going doesn't reconnect it). Plugging in, or Connect, does |
