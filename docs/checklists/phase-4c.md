# Phase 4c test checklist: self-contained adb and Phones on Wi-Fi

Phase 4c is done when a Mac without Homebrew's adb gets to DeX from the app alone, and a phone
on the Wi-Fi can be picked from a list and connected (D-024).

## Before you start
- Phonestra 0.6 installed.
- Tests 1–3 need the app not to find your adb. Easiest: quit Phonestra and run it once as
  `PHONESTRA_IGNORE_INSTALLED_ADB=1 /Applications/Phonestra.app/Contents/MacOS/Phonestra`
  (it then only looks in Application Support). Your Homebrew adb stays untouched.

## Tests
| # | Do | Expected |
|---|---|---|
| 1 | Start Phonestra as above | The window says adb isn't on this Mac, with **Download adb…** (no error alert) |
| 2 | Click it; read the dialog; **Read Google's Terms** | It names Platform-Tools 37.0.3, 16.6 MB, dl.google.com and where adb goes; the terms open in the browser |
| 3 | **Download** | "Downloading adb from Google… n%", then it finds the phone and connects within a few seconds. `~/Library/Application Support/Phonestra/platform-tools/` has `adb`, `NOTICE.txt` and `source.properties` only |
| 4 | Quit; open Phonestra normally | Works as before (the log's first `core:` line shows which adb it uses: yours from Homebrew) |
| 5 | Device › Phones on Wi-Fi… | Your phone: "SM-S928B — R5CX… · <IP> — Connected over Wi-Fi" (or "Paired with this Mac") with **Connect**. It stays listed while connected (it doesn't come and go) |
| 6 | Connected over USB: **Connect** on your phone | Switches to Wi-Fi with the same windows; the button turns **In Use** |
| 7 | On the phone: Wireless debugging › **Pair device with pairing code** | Within ~2 s the row says "Showing a pairing code" only if the phone isn't paired yet; a paired phone keeps **Connect** |
| 8 | (If you have a second Android phone) turn on its Wireless debugging | It appears as "Android phone — … — Not paired with this Mac" with **Pair…**; pairing it then shows **Connect**; **Connect** switches Phonestra to it |
| 9 | Turn Wireless debugging off on your phone | It disappears from the list within about 10 s; "No phones found yet…" says what to turn on |
| 10 | Unplugged, nothing connected: the window's **Phones on Wi-Fi…** button | Opens the same list |

Already run by Claude with dev actions on 2026-12-12 (the dialog skipped): 3 (download, check
and unzip in 1.5 s, then connected over USB), 5 and 6 (USB → Wi-Fi in 2 s, 2 of 2 windows
back). The dialog, the terms link and tests 7–10 need you.
