#!/usr/bin/env bash
# Assembles Verre.app from a built native binary, signs it, and writes the updater archive and the
# DMG. Run on macOS:  package.sh <built verre-native> <output folder>
#
# APPLE_SIGNING_IDENTITY picks the certificate (ad hoc without one); APPLE_ID, APPLE_PASSWORD and
# APPLE_TEAM_ID also notarize. The bundle keeps the WebView shell's identifier, program name,
# entitlements and usage text, so permissions and login entries carry over.
set -euo pipefail

binary=${1:?usage: package.sh <built verre-native> <output folder>}
out=${2:?usage: package.sh <built verre-native> <output folder>}
here=$(cd "$(dirname "$0")" && pwd)
repo=$(cd "$here/../../../.." && pwd)
tauri="$repo/apps/desktop/src-tauri"
version=$(awk -F'"' '/^version *=/ { print $2; exit }' "$repo/Cargo.toml")
identity=${APPLE_SIGNING_IDENTITY:--}

app="$out/Verre.app"
rm -rf "$app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
cp "$binary" "$app/Contents/MacOS/verre-desktop"
chmod +x "$app/Contents/MacOS/verre-desktop"
cp "$tauri/icons/icon.icns" "$app/Contents/Resources/icon.icns"
sed "s/@VERSION@/${version%%-*}/g" "$here/Info.plist" > "$app/Contents/Info.plist"
plutil -lint "$app/Contents/Info.plist"

sign=(codesign --force --sign "$identity")
case $identity in "Developer ID"*) sign+=(--timestamp) ;; esac
"${sign[@]}" --options runtime --entitlements "$tauri/Entitlements.plist" "$app"
codesign --verify --strict "$app"

if [ -n "${APPLE_ID:-}" ] && [ -n "${APPLE_PASSWORD:-}" ] && [ -n "${APPLE_TEAM_ID:-}" ]; then
  zip="$out/notarize.zip"
  ditto -c -k --keepParent "$app" "$zip"
  xcrun notarytool submit "$zip" --apple-id "$APPLE_ID" --password "$APPLE_PASSWORD" \
    --team-id "$APPLE_TEAM_ID" --wait
  xcrun stapler staple "$app"
  rm -f "$zip"
fi

# One top folder and no AppleDouble files: the updaters strip the first path component.
COPYFILE_DISABLE=1 tar -czf "$out/verre-updater.app.tar.gz" -C "$out" Verre.app

stage=$(mktemp -d)
trap 'rm -rf "$stage"' EXIT
ditto "$app" "$stage/Verre.app"
ln -s /Applications "$stage/Applications"
hdiutil create -volname Verre -srcfolder "$stage" -ov -format UDZO "$out/Verre.dmg"
case $identity in "Developer ID"*) "${sign[@]}" "$out/Verre.dmg" ;; esac
