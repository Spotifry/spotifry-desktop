#!/usr/bin/env bash
# Usage: build-macos.sh <arm64 bin> <x86_64 bin> <version> <out dir>.
# Makes <out>/Spotifry-<v>-macos-universal.dmg and a copy Spotifry-<v>-macos-arm64.dmg
# (the name the old app's updater looks for). Signs for real only when the secrets exist.
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
root="$here/../.."
arm="$(realpath "$1")"; x86="$(realpath "$2")"; version="$3"
mkdir -p "$4"; out="$(realpath "$4")"
work="$(mktemp -d)"; keychain=""
cleanup() {
  [ -n "$keychain" ] && security delete-keychain "$keychain" 2>/dev/null || true
  rm -rf "$work"
}
trap cleanup EXIT

lipo -create "$arm" "$x86" -output "$work/spotifry"
archs="$(lipo -archs "$work/spotifry")"
# lipo lists archs in the order given; accept either order.
[ "$(echo "$archs" | tr ' ' '\n' | sort | tr '\n' ' ')" = "arm64 x86_64 " ] \
  || { echo "unexpected archs: $archs" >&2; exit 1; }

app="$work/Spotifry.app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
install -m 0755 "$work/spotifry" "$app/Contents/MacOS/spotifry"
install -m 0644 "$root/assets/app-icons/spotifry.icns" "$app/Contents/Resources/spotifry.icns"
sed "s/@VERSION@/$version/g" "$here/Info.plist.in" > "$app/Contents/Info.plist"

identity=""
if [ -n "${MACOS_CERTIFICATE_P12_BASE64:-}" ] && [ -n "${MACOS_CERTIFICATE_PASSWORD:-}" ] && [ -n "${MACOS_SIGNING_IDENTITY:-}" ]; then
  identity="$MACOS_SIGNING_IDENTITY"
  keychain="$work/build.keychain-db"; kpass="$(uuidgen)"
  echo "$MACOS_CERTIFICATE_P12_BASE64" | base64 --decode > "$work/cert.p12"
  security create-keychain -p "$kpass" "$keychain"
  security set-keychain-settings -lut 3600 "$keychain"
  security unlock-keychain -p "$kpass" "$keychain"
  security import "$work/cert.p12" -k "$keychain" -P "$MACOS_CERTIFICATE_PASSWORD" -T /usr/bin/codesign
  security set-key-partition-list -S apple-tool:,apple: -s -k "$kpass" "$keychain" >/dev/null
  security list-keychains -d user -s "$keychain" login.keychain-db
  codesign --force --options runtime --timestamp -s "$identity" "$app"
else
  # Ad-hoc: users must choose "Open Anyway" in Privacy & Security.
  codesign --force --deep -s - "$app"
fi
codesign --verify --deep --strict "$app"

stage="$work/stage"; mkdir -p "$stage"
ditto "$app" "$stage/Spotifry.app"
ln -s /Applications "$stage/Applications"
dmg="$out/Spotifry-$version-macos-universal.dmg"
hdiutil create -volname Spotifry -srcfolder "$stage" -fs HFS+ -format UDZO -ov "$dmg"
[ -z "$identity" ] || codesign --force --timestamp -s "$identity" "$dmg"

if [ -n "${APPLE_ID:-}" ] && [ -n "${APPLE_TEAM_ID:-}" ] && [ -n "${APPLE_APP_SPECIFIC_PASSWORD:-}" ]; then
  xcrun notarytool submit "$dmg" --apple-id "$APPLE_ID" --team-id "$APPLE_TEAM_ID" \
    --password "$APPLE_APP_SPECIFIC_PASSWORD" --wait
  xcrun stapler staple "$dmg"
fi

cp "$dmg" "$out/Spotifry-$version-macos-arm64.dmg"
echo "Built $dmg"
