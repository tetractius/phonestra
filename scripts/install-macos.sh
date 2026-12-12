#!/usr/bin/env bash
#
# Install Phonestra on macOS (Apple Silicon) from a release zip, and sign it on this Mac.
#
#   bash install-macos.sh            # finds Phonestra-*-mac-arm64.zip next to this script or in ~/Downloads
#   bash install-macos.sh path/to/Phonestra-0.1.0-mac-arm64.zip
#
# What it does, and why (D-016):
#  1. unpacks the zip and checks it really is Phonestra for this Mac;
#  2. installs it to /Applications (PHONESTRA_DEST to change), replacing an older copy;
#  3. clears the quarantine flag, so macOS doesn't block the first open ("Apple could not verify…");
#  4. signs it with a certificate that lives only on this Mac ("Phonestra Local Signing", created
#     on the first run in your login keychain). macOS ties permissions such as Accessibility to the
#     app's signature; a certificate that stays the same keeps those permissions across updates;
#  5. checks whether adb is available (the app can download it), and opens the app.
#
# It never asks for or handles your password. macOS may show one keychain prompt the first time
# the certificate is used ("codesign wants to sign using key…"): choose "Always Allow".
set -euo pipefail

APP_NAME="Phonestra.app"
BUNDLE_ID="io.filtri.phonestra"
IDENTITY="Phonestra Local Signing"
DEST="${PHONESTRA_DEST:-/Applications}"
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"

say()  { printf '  %s\n' "$*"; }
step() { printf '\n==> %s\n' "$*"; }
die()  { printf '\nError: %s\n\n' "$*" >&2; exit 1; }

[ "$(uname -s)" = Darwin ] || die "This installer is for macOS."
[ "$(uname -m)" = arm64 ] || die "Phonestra needs a Mac with Apple Silicon (this one is $(uname -m))."

step "Looking for the download"
ZIP="${1:-}"
if [ -z "$ZIP" ]; then
  shopt -s nullglob
  for dir in "$HERE" "$HOME/Downloads"; do
    # Newest version first: sort -V on the file names.
    candidates=("$dir"/Phonestra-*-mac-arm64.zip)
    if [ ${#candidates[@]} -gt 0 ]; then
      ZIP="$(printf '%s\n' "${candidates[@]}" | sort -V | tail -1)"
      break
    fi
  done
  shopt -u nullglob
fi
[ -n "$ZIP" ] && [ -f "$ZIP" ] || die "Could not find Phonestra-<version>-mac-arm64.zip.
     Put it next to this script or in ~/Downloads, or pass its path:  bash $(basename "$0") <zip>"
say "Found $(basename "$ZIP")"

TMP="$(mktemp -d)"
trap 'rm -rf "$TMP"' EXIT

step "Unpacking"
ditto -xk "$ZIP" "$TMP" || die "Could not unpack the zip; the download may be incomplete."
[ -d "$TMP/$APP_NAME" ] || die "The zip does not contain $APP_NAME."
ID="$(/usr/libexec/PlistBuddy -c 'Print :CFBundleIdentifier' "$TMP/$APP_NAME/Contents/Info.plist" 2>/dev/null || true)"
[ "$ID" = "$BUNDLE_ID" ] || die "That app is not Phonestra (bundle id '$ID')."
VERSION="$(/usr/libexec/PlistBuddy -c 'Print :CFBundleShortVersionString' "$TMP/$APP_NAME/Contents/Info.plist")"
case "$(file -b "$TMP/$APP_NAME/Contents/MacOS/Phonestra")" in
  *arm64*) ;;
  *) die "That build is not for Apple Silicon." ;;
esac
# The release build is ad-hoc signed by CI: check it arrived intact before we re-sign it.
codesign --verify --strict "$TMP/$APP_NAME" 2>/dev/null ||
  die "The download's signature does not verify; it is probably damaged. Download it again."
say "Phonestra $VERSION, intact"

step "Installing to $DEST"
mkdir -p "$DEST" 2>/dev/null || true
[ -w "$DEST" ] || die "$DEST is not writable. Install for your user only instead:
     PHONESTRA_DEST=\"\$HOME/Applications\" bash $(basename "$0")"
if [ -d "$DEST/$APP_NAME" ]; then
  if pgrep -f "$DEST/$APP_NAME/Contents/MacOS/Phonestra" >/dev/null 2>&1; then
    # Ask it to quit properly so the phone's display and settings are restored.
    osascript -e 'tell application id "io.filtri.phonestra" to quit' >/dev/null 2>&1 || true
    for _ in 1 2 3 4 5 6 7 8 9 10; do
      pgrep -f "$DEST/$APP_NAME/Contents/MacOS/Phonestra" >/dev/null 2>&1 || break
      sleep 0.5
    done
    pkill -f "$DEST/$APP_NAME/Contents/MacOS/Phonestra" 2>/dev/null || true
    say "Quit the running copy."
  fi
  rm -rf "$DEST/$APP_NAME"
  say "Replaced the existing copy."
fi
ditto "$TMP/$APP_NAME" "$DEST/$APP_NAME" || die "Could not copy the app to $DEST."
APP="$DEST/$APP_NAME"

step "Clearing the quarantine flag"
xattr -cr "$APP"
say "Done."

step "Signing with this Mac's certificate"
# Our certificate is self-signed, so macOS lists it as "not trusted". codesign can still use it
# (tested, D-016), and nothing needs to trust it: only the signature's stability matters.
find_identity() {
  # awk reads to the end (no early exit): under pipefail a SIGPIPE in `security` would abort.
  security find-identity -p codesigning 2>/dev/null |
    awk -v n="\"$IDENTITY\"" 'index($0, n) && !found { print $2; found = 1 }'
}
SHA1="$(find_identity)"
if [ -z "$SHA1" ]; then
  say "Creating \"$IDENTITY\" in your login keychain (first install only)."
  CERT_DIR="$TMP/cert"; mkdir -m 700 "$CERT_DIR"
  # (Not `tr </dev/urandom | head`: under pipefail, tr's SIGPIPE would abort the script.)
  PASS="$(/usr/bin/openssl rand -hex 16)"
  /usr/bin/openssl req -x509 -newkey rsa:2048 -sha256 -days 3650 -nodes \
    -keyout "$CERT_DIR/key.pem" -out "$CERT_DIR/cert.pem" \
    -subj "/CN=$IDENTITY/O=Phonestra (this Mac only)" \
    -addext "basicConstraints=critical,CA:false" \
    -addext "keyUsage=critical,digitalSignature" \
    -addext "extendedKeyUsage=critical,codeSigning" >/dev/null 2>&1 ||
    die "Could not create the certificate with /usr/bin/openssl."
  /usr/bin/openssl pkcs12 -export -inkey "$CERT_DIR/key.pem" -in "$CERT_DIR/cert.pem" \
    -name "$IDENTITY" -out "$CERT_DIR/identity.p12" -passout "pass:$PASS" >/dev/null 2>&1 ||
    die "Could not package the certificate."
  # -T: codesign may use the key without asking each time.
  security import "$CERT_DIR/identity.p12" -k "$HOME/Library/Keychains/login.keychain-db" \
    -P "$PASS" -T /usr/bin/codesign >/dev/null ||
    die "Could not add the certificate to your login keychain."
  rm -rf "$CERT_DIR"
  SHA1="$(find_identity)"
  [ -n "$SHA1" ] || die "The certificate was imported but is not usable for code signing."
fi
say "Using \"$IDENTITY\" ($SHA1)."
codesign --force --options runtime --timestamp=none --sign "$SHA1" --identifier "$BUNDLE_ID" "$APP" 2>"$TMP/codesign.err" ||
  die "Signing failed: $(cat "$TMP/codesign.err")
     If macOS asked for keychain access and you chose Deny, run the installer again and choose Always Allow."
codesign --verify --strict "$APP" 2>/dev/null || die "The signed app does not verify."
say "Signed. macOS will remember Phonestra's permissions across updates."

step "Checking for adb"
ADB=""
for c in "$(command -v adb 2>/dev/null || true)" \
         "$("${SHELL:-/bin/zsh}" -lc 'command -v adb' 2>/dev/null || true)" \
         "${ANDROID_HOME:+$ANDROID_HOME/platform-tools/adb}" \
         "$HOME/Library/Android/sdk/platform-tools/adb" \
         /opt/homebrew/bin/adb /usr/local/bin/adb \
         "$HOME/Library/Application Support/Phonestra/platform-tools/adb"; do
  if [ -n "$c" ] && [ -x "$c" ]; then ADB="$c"; break; fi
done
if [ -n "$ADB" ]; then
  say "Found $ADB ($("$ADB" version 2>/dev/null | sed -n 1p))."
else
  say "adb was not found. Phonestra needs it to talk to the phone: the app offers to download"
  say "it from Google on first launch (17 MB). Or install it yourself with Homebrew:"
  say "    brew install --cask android-platform-tools"
fi

step "Opening"
open "$APP"

cat <<TEXT

Installed: $APP (version $VERSION)

On the phone, the first time:
  * Settings > About phone > Software information: tap "Build number" 7 times
    to enable Developer options; then Settings > Developer options > USB debugging: on.
  * Plug in the cable and allow USB debugging for this Mac ("Always allow").
  * Samsung's Auto Blocker must be off (Settings > Security and privacy > Auto Blocker).

Re-running this installer with a newer zip upgrades in place and keeps the same signature.
TEXT
