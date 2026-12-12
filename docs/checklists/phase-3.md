# Phase 3 test checklist: Image clipboard

Phase 3 is done when a macOS screenshot (⌘⌃⇧4) pastes into a DeX app, and an image copied in
DeX pastes into Preview (File › New from Clipboard), with no loops or duplicate pastes
(ROADMAP).

## Before you start
- Phonestra 0.3 installed, phone connected and unlocked.
- The first connection installs a tiny companion app on the phone, "io.filtri.phonestra.clipboard"
  (no icon, no permissions). It takes about 5 s once.
- Clipboard menu: **Share Images** ✓ and **Remove Location from Phone Photos** ✓ (both default).

## Tests
| # | Do | Expected |
|---|---|---|
| 1 | ⌘⌃⇧4, select an area (a screenshot to the clipboard); in DeX open Samsung Notes, new note, ⌘V | The screenshot is pasted into the note |
| 2 | Same screenshot: ⌘V into a Gmail draft body (don't send) | Pasted, or tell me what happens |
| 3 | In DeX, open Gallery, a photo › Copy (or long-press › Copy); on the Mac, Preview › File › New from Clipboard | Preview opens the photo |
| 4 | In Preview: Tools › Show Inspector › the (i) tab: is there a GPS section? | No GPS (location removed); turn the menu switch off and repeat to see it kept |
| 5 | Copy a few images in a row in both directions; then copy text | Each paste is the latest thing copied; nothing bounces back; text still works |
| 6 | Clipboard › Share Images off; copy a screenshot; ⌘V on the phone | No image goes to the phone (text still does) |
| 7 | Copy a big photo (a 50-megapixel shot, if you have one) on the phone | Arrives on the Mac, or is skipped if over 20 MB (logged) |
