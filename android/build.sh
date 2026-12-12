#!/usr/bin/env bash
# Build Phonestra's phone-side artefacts (Phase 3, D-021) with the raw SDK tools (javac, d8,
# aapt2, zipalign, apksigner), as for the Phase 0 spike and the server (D-003, D-018). No Gradle,
# no libraries.
#
#   android/out/phonestra-helper.jar     the helper (app_process, shell user; PROTOCOL.md §8)
#   android/out/phonestra-clipboard.apk  the companion APK io.filtri.phonestra.clipboard
#
# Both are committed with their SHA-256s in manifest.toml [phone_helper] and in
# crates/phonestra-core/src/resources.rs (HELPER_SHA256, APK_SHA256), so app builds and CI need no
# Android SDK. Re-run this only when android/ changes, then copy the printed checksums there.
#
#   android/build.sh               build into android/out/, print the SHA-256s, compare with manifest.toml
#   android/build.sh --out DIR     build into DIR instead (tests; e.g. APK_VERSION_CODE=2 android/build.sh --out …)
#
# Reproducible: building twice gives identical bytes for the same toolchain (JDK 17, build-tools
# 36.0.0, platform 35) and, for the APK, the same signing key. Zip entries get fixed timestamps.
#
# The APK signing key never enters the repository. It lives in
#   macOS: ~/Library/Application Support/Phonestra-dev/apk-signing.keystore
#   other: ${XDG_CONFIG_HOME:-~/.config}/phonestra-dev/apk-signing.keystore
# with its password in apk-signing.password next to it (mode 600); both are created on first use.
# $PHONESTRA_APK_KEY_DIR overrides the folder. A different key only means that Phonestra
# uninstalls and reinstalls the APK on the phone (D-021).
set -euo pipefail
HERE="$(cd "$(dirname "$0")" && pwd)"
ROOT="$(cd "$HERE/.." && pwd)"
OUT="$HERE/out"
if [ "${1:-}" = --out ]; then
  [ -n "${2:-}" ] || { echo "error: --out needs a folder" >&2; exit 2; }
  mkdir -p "$2"; OUT="$(cd "$2" && pwd)"
elif [ -n "${1:-}" ]; then
  echo "usage: android/build.sh [--out DIR]" >&2; exit 2
fi

mget() { awk -v s="[$1]" -v k="$2" '$0 == s {on=1; next} /^\[/ {on=0} on && $1 == k {gsub(/"/, "", $3); print $3; exit}' "$ROOT/manifest.toml"; }
sha() { shasum -a 256 "$1" | cut -d' ' -f1; }
die() { echo "error: $*" >&2; exit 1; }

HELPER_VERSION="$(mget phone_helper helper_version)"
PROTOCOL_VERSION="$(mget phone_helper protocol_version)"
VERSION_CODE="${APK_VERSION_CODE:-$(mget phone_helper apk_version_code)}"
VERSION_NAME="${APK_VERSION_NAME:-$(mget phone_helper apk_version_name)}"
MIN_SDK="$(mget phone_helper min_sdk)"
PLATFORM="$(mget phone_helper platform)"
BUILD_TOOLS="$(mget phone_helper build_tools)"
[ -n "$HELPER_VERSION" ] && [ -n "$VERSION_CODE" ] && [ -n "$PLATFORM" ] || die "manifest.toml has no complete [phone_helper] section"

# The helper's own constants must agree with manifest.toml (the core checks its copies in tests).
MAIN="$HERE/helper/src/io/filtri/phonestra/helper/Main.java"
grep -q "String VERSION = \"$HELPER_VERSION\";" "$MAIN" || die "Main.VERSION differs from manifest.toml helper_version ($HELPER_VERSION)"
grep -q "int PROTOCOL_VERSION = $PROTOCOL_VERSION;" "$MAIN" || die "Main.PROTOCOL_VERSION differs from manifest.toml protocol_version ($PROTOCOL_VERSION)"

SDK="${ANDROID_SDK_FOR_PHONESTRA:-$HOME/Library/Android/sdk}"
[ -d "$SDK/platforms/android-$PLATFORM" ] || SDK="${ANDROID_HOME:-$HOME/Android/Sdk}"
ANDROID_JAR="$SDK/platforms/android-$PLATFORM/android.jar"
BT="$SDK/build-tools/$BUILD_TOOLS"
[ -f "$ANDROID_JAR" ] && [ -x "$BT/d8" ] || die "need Android SDK platform $PLATFORM and build-tools $BUILD_TOOLS (set ANDROID_SDK_FOR_PHONESTRA)"
JH="${JAVA17_HOME:-$( (/usr/libexec/java_home -v 17) 2>/dev/null || true)}"
[ -x "$JH/bin/javac" ] || die "need JDK 17 (set JAVA17_HOME)"
export JAVA_HOME="$JH" PATH="$JH/bin:$PATH"
# Zip timestamps are local time: fix the zone so the bytes don't depend on where we build.
export TZ=UTC LC_ALL=C

W="$(mktemp -d)"; trap 'rm -rf "$W"' EXIT
jc() { javac -nowarn -Xlint:-options -encoding UTF-8 -source 8 -target 8 -bootclasspath "$ANDROID_JAR" "$@"; }
sources() { find "$1" -name '*.java' | sort; }
classes() { (cd "$1" && find . -name '*.class' | sort | sed "s|^\./|$1/|"); }

# --- helper jar ----------------------------------------------------------------------------------
# The stubs (hidden SDK types) are compile-time only: the phone's own classes are used at run time.
mkdir -p "$W/stubs" "$W/helper"
jc -d "$W/stubs" $(sources "$HERE/helper/stubs")
(cd "$W/stubs" && jar cf "$W/stubs.jar" .)
jc -cp "$W/stubs" -d "$W/helper" $(sources "$HERE/helper/src")
"$BT/d8" --release --min-api "$MIN_SDK" --lib "$ANDROID_JAR" --classpath "$W/stubs.jar" \
  --output "$W/phonestra-helper.jar" $(classes "$W/helper")

# --- companion APK -------------------------------------------------------------------------------
mkdir -p "$W/apk" "$W/dex"
jc -d "$W/apk" $(sources "$HERE/clipboard/src")
"$BT/d8" --release --min-api "$MIN_SDK" --lib "$ANDROID_JAR" --output "$W/dex" $(classes "$W/apk")
"$BT/aapt2" link -o "$W/unsigned.apk" --manifest "$HERE/clipboard/AndroidManifest.xml" -I "$ANDROID_JAR" \
  --min-sdk-version "$MIN_SDK" --target-sdk-version "$PLATFORM" \
  --version-code "$VERSION_CODE" --version-name "$VERSION_NAME"
# classes.dex stored (not deflated: no zlib-version dependence; Android maps it directly), with a
# fixed timestamp and no extra attributes.
touch -t 198001010000 "$W/dex/classes.dex"; chmod 644 "$W/dex/classes.dex"
(cd "$W/dex" && zip -q -0 -X -D "$W/unsigned.apk" classes.dex)
"$BT/zipalign" -f -p 4 "$W/unsigned.apk" "$W/aligned.apk"

if [ -n "${PHONESTRA_APK_KEY_DIR:-}" ]; then KEY_DIR="$PHONESTRA_APK_KEY_DIR"
elif [ "$(uname -s)" = Darwin ]; then KEY_DIR="$HOME/Library/Application Support/Phonestra-dev"
else KEY_DIR="${XDG_CONFIG_HOME:-$HOME/.config}/phonestra-dev"; fi
KS="$KEY_DIR/apk-signing.keystore"
PASS="$KEY_DIR/apk-signing.password"
if [ ! -f "$KS" ]; then
  [ ! -e "$PASS" ] || die "$PASS exists without $KS; move it away first"
  mkdir -p "$KEY_DIR"; chmod 700 "$KEY_DIR"
  (umask 077; openssl rand -hex 24 > "$PASS")
  chmod 600 "$PASS"
  keytool -genkeypair -keystore "$KS" -storetype PKCS12 -storepass:file "$PASS" -alias phonestra \
    -keyalg RSA -keysize 3072 -validity 18250 -dname "CN=Phonestra companion APK" -noprompt >/dev/null 2>&1
  chmod 600 "$KS"
  echo "created the APK signing key $KS (password in $PASS); keep both safe, outside the repository"
fi
[ "$(stat -f %Lp "$PASS" 2>/dev/null || stat -c %a "$PASS")" = 600 ] || die "$PASS must have mode 600"
# v2 + v3 signatures only (v1 JAR signing is for Android < 7); RSA PKCS#1 signatures are deterministic.
"$BT/apksigner" sign --ks "$KS" --ks-pass "file:$PASS" --ks-key-alias phonestra \
  --v1-signing-enabled false --v2-signing-enabled true --v3-signing-enabled true --v4-signing-enabled false --out "$W/phonestra-clipboard.apk" "$W/aligned.apk"
"$BT/apksigner" verify "$W/phonestra-clipboard.apk" 2>/dev/null || die "apksigner could not verify the APK"

mkdir -p "$OUT"
cp "$W/phonestra-helper.jar" "$W/phonestra-clipboard.apk" "$OUT/"
CERT="$("$BT/apksigner" verify --print-certs "$OUT/phonestra-clipboard.apk" 2>/dev/null | awk -F': ' '/certificate SHA-256 digest/ {print $2; exit}')"
HELPER_SHA="$(sha "$OUT/phonestra-helper.jar")"
APK_SHA="$(sha "$OUT/phonestra-clipboard.apk")"
echo "helper:  $OUT/phonestra-helper.jar  sha256 $HELPER_SHA  (version $HELPER_VERSION, protocol $PROTOCOL_VERSION)"
echo "apk:     $OUT/phonestra-clipboard.apk  sha256 $APK_SHA  (versionCode $VERSION_CODE, $VERSION_NAME)"
echo "signer:  certificate sha256 $CERT"
for pair in "helper_sha256 $HELPER_SHA" "apk_sha256 $APK_SHA" "apk_signing_cert_sha256 $CERT"; do
  set -- $pair
  [ "$(mget phone_helper "$1")" = "$2" ] && echo "manifest.toml $1: matches" || echo "manifest.toml $1: DIFFERS (update manifest.toml and resources.rs)"
done
