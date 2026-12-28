#!/usr/bin/env bash
# Writes Verre.AppImage and Verre.deb from a built native binary. Run on Linux:
#   LINUXDEPLOY=/path/to/linuxdeploy package.sh <built verre-native> <output folder>
#
# The AppImage sets $APPIMAGE, which the updater and the login entry use. The package is named
# `verre`, as the WebView shell's was, so installing it replaces that one.
set -euo pipefail

binary=${1:?usage: package.sh <built verre-native> <output folder>}
out=${2:?usage: package.sh <built verre-native> <output folder>}
: "${LINUXDEPLOY:?set LINUXDEPLOY to the linuxdeploy AppImage}"
repo=$(cd "$(dirname "$0")/../../../.." && pwd)
icons="$repo/apps/desktop/src-tauri/icons"
version=$(awk -F'"' '/^version *=/ { print $2; exit }' "$repo/Cargo.toml")
mkdir -p "$out"
out=$(cd "$out" && pwd)

root="$out/root"
rm -rf "$root" "$out/Verre.AppDir"
install -Dm755 "$binary" "$root/usr/bin/verre-desktop"
install -Dm644 "$icons/32x32.png" "$root/usr/share/icons/hicolor/32x32/apps/verre.png"
install -Dm644 "$icons/128x128.png" "$root/usr/share/icons/hicolor/128x128/apps/verre.png"
install -Dm644 "$icons/128x128@2x.png" "$root/usr/share/icons/hicolor/256x256@2/apps/verre.png"
mkdir -p "$root/usr/share/applications"
cat > "$root/usr/share/applications/Verre.desktop" <<'EOF'
[Desktop Entry]
Type=Application
Name=Verre
Comment=Verre
Exec=verre-desktop
Icon=verre
Terminal=false
Categories=Development;
StartupWMClass=io.github.eveningstudy.verre
EOF
desktop-file-validate "$root/usr/share/applications/Verre.desktop"

mkdir -p "$root/DEBIAN"
cat > "$root/DEBIAN/control" <<EOF
Package: verre
Version: ${version/-beta./~beta.}
Architecture: amd64
Maintainer: EveningStudy
Section: devel
Priority: optional
Depends: libc6, libasound2 | libasound2t64, libfontconfig1, libfreetype6, libssl3 | libssl3t64, libvulkan1, libwayland-client0, libx11-xcb1, libxcb1, libxkbcommon0, libxkbcommon-x11-0
Description: Unified desktop entry point for the coding agents installed on this computer.
EOF
dpkg-deb --root-owner-group --build "$root" "$out/Verre.deb"

(
  cd "$out"
  OUTPUT=Verre.AppImage LDAI_OUTPUT=Verre.AppImage "$LINUXDEPLOY" --appdir Verre.AppDir \
    --executable "$root/usr/bin/verre-desktop" \
    --desktop-file "$root/usr/share/applications/Verre.desktop" \
    --icon-file "$root/usr/share/icons/hicolor/128x128/apps/verre.png" \
    --output appimage
)
test -s "$out/Verre.AppImage"
rm -rf "$root"
