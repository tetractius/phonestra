# Phase 4d test checklist: sound

Phase 4d is done when the phone's music and videos play on the Mac without dropouts, close
enough to the picture that speech looks right (D-025).

## Before you start
- Phonestra 0.7 installed, phone connected over USB.
- Use your own music or a video on the phone. Nothing is recorded; the app's log only counts
  packets and dropouts.

## Tests
| # | Do | Expected |
|---|---|---|
| 1 | Device menu | **Play Phone Sound on This Mac** is ticked (on by default) |
| 2 | Play music on the phone (from DeX) | It plays on the Mac's speakers; the phone itself stays silent |
| 3 | Play a video of someone talking, for a minute | Lips and voice look in step (sound is ~50 ms behind the picture on USB); no clicks or gaps |
| 4 | Change the Mac's volume; then the phone's media volume (from DeX) | The Mac's volume works as usual. Note whether the phone's volume changes the level too |
| 5 | Plug headphones into the Mac, or pick another output in Control Centre, while playing | The sound moves to them within a second or two and keeps playing |
| 6 | Untick **Play Phone Sound on This Mac** while playing | The window reconnects in ~2 s with your windows; the sound now comes from the phone |
| 7 | Tick it again | Reconnects; the sound is back on the Mac |
| 8 | Switch to Wi-Fi (Device › Switch to Wi-Fi) and play the video again | Plays without dropouts; sound and picture in step |
| 9 | Pause playback for a minute, then resume | The sound resumes at once, no burst or delay |
| 10 | Disconnect | The phone plays its own sound again |

The log (`~/Library/Application Support/Phonestra/phonestra.log`) has an `audio:` line every 5 s
while sound plays: dropouts ("underflows"), the buffer, and "A/V" (how far the sound trails the
picture).

Already run by Claude with generated beeps on 2026-12-12 (FINDINGS §17): the stream, USB and
Wi-Fi playback without dropouts at 50 / 80 ms, the A/V offset, and tests 6–7 by dev action. Your
ears are needed for 2–5, 8 and 9.
