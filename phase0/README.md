# Phase 0 — feasibility spike (no app code)

Raw outputs land in `phase0/out/<step>/` (gitignored); conclusions go to `/FINDINGS.md`.
Interactive steps read answers from the terminal, so run them in iTerm2 (not through Claude).

| Step | Script | Who runs it | Needs |
|---|---|---|---|
| 0 | `00-setup.sh` | Claude | phone on USB |
| 1 | `10-presets.sh` (then `CODEC=h264 … 3840x2160/320 1920x1200/200`) | Claude | phone on USB, watch the windows if you like |
| 2 | `20-input.sh` | you | type/point in DeX, answer prompts |
| 2b | `25-windows.sh` (PR #7055 server, mirroring off) | you | try DeX windows, answer prompts |
| 2c | `26-auto-windows.sh` | Claude | phone on USB, unattended |
| 3 | `30-power-audio.sh` | you (≈10 min) | answers about the phone screen and audio |
| 4 | `40-clipboard.sh` | you | copy images in DeX, paste in 3 apps |
| 5 | `50-linux-check.sh` | you, on the Linux box (deferred, D-014) | paste `out/50-linux/report.txt` back |
| 6 | `60-wireless.sh` | you | same Wi-Fi; pairing code from the phone |

Environment knobs: `PRESET=1920x1200/200`, `PHONESTRA_TRANSPORT=usb|wifi`,
`ANDROID_SERIAL=…`, `NONINTERACTIVE=1` (skip prompts).

Before starting: phone unlocked, USB debugging authorised ("Always allow from this computer"),
Samsung **Auto Blocker** off (Settings > Security and privacy > Auto Blocker), since it blocks
USB commands.

`40-clipboard.sh` installs a throwaway APK `phonestra.spike`; remove it afterwards with
`adb uninstall phonestra.spike`. `30-power-audio.sh` temporarily sets the screen timeout to
30 s and restores it on exit.
