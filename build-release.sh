#!/usr/bin/env bash
# Build an optimised GitGud release and package it.
#
#   ./build-release.sh            build + package into dist/
#   ./build-release.sh --install  … and install for the current user
#                                 (Linux: ~/.local, with menu entry + icon)
#
# Output: dist/gitgud-<version>-<os>-<arch>/ and a .tar.gz next to it
# (on macOS additionally dist/GitGud.app).
set -euo pipefail
cd "$(dirname "$(readlink -f "$0")")"
export PATH="$HOME/.cargo/bin:/home/linuxbrew/.linuxbrew/bin:$PATH"

INSTALL=0
[ "${1:-}" = "--install" ] && INSTALL=1

APP_ID="dev.gitgud.GitGud"
VERSION=$(sed -n 's/^version *= *"\(.*\)"/\1/p' Cargo.toml | head -1)
OS=$(uname -s | tr '[:upper:]' '[:lower:]')
ARCH=$(uname -m)
NAME="gitgud-$VERSION-$OS-$ARCH"
OUT="dist/$NAME"

echo "▸ Building GitGud $VERSION ($OS/$ARCH, release) …"
start=$(date +%s)
cargo build --release
echo "  done in $(( $(date +%s) - start )) s"

echo "▸ Packaging $OUT"
rm -rf "$OUT" && mkdir -p "$OUT/licenses"
cp target/release/gitgud "$OUT/"
cp assets/logo/gitgud.svg "$OUT/$APP_ID.svg"
cp assets/logo/gitgud-256.png "$OUT/$APP_ID.png"
cp assets/fonts/*-OFL.txt assets/fonts/*-TRADEMARKS.md "$OUT/licenses/"

# Desktop entry; the file name matches the window's app_id, so desktops
# (KDE, GNOME) show the GitGud icon in task bars and switchers.
cat > "$OUT/$APP_ID.desktop" <<EOF
[Desktop Entry]
Type=Application
Name=GitGud
Comment=Git client
Exec=gitgud
Icon=$APP_ID
Terminal=false
Categories=Development;RevisionControl;
StartupWMClass=$APP_ID
EOF

tar -C dist -czf "dist/$NAME.tar.gz" "$NAME"
size=$(du -h "$OUT/gitgud" | cut -f1)
echo "  binary: $size, archive: dist/$NAME.tar.gz"

if [ "$OS" = "darwin" ]; then
    echo "▸ Creating dist/GitGud.app"
    APPDIR="dist/GitGud.app/Contents"
    rm -rf dist/GitGud.app && mkdir -p "$APPDIR/MacOS" "$APPDIR/Resources"
    cp target/release/gitgud "$APPDIR/MacOS/gitgud"
    if command -v iconutil >/dev/null && command -v sips >/dev/null; then
        ICONSET=$(mktemp -d)/gitgud.iconset && mkdir -p "$ICONSET"
        # macOS variant of the logo: tile on Apple's 1024 px icon grid (824 px,
        # transparent margin), otherwise macOS 26 puts it on a white plate
        SRC=assets/logo/gitgud-macos-1024.png
        for s in 16 32 128 256 512; do
            sips -z $s $s "$SRC" --out "$ICONSET/icon_${s}x${s}.png" >/dev/null
            sips -z $((s*2)) $((s*2)) "$SRC" --out "$ICONSET/icon_${s}x${s}@2x.png" >/dev/null
        done
        iconutil -c icns "$ICONSET" -o "$APPDIR/Resources/gitgud.icns"
    fi
    # macOS 26+ puts every app that only ships an .icns on a light plate.
    # The Icon Composer icon (assets/logo/GitGud.icon) compiled into
    # Assets.car avoids that; needs Xcode 26+ (actool), older systems keep
    # using gitgud.icns via CFBundleIconFile.
    ICON_NAME_KEY=""
    if xcrun --find actool >/dev/null 2>&1; then
        CAR=$(mktemp -d)
        # absolute path: actool hands the icon to a helper in another folder
        if xcrun actool "$PWD/assets/logo/GitGud.icon" --compile "$CAR" \
                --platform macosx --minimum-deployment-target 11.0 \
                --app-icon GitGud --output-partial-info-plist "$CAR/partial.plist" \
                --output-format human-readable-text >&2 \
           && [ -f "$CAR/Assets.car" ] \
           && [ "$(plutil -extract CFBundleIconName raw "$CAR/partial.plist" 2>/dev/null)" = "GitGud" ]; then
            cp "$CAR/Assets.car" "$APPDIR/Resources/Assets.car"
            ICON_NAME_KEY="<key>CFBundleIconName</key><string>GitGud</string>"
            echo "  icon: Assets.car (Icon Composer) + gitgud.icns"
        else
            echo "  warning: actool could not compile GitGud.icon (Xcode 26+ selected?), macOS 26 will show the icon on a plate" >&2
        fi
    else
        echo "  warning: no actool (install Xcode 26+), macOS 26 will show the icon on a plate" >&2
    fi
    cat > "$APPDIR/Info.plist" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
  <key>CFBundleName</key><string>GitGud</string>
  <key>CFBundleIdentifier</key><string>$APP_ID</string>
  <key>CFBundleVersion</key><string>$VERSION</string>
  <key>CFBundleShortVersionString</key><string>$VERSION</string>
  <key>CFBundleExecutable</key><string>gitgud</string>
  <key>CFBundleIconFile</key><string>gitgud</string>
  $ICON_NAME_KEY
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>NSHighResolutionCapable</key><true/>
</dict></plist>
EOF
    # Ad-hoc signature over the whole bundle. Without it, a downloaded copy is
    # reported as "damaged" on Apple Silicon; with it macOS only says the
    # developer can't be verified (System Settings → Privacy & Security →
    # Open Anyway). Real signing needs an Apple Developer ID + notarization.
    if command -v codesign >/dev/null; then
        codesign --force --deep --sign - "dist/GitGud.app"
        codesign --verify --deep --strict "dist/GitGud.app"
    fi
fi

if [ $INSTALL = 1 ]; then
    if [ "$OS" != "linux" ]; then
        echo "--install is only implemented for Linux; on macOS copy dist/GitGud.app to /Applications." >&2
        exit 1
    fi
    echo "▸ Installing for $USER"
    PREFIX="$HOME/.local"
    mkdir -p "$PREFIX/opt/gitgud" "$PREFIX/bin" "$PREFIX/share/applications" \
             "$PREFIX/share/icons/hicolor/scalable/apps" "$PREFIX/share/icons/hicolor/256x256/apps"
    cp -r "$OUT"/. "$PREFIX/opt/gitgud/"
    ln -sf "$PREFIX/opt/gitgud/gitgud" "$PREFIX/bin/gitgud"
    # absolute icon path: works even where the user icon dir has no theme index
    sed -e "s|^Exec=gitgud|Exec=$PREFIX/opt/gitgud/gitgud|" \
        -e "s|^Icon=.*|Icon=$PREFIX/share/icons/hicolor/scalable/apps/$APP_ID.svg|" \
        "$OUT/$APP_ID.desktop" > "$PREFIX/share/applications/$APP_ID.desktop"
    cp "$OUT/$APP_ID.svg" "$PREFIX/share/icons/hicolor/scalable/apps/"
    cp "$OUT/$APP_ID.png" "$PREFIX/share/icons/hicolor/256x256/apps/"
    command -v update-desktop-database >/dev/null && update-desktop-database "$PREFIX/share/applications" || true
    # let the desktop pick up the new entry right away (KDE / GNOME)
    for tool in kbuildsycoca6 kbuildsycoca5; do
        command -v $tool >/dev/null && { $tool >/dev/null 2>&1 || true; break; }
    done
    echo "  installed: $PREFIX/bin/gitgud + menu entry \"GitGud\""
fi

echo "✓ Finished"
