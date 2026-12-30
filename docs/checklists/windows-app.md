# Windows app test: the phone's DeX desktop in a window (D-028)

The first Windows build of Phonestra's app: the phone's DeX desktop in a window, with keyboard
and mouse. Sound, clipboard, files, Wi-Fi pairing and menus come in the next builds.

## What you need
- Windows 10 or 11, 64-bit. Nothing to install: GTK and GStreamer come inside the zip.
- adb. If you did the command-line test, it's already in `%LOCALAPPDATA%\Phonestra`;
  otherwise run that test's `phonestra-cli.exe get-adb --yes` once.
- The phone connected to adb over Wi-Fi as in the command-line test (`pair` once, then
  `connect-address` with the address Wireless debugging shows). Over a USB cable Windows would
  also need Samsung's USB driver.
- **Quit Phonestra on the Mac**, so it doesn't use the phone at the same time.

## Steps
1. Unzip `phonestra-windows.zip` and open `bin\phonestra.exe`. If Windows warns that it doesn't
   know the app, choose **More info › Run anyway** (the app isn't signed).
2. **Self-test first** (optional): in PowerShell in the `bin` folder,
   `$env:PHONESTRA_SELFTEST=1; .\phonestra.exe; Remove-Item Env:PHONESTRA_SELFTEST`.
   Expected: `self-test: ok`, and the H.265 or H.264 decoders found.
3. Start `phonestra.exe`. The window says to connect the phone, then shows the DeX desktop.
4. Click, right-click, drag a window, scroll.
5. Type in a text field: letters, Shift, the arrows, Backspace. Then AltGr characters of your
   layout (on an Italian keyboard: AltGr+ò for @, AltGr+à for #). Ctrl+C / Ctrl+V go to the
   phone as Ctrl+C / Ctrl+V.
6. Close the window. The phone's settings are put back.
7. Send Claude `%LOCALAPPDATA%\Phonestra\phonestra-gtk.log`, and what worked and what didn't.
   The log has a line every 10 s with the video's delay through GStreamer: it should stay well
   under 100 ms.
