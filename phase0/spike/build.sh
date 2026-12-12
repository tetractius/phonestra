#!/usr/bin/env bash
# Builds the Phase 0 spike artefacts with the raw Android SDK tools (javac, d8,
# aapt2, zipalign, apksigner). No Gradle/AGP download for a throwaway spike;
# the product helper jar + APK are built the same way (android/build.sh, D-021).
#
# Outputs (phase0/spike/build/):
#   clipdump.jar          dex jar for app_process (shell user)
#   phonestra-spike.apk   provider (image clip) + AnimActivity (fps) + TypeTestActivity (Phase 2 typing)
#                         + PasteTestActivity (Phase 3 image paste)
source "$(dirname "$0")/../lib.sh"

SPIKE="$P0_DIR/spike"
B="$SPIKE/build"
rm -rf "$B" && mkdir -p "$B"

# --- locate an SDK platform + build-tools across the usual SDK roots ---------------
best_jar="" best_api=0 bt=""
for root in "${ANDROID_HOME:-}" "${ANDROID_SDK_ROOT:-}" "$HOME/Library/Android/sdk" "$HOME/Android/Sdk"; do
  [ -n "$root" ] && [ -d "$root" ] || continue
  for j in "$root"/platforms/android-*/android.jar; do
    [ -f "$j" ] || continue
    api="$(basename "$(dirname "$j")" | sed 's/android-//')"
    case "$api" in *[!0-9]*) continue ;; esac
    if [ "$api" -gt "$best_api" ]; then best_api="$api"; best_jar="$j"; fi
  done
  for d in "$root"/build-tools/*/; do
    [ -x "$d/d8" ] || continue
    if [ -z "$bt" ] || [ "$(printf '%s\n%s\n' "$(basename "$bt")" "$(basename "$d")" | sort -V | tail -1)" = "$(basename "$d")" ]; then
      bt="${d%/}"
    fi
  done
done
[ -n "$best_jar" ] || die "no Android platform (android.jar) found"
[ -n "$bt" ] || die "no Android build-tools found"
log "android.jar: $best_jar (API $best_api); build-tools: $bt"

# javac -source/-target 8 with android.jar as bootclasspath, like scrcpy's
# server/build_without_gradle.sh. Needs a JDK that still accepts -source 8: prefer 17.
JAVAC="javac"
if [ -x /usr/libexec/java_home ] && JH="$(/usr/libexec/java_home -v 17 2>/dev/null)"; then JAVAC="$JH/bin/javac"; fi
jc() { "$JAVAC" -nowarn -Xlint:-options -encoding UTF-8 -source 8 -target 8 -bootclasspath "$best_jar" "$@"; }

# --- clipdump.jar (app_process) -------------------------------------------------------
mkdir -p "$B/helper-classes"
jc -d "$B/helper-classes" "$SPIKE"/helper/phonestra/spike/*.java
"$bt/d8" --min-api 30 --lib "$best_jar" --output "$B/clipdump.jar" \
  $(find "$B/helper-classes" -name '*.class')

# --- phonestra-spike.apk -------------------------------------------------------------
mkdir -p "$B/apk-classes" "$B/apk-dex"
jc -d "$B/apk-classes" "$SPIKE"/apk/src/phonestra/spike/*.java
"$bt/d8" --min-api 30 --lib "$best_jar" --output "$B/apk-dex" $(find "$B/apk-classes" -name '*.class')
"$bt/aapt2" link -o "$B/unsigned.apk" --manifest "$SPIKE/apk/AndroidManifest.xml" -I "$best_jar" \
  --min-sdk-version 30 --target-sdk-version "$best_api" --version-code 1 --version-name 0.0.1-spike
(cd "$B/apk-dex" && zip -q -j "$B/unsigned.apk" classes.dex)
"$bt/zipalign" -f -p 4 "$B/unsigned.apk" "$B/aligned.apk"

KS="$TOOLS_DIR/spike-debug.keystore"
if [ ! -f "$KS" ]; then
  keytool -genkeypair -keystore "$KS" -storepass android -keypass android -alias spike \
    -keyalg RSA -keysize 2048 -validity 3650 -dname "CN=Phonestra Phase0 Spike" -noprompt >/dev/null 2>&1
fi
"$bt/apksigner" sign --ks "$KS" --ks-pass pass:android --ks-key-alias spike \
  --out "$B/phonestra-spike.apk" "$B/aligned.apk"
rm -f "$B/unsigned.apk" "$B/aligned.apk" "$B"/*.idsig
ls -l "$B/clipdump.jar" "$B/phonestra-spike.apk"
