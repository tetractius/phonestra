#!/usr/bin/env bash
# Phase 4d test helper: build android/tone (generated beeps, no media of yours) and play it on the
# phone for N seconds, printing when each beep plays on the phone's clock. Needs the Android SDK
# and JDK 17 like android/build.sh. Removes the jar from the phone afterwards.
#
#   scripts/sound-tone.sh [-s serial] [seconds] [hz]
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
ADB=(adb)
if [ "${1:-}" = -s ]; then ADB=(adb -s "$2"); shift 2; fi
SECONDS_ARG="${1:-10}"; HZ="${2:-880}"
SDK="${ANDROID_SDK_FOR_PHONESTRA:-$HOME/Library/Android/sdk}"
[ -d "$SDK/platforms" ] || SDK="${ANDROID_HOME:-$HOME/Android/Sdk}"
PLATFORM="$(awk -F'"' '/^platform = / {print $2; exit}' "$ROOT/manifest.toml")"
BT="$SDK/build-tools/$(awk -F'"' '/^build_tools = / {print $2; exit}' "$ROOT/manifest.toml")"
JAR_SDK="$SDK/platforms/android-$PLATFORM/android.jar"
JH="${JAVA17_HOME:-$(/usr/libexec/java_home -v 17)}"
W="$(mktemp -d)"; trap 'rm -rf "$W"' EXIT
"$JH/bin/javac" -nowarn -Xlint:-options -source 8 -target 8 -bootclasspath "$JAR_SDK" -d "$W/classes" \
  "$ROOT/android/tone/src/io/filtri/phonestra/tone/Tone.java"
"$BT/d8" --release --min-api 29 --lib "$JAR_SDK" --output "$W" $(find "$W/classes" -name '*.class')
(cd "$W" && zip -q -X tone.jar classes.dex)
"${ADB[@]}" push -q "$W/tone.jar" /data/local/tmp/phonestra-tone.jar >/dev/null
"${ADB[@]}" shell CLASSPATH=/data/local/tmp/phonestra-tone.jar app_process / io.filtri.phonestra.tone.Tone "$SECONDS_ARG" "$HZ" || true
"${ADB[@]}" shell rm -f /data/local/tmp/phonestra-tone.jar
