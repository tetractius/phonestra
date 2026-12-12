#!/usr/bin/env bash
# Assembles build/Phonestra.app (D-018) and optionally the release zip (D-016).
#
#   apps/macos/build-app.sh [--release] [--zip] [--dev | --reuse-core]
#
#   --release     optimized build of the app and the core (default: debug)
#   --zip         also write build/Phonestra-<version>-mac-arm64.zip (ditto, keeps the signature)
#   --dev         build without the Rust core (file source only: PHONESTRA_DEV_FILE=…mp4)
#   --reuse-core  link the core already in build/ffi/ instead of running scripts/build-ffi.sh
#
# Otherwise scripts/build-ffi.sh (when it exists) builds the core and its Swift bindings into
# build/ffi/; they are copied into apps/macos/Generated/ where Package.swift picks them up.
set -euo pipefail

here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
root="$(cd "$here/../.." && pwd)"
# D-007: prefer the full Xcode (the Command Line Tools have no XCTest / xcodebuild). CI runners
# already select one with xcode-select, so only fall back to /Applications/Xcode.app when the
# active developer dir is the CLT.
if [ -z "${DEVELOPER_DIR:-}" ] && xcode-select -p 2>/dev/null | grep -q CommandLineTools \
   && [ -d /Applications/Xcode.app/Contents/Developer ]; then
  export DEVELOPER_DIR=/Applications/Xcode.app/Contents/Developer
fi

die() { echo "build-app: $*" >&2; exit 1; }
note() { echo "build-app: $*" >&2; }

release=0 zip=0 dev=0 reuse=0
for arg in "$@"; do
    case "$arg" in
        --release) release=1 ;;
        --zip) zip=1 ;;
        --dev) dev=1 ;;
        --reuse-core) reuse=1 ;;
        -h | --help) sed -n '2,12p' "$0" | sed 's/^# \{0,1\}//'; exit 0 ;;
        *) die "unknown option $arg (try --help)" ;;
    esac
done

[[ "$(uname -m)" == arm64 ]] || die "Phonestra builds for arm64 only (D-011)"
((dev && reuse)) && die "--dev and --reuse-core exclude each other"
config=debug
((release)) && config=release

# --- 1. Core bindings ---------------------------------------------------------------------
ffi="$root/build/ffi"
generated="$here/Generated"
core=0
if ((dev)); then
    note "--dev: building without the core"
elif ((reuse)) || [[ -x "$root/scripts/build-ffi.sh" ]]; then
    if ((reuse)); then
        note "--reuse-core: linking the core in build/ffi as it is"
    else
        note "building the core: scripts/build-ffi.sh"
        "$root/scripts/build-ffi.sh" $( ((release)) && echo --release)
    fi
    [[ -f "$ffi/swift/phonestra_ffi.swift" && -d "$ffi/PhonestraFFI.xcframework" ]] ||
        die "no core bindings: expected build/ffi/swift/phonestra_ffi.swift and build/ffi/PhonestraFFI.xcframework"
    # SwiftPM only takes target paths inside the package: copy (rsync keeps unchanged files'
    # timestamps, so an unchanged core doesn't force a rebuild of the bindings).
    mkdir -p "$generated/PhonestraBindings"
    rsync -a --delete "$ffi/swift/phonestra_ffi.swift" "$generated/PhonestraBindings/"
    rsync -a --delete "$ffi/PhonestraFFI.xcframework/" "$generated/PhonestraFFI.xcframework/"
    core=1
else
    note "scripts/build-ffi.sh not found: building without the core (file source only)"
fi

# --- 2. Swift build -----------------------------------------------------------------------
# PHONESTRA_CORE tells Package.swift whether to link the bindings (and keys its manifest cache).
export PHONESTRA_CORE=$core
swift build --package-path "$here" -c "$config" --product Phonestra
bin="$(swift build --package-path "$here" -c "$config" --show-bin-path)/Phonestra"
[[ -x "$bin" ]] || die "no executable at $bin"
[[ "$(lipo -archs "$bin")" == arm64 ]] || die "unexpected architectures in $bin: $(lipo -archs "$bin")"

# --- 3. Bundle ----------------------------------------------------------------------------
version="$(awk '/^\[workspace\.package\]/ { s = 1; next } /^\[/ { s = 0 }
                s && $1 == "version" { gsub(/"/, "", $3); print $3; exit }' "$root/Cargo.toml")"
[[ -n "$version" ]] || die "no version in [workspace.package] of Cargo.toml"
build_number="$(git -C "$root" rev-list --count HEAD 2>/dev/null || echo 0)"

app="$root/build/Phonestra.app"
rm -rf "$app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources/THIRD_PARTY/scrcpy"
cp "$bin" "$app/Contents/MacOS/Phonestra"
cp "$root/assets/icon/Phonestra.icns" "$app/Contents/Resources/Phonestra.icns"
cp "$root/third_party/scrcpy/scrcpy-server-v5.0.1-pr7055" "$app/Contents/Resources/scrcpy-server"
# Phase 3 (D-021): the phone helper and the companion APK (committed, built by android/build.sh).
cp "$root/android/out/phonestra-helper.jar" "$app/Contents/Resources/phonestra-helper.jar"
cp "$root/android/out/phonestra-clipboard.apk" "$app/Contents/Resources/phonestra-clipboard.apk"
cp "$root/third_party/scrcpy/LICENSE" "$root/third_party/scrcpy/NOTICE.md" "$app/Contents/Resources/THIRD_PARTY/scrcpy/"

cat > "$app/Contents/Info.plist" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>CFBundleIdentifier</key>
    <string>io.filtri.phonestra</string>
    <key>CFBundleName</key>
    <string>Phonestra</string>
    <key>CFBundleDisplayName</key>
    <string>Phonestra</string>
    <key>CFBundleExecutable</key>
    <string>Phonestra</string>
    <key>CFBundlePackageType</key>
    <string>APPL</string>
    <key>CFBundleInfoDictionaryVersion</key>
    <string>6.0</string>
    <key>CFBundleShortVersionString</key>
    <string>$version</string>
    <key>CFBundleVersion</key>
    <string>$build_number</string>
    <key>CFBundleIconFile</key>
    <string>Phonestra</string>
    <key>LSMinimumSystemVersion</key>
    <string>14.0</string>
    <key>LSApplicationCategoryType</key>
    <string>public.app-category.utilities</string>
    <key>NSHighResolutionCapable</key>
    <true/>
    <key>NSPrincipalClass</key>
    <string>NSApplication</string>
    <key>NSHumanReadableCopyright</key>
    <string>© 2026 Filippo Trimoldi · MIT</string>
</dict>
</plist>
EOF
plutil -lint -s "$app/Contents/Info.plist"
printf 'APPL????' > "$app/Contents/PkgInfo"

# --- 4. Ad-hoc signature, hardened runtime (D-016: the installer re-signs locally) ---------
codesign --force --options runtime --sign - --identifier io.filtri.phonestra "$app"
codesign --verify --deep --strict "$app"
note "built $app ($version, build $build_number, $config, core: $( ((core)) && echo yes || echo no))"

# --- 5. Release zip -----------------------------------------------------------------------
if ((zip)); then
    archive="$root/build/Phonestra-$version-mac-arm64.zip"
    rm -f "$archive"
    ditto -c -k --keepParent "$app" "$archive"
    note "zipped $archive"
fi
