# Phase 2 test checklist: Input + text clipboard

Phase 2 is done when you can write an email in DeX using only the Mac keyboard and trackpad, with
text copy-paste between macOS and DeX, at any window size (ROADMAP).

## Before you start
- Phonestra 0.2 installed (`bash ~/Downloads/install-macos.sh`), phone connected and unlocked.
- The phone's layout for "Phonestra Keyboard" must be **English (UK)**. On your phone this was
  set during the Phase 2 tests. On another phone: Settings › General management › Physical
  keyboard › "Phonestra Keyboard" › English (UK), while Phonestra is connected. In Phonestra,
  Keyboard › Phone Layout must show the same (English (UK) is the default).

## App shortcuts moved (D-020)
While the phone's desktop has focus, ⌘-keys go to the phone (⌘C/⌘V/⌘W/⌘Z… act as Ctrl+…).
Phonestra's own shortcuts use ⌃⌘:

| Action | Shortcut |
|---|---|
| Connect / Disconnect | ⌃⌘K / ⌃⌘⇧K |
| Presets 1–4 | ⌃⌘1–4 |
| Actual Size / Fit to Screen | ⌃⌘0 / ⌃⌘9 |
| Close window / Minimize / Hide | ⌃⌘W / ⌃⌘M / ⌃⌘H |
| Quit Phonestra | ⌘Q |
| Close the focused app **on the phone** | ⌘⌥Q (= Alt+F4) |
| App switcher (previous / next window) | ⌥Tab / ⇧⌥Tab (hold ⌥, press Tab repeatedly) |
| DeX desktop overview | ⌃⌥Tab |
| App drawer + search **on the phone** | tap ⌘ alone |

## Tests
| # | Do | Expected |
|---|---|---|
| 1 | Move the pointer over DeX | DeX reacts to hover (taskbar icons highlight); note whether you see one pointer or two |
| 2 | Click a taskbar icon; double-click a desktop icon; right-click the desktop | Apps open; the right-click menu appears |
| 3 | Drag a window by its title bar; resize it from a corner | Moves and resizes smoothly |
| 4 | Two-finger scroll in Settings or a web page, both directions; then sideways in something wide | Scrolls the right way at a comfortable speed (tell me if too fast/slow) |
| 5 | Open an email app (Gmail or Samsung Email) and write a message: subject, a few lines, Return for new lines, Backspace, arrow keys, Shift+arrows to select | Everything types as on the Mac |
| 6 | With the **U.S.** input source type `Hello, World! @ # " ~ \| \ ` and ⌥3; then press Fn to switch to **British** and type `£ @ "` | Exactly those characters appear on the phone (⌥3 on U.S. gives £) |
| 7 | ⌘A, ⌘C, ⌘X, ⌘V, ⌘Z inside the email text | Select all / copy / cut / paste / undo work |
| 8 | Copy a sentence on the Mac (any app), then ⌘V in the email on the phone | The sentence is pasted |
| 9 | Select text on the phone, ⌘C, then ⌘V in a Mac app (TextEdit, Notes) | The text arrives on the Mac |
| 10 | Caps Lock on, type, Caps Lock off | Capitals while on; the phone follows the Mac's Caps Lock |
| 11 | ⌘⌥Q on a DeX app; ⌥Tab (several times while holding ⌥), ⇧⌥Tab; ⌃⌥Tab twice; tap ⌘ alone, then type an app name | ⌘⌥Q closes that app (Alt+F4). ⌥Tab switches to the previous app (n presses = n-th); ⇧ goes backwards. ⌃⌥Tab opens DeX's desktop overview and closes it again (or click a window / Esc). A lone ⌘ opens the app drawer; typing searches |
| 12 | Resize the Phonestra window small and large, and Actual Size; repeat a click and a drag | Clicks land exactly where the pointer is at every size |
| 13 | Switch preset (⌃⌘2, then ⌃⌘1) and click again | Clicks still land correctly |
| 14 | Click another Mac app, type there, come back | Nothing typed on the Mac reaches the phone; no key stays "stuck" on the phone |

## Known limits in Phase 2
- Apps with secure windows (banking, authenticators, messengers with screen security) show black:
  Android doesn't allow capturing them.
- No classic Alt+Tab switcher on the DeX display (One UI limitation); ⌥Tab opens the window
  overview instead.
- ⌘Tab, ⌘Space and other system shortcuts stay with macOS until Phase 4.
- Images on the clipboard: Phase 3.
