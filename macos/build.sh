#!/bin/bash
# Builds the voicepack for macOS: out/mac/Spoken Players Voicepack.app (the app, with the voices'
# extension in it) and out/SpokenPlayersVoicepack-Mac.zip. Needs Xcode (or its command line tools)
# and Rust (https://rustup.rs). No Apple developer account: the app is signed ad hoc unless
# SIGN_IDENTITY names a certificate ("Developer ID Application: ...").
#
#   bash macos/build.sh
#
#   ARCHS="arm64"        Apple silicon only (default: "arm64 x86_64", Apple silicon and Intel)
#   SIGN_IDENTITY=...    signs with that certificate (default: "-", ad hoc); hardened runtime either way
#   NOTARY_PROFILE=...   with SIGN_IDENTITY, has Apple notarize the app (a profile stored with
#                        `xcrun notarytool store-credentials`) and staples the ticket to it
#   VERSION=2026.12.6.1  the version (default: today's date and time, as tools/Build-Installer.ps1)
#   REVISION=<commit>    the Hugging Face commit to download the models from (default: the latest,
#                        checked to have every model as engine/dist/voices-info has it)
set -euo pipefail
cd "$(dirname "$0")/.."

ARCHS=${ARCHS:-"arm64 x86_64"}
SIGN_IDENTITY=${SIGN_IDENTITY:--}
VERSION=${VERSION:-"$(date +%Y.%-m.%-d).$((10#$(date +%H%M)))"}
SOURCE=https://huggingface.co/sahnetee/spoken-players
API=https://huggingface.co/api/models/sahnetee/spoken-players
MIN_MACOS=13.0
OUT=out/mac
BUILD=$OUT/build
APP="$OUT/Spoken Players Voicepack.app"
APPEX="$APP/Contents/PlugIns/SpokenVoices.appex"
ZIP=out/SpokenPlayersVoicepack-Mac.zip

for tool in cargo swiftc codesign lipo ditto curl; do
    command -v "$tool" >/dev/null || { echo "$tool is missing: install Xcode's command line tools (xcode-select --install) and Rust (https://rustup.rs)" >&2; exit 1; }
done

rm -rf "$OUT" "$ZIP"
mkdir -p "$BUILD"

# ---- The Hugging Face commit the app downloads the models from ----
# As tools/Build-Installer.ps1: every model in engine/dist/voices-info must be there, as it is here.
if [ -z "${REVISION:-}" ]; then
    curl -fsSL "$API" -o "$BUILD/model.json"
    REVISION=$(plutil -extract sha raw -o - "$BUILD/model.json")
fi
curl -fsSL "$API/tree/$REVISION?recursive=true" -o "$BUILD/tree.json"
# model -> sha256 of its model.onnx on Hugging Face (JSON read with JavaScript for Automation).
osascript -l JavaScript - "$BUILD/tree.json" > "$BUILD/published.txt" <<'JS'
function run(argv) {
    const text = $.NSString.stringWithContentsOfFileEncodingError(argv[0], $.NSUTF8StringEncoding, null).js;
    return JSON.parse(text)
        .filter(e => e.lfs && /^[^/]+\/model\.onnx$/.test(e.path))
        .map(e => e.path.split('/')[0] + ' ' + e.lfs.oid)
        .join('\n');
}
JS
missing=0
for info in engine/dist/voices-info/*/; do
    model=$(basename "$info")
    hash=$(awk '{print $1}' "$info/model.onnx.sha256")
    if ! grep -qx "$model $hash" "$BUILD/published.txt"; then
        echo "Hugging Face (commit $REVISION) does not have $model as engine/dist/voices-info has it" >&2
        missing=1
    fi
done
[ "$missing" = 0 ] || exit 1
echo "Models: $SOURCE, commit $REVISION"

# ---- The engine and the Swift parts, for each architecture ----
engines=(); voices=(); apps=()
for arch in $ARCHS; do
    case "$arch" in
        arm64) triple=aarch64-apple-darwin ;;
        x86_64) triple=x86_64-apple-darwin ;;
        *) echo "unknown architecture $arch" >&2; exit 1 ;;
    esac
    rustup target add "$triple" >/dev/null 2>&1 || true
    MACOSX_DEPLOYMENT_TARGET=$MIN_MACOS cargo build --release --manifest-path macos/engine/Cargo.toml \
        --target "$triple" --target-dir macos/engine/target
    lib=macos/engine/target/$triple/release/libspoken_voice_mac.a
    swiftc -O -parse-as-library -application-extension -module-name SpokenVoices \
        -target "$arch-apple-macos$MIN_MACOS" -import-objc-header macos/engine/include/spoken_voice.h \
        macos/Voices/*.swift "$lib" -lc++ -framework Foundation -framework AVFoundation -framework AudioToolbox \
        -Xlinker -e -Xlinker _NSExtensionMain -o "$BUILD/SpokenVoices-$arch"
    swiftc -O -module-name SpokenPlayersVoicepack -target "$arch-apple-macos$MIN_MACOS" macos/App/*.swift \
        -framework AppKit -framework AVFoundation -o "$BUILD/App-$arch"
    voices+=("$BUILD/SpokenVoices-$arch"); apps+=("$BUILD/App-$arch")
done

# ---- The app ----
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources" "$APPEX/Contents/MacOS"
lipo -create "${apps[@]}" -output "$APP/Contents/MacOS/Spoken Players Voicepack"
lipo -create "${voices[@]}" -output "$APPEX/Contents/MacOS/SpokenVoices"
sed -e "s/VERSION/$VERSION/" -e "s/BUILD/$VERSION/" macos/App/Info.plist > "$APP/Contents/Info.plist"
sed -e "s/VERSION/$VERSION/" -e "s/BUILD/$VERSION/" macos/Voices/Info.plist > "$APPEX/Contents/Info.plist"
RES="$APP/Contents/Resources"
ditto engine/dist/espeak-ng-data "$RES/espeak-ng-data"
for info in engine/dist/voices-info/*/; do
    model=$(basename "$info")
    mkdir -p "$RES/voices-info/$model"
    cp "$info"/{model.onnx.sha256,tokens.txt,voice.json} "$RES/voices-info/$model/"
done
echo "$REVISION" > "$RES/revision.txt"
mkdir -p "$RES/licenses"
cp LICENSE macos/THIRD-PARTY-NOTICES.md "$RES/licenses/"
for license in licenses/*; do
    case "$license" in *windows*) ;; *) cp "$license" "$RES/licenses/" ;; esac
done
# The icon, from the Windows setup's.
ICONSET="$BUILD/AppIcon.iconset"
mkdir -p "$ICONSET"
sips -s format png installer/art/icon.ico --out "$BUILD/icon.png" >/dev/null
for size in 16 32 128 256; do
    sips -z $size $size "$BUILD/icon.png" --out "$ICONSET/icon_${size}x${size}.png" >/dev/null
    double=$((size * 2))
    [ $double -le 256 ] && sips -z $double $double "$BUILD/icon.png" --out "$ICONSET/icon_${size}x${size}@2x.png" >/dev/null
done
iconutil -c icns "$ICONSET" -o "$RES/AppIcon.icns"

# ---- Signing: the extension (sandboxed: macOS loads no other), then the app ----
# A certificate's signature carries Apple's timestamp, which notarizing needs; an ad hoc one cannot.
timestamp=--timestamp=none
[ "$SIGN_IDENTITY" != "-" ] && timestamp=--timestamp
xattr -cr "$APP"
codesign --force --sign "$SIGN_IDENTITY" --options runtime $timestamp \
    --entitlements macos/Voices/Voices.entitlements "$APPEX"
codesign --force --sign "$SIGN_IDENTITY" --options runtime $timestamp "$APP"
codesign --verify --deep --strict "$APP"

# ---- Notarizing (with a certificate and NOTARY_PROFILE): then it opens on any Mac as it is ----
if [ -n "${NOTARY_PROFILE:-}" ] && [ "$SIGN_IDENTITY" != "-" ]; then
    ditto -c -k --norsrc --noextattr --keepParent "$APP" "$BUILD/notarize.zip"
    xcrun notarytool submit "$BUILD/notarize.zip" --keychain-profile "$NOTARY_PROFILE" --wait
    xcrun stapler staple "$APP"
fi

# The zip: a folder with the app and how to install it.
STAGE="$BUILD/SpokenPlayersVoicepack-Mac"
mkdir -p "$STAGE"
ditto "$APP" "$STAGE/Spoken Players Voicepack.app"
cp macos/README.md "$STAGE/README.md"
ditto -c -k --norsrc --noextattr --keepParent "$STAGE" "$ZIP"
echo "Built: Spoken Players Voicepack $VERSION for macOS ($ARCHS): $APP, $ZIP"
