# Windows test: the core on your Windows laptop (D-028)

What this checks: that Phonestra's core works on Windows. It downloads adb, pairs with the phone
over Wi-Fi, starts a DeX session and receives its video and sound, then stops cleanly, leaving
no stray adb behind. You won't see the phone's screen on the laptop: that is the Windows app,
the next step. This is the command-line tool the app will be built on.

## What you need
- Windows 10 (version 1803 or later) or Windows 11, 64-bit. **Nothing to install**: the tool
  downloads Google's adb itself, and Windows already has the `curl` and `tar` it uses.
- The phone and the laptop on the same Wi-Fi. On the phone, **Wireless debugging** on
  (Settings > Developer options > Wireless debugging).
- **Quit Phonestra on the Mac** during the test, so the Mac doesn't connect to the phone at
  the same time.
- No cable needed. (Over a USB cable, Windows would also need Samsung's USB driver.)

## Steps
1. **Get the tool.** On the laptop, sign in to GitHub and open the pull request "Windows test
   build". Then open **Checks > Build**, and in the run's **Summary** under **Artifacts**,
   download **phonestra-cli-windows**. Unzip it (right-click > Extract All).
2. **Open a terminal there.** Open the unzipped folder, click the address bar, type
   `powershell` and press Enter.
3. **Download adb** (about 8 MB from Google, checked against the pinned SHA-256s):
   ```
   .\phonestra-cli.exe get-adb --yes
   ```
   Expected: `installed C:\Users\<you>\AppData\Local\Phonestra\platform-tools\adb.exe`.
4. **Check the tool's files:**
   ```
   .\phonestra-cli.exe info
   ```
   Expected: lines for adb, server, helper and apk, the last three ending in `verified`.
5. **Pair with the phone.** On the phone: Wireless debugging > **Pair device with pairing
   code**. It shows a 6-digit code and an address such as `192.168.1.50:37000`. While it shows
   them, type (with your numbers):
   ```
   .\phonestra-cli.exe pair --code 123456 --address 192.168.1.50:37000
   ```
   If Windows Firewall asks about adb, allow it on private networks.
6. **Connect.** The Wireless debugging screen itself shows **IP address & Port**, with a
   different port from the pairing one:
   ```
   .\phonestra-cli.exe connect-address 192.168.1.50:41234
   ```
7. **See the phone:**
   ```
   .\phonestra-cli.exe devices
   ```
   Expected: your phone's model, with a `wifi` entry that is `ready`.
8. **A 20-second DeX session:**
   ```
   .\phonestra-cli.exe stream --seconds 20 --stats --audio
   ```
   The phone starts a DeX desktop that only the tool sees. Every second the tool prints a line
   such as `t=5s fps=30 kbps=2400`, then a `summary:` line and a `stop report:` line. Expected:
   frames in the summary, sound packets in the audio lines, `settings_restored=true` in the
   stop report, and no error.
9. **Stopping the hard way.** Run it without a time limit and press **Ctrl+C** after about 10
   seconds:
   ```
   .\phonestra-cli.exe stream --stats
   ```
   Then:
   ```
   tasklist /fi "imagename eq adb.exe"
   .\phonestra-cli.exe repair
   ```
   Expected: `tasklist` shows **one** `adb.exe`, adb's own server, which stays running by design.
   `repair` puts back the DeX setting that Ctrl+C left changed on the phone.
10. **Send Claude** the terminal output of steps 8 and 9 (copy and paste, or a screenshot), and
    any step that failed, with its error.

## Afterwards
- To stop adb's server: `& "$env:LOCALAPPDATA\Phonestra\platform-tools\adb.exe" kill-server`.
- To remove everything: delete the unzipped folder and `%LOCALAPPDATA%\Phonestra`. The
  laptop's pairing shows on the phone under Wireless debugging > Paired devices; you can
  forget it there.
