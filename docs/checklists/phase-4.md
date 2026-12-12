# Phase 4 test checklist: Everyday use

Phase 4 is done when Phonestra connects on its own when you plug the phone in, lives in the menu
bar, switches phone apps with ⌥Tab (and ⌘Tab) showing their icons, turns the phone's screen off
while connected, and copies dropped files to the phone (ROADMAP, D-022).

## Before you start
- Phonestra 0.4 installed. The first session asks for the **Accessibility** permission, needed
  for ⌘Tab and ⌘Space: System Settings › Privacy & Security › Accessibility › Phonestra on. The
  grant survives updates.
- Have 3 or more apps open on the DeX desktop.

## Tests
| # | Do | Expected |
|---|---|---|
| 1 | Quit Phonestra, unplug the phone, start Phonestra, plug the phone in | Connects by itself within a few seconds |
| 2 | Device › Disconnect, wait 10 s | Stays disconnected (no reconnect while plugged in) |
| 3 | Unplug and plug in again | Connects by itself |
| 4 | Menu-bar icon: open its menu | Status line ("Connected to SM-S928B · 1920×1200 · 60 fps"), Connect/Disconnect, Show Window, presets, the two switches, Quit |
| 5 | Close the window (red button), then menu-bar › Connect | The window comes back and connects |
| 6 | While connected, look at the phone | Its screen is off; the DeX window keeps running smoothly |
| 7 | Disconnect (or quit) | The phone's screen comes back on |
| 7b | While connected, press the phone's power button once, then again | The first press puts the phone to sleep (the stream pauses); the second wakes it with the screen on. Tell me if that is annoying |
| 8 | Hold ⌥, press Tab a few times, release | A panel of app icons; the selection moves; on release that app comes to the front |
| 9 | Quick ⌥Tab (tap) | The previous app comes to the front |
| 10 | Hold ⌥, Tab, then Esc | The panel closes; nothing changes |
| 11 | Hold ⌘, press Tab | The same panel; the Mac's own app switcher does **not** appear; releasing ⌘ doesn't open the app drawer |
| 12 | ⌘Space | The phone's app drawer (type to search); Spotlight does **not** open |
| 13 | In a text field on the phone: ⌃← / ⌃→ | Moves by word; the Mac doesn't switch Spaces |
| 14 | ⌃⌥⌘Esc, then ⌘Tab | The Mac's app switcher again; Keyboard › Capture System Shortcuts is off; turn it back on |
| 15 | Click another Mac app, press ⌘Tab / ⌘Space there | The Mac's own switcher and Spotlight, as usual |
| 16 | Fn/🌐 or ⌃Space to switch to British, type `£` on the phone | `£` (input-source switching is never captured) |
| 17 | Drag a photo and a PDF from Finder onto the window | "Copied 2 files to Download"; both appear in My Files › Download, and the photo appears in Gallery |
| 18 | Drop the same photo again | Saved as "name (2).jpg"; nothing overwritten |
| 19 | Drop a folder | "Only files can be copied…" |
