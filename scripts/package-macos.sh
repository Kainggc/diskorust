#!/usr/bin/env bash
set -euo pipefail

# Build and package Diskorust.app and a compressed .dmg for macOS.
# Usage:
#   scripts/package-macos.sh [--skip-build] [--no-dmg]
# Optional env:
#   CODESIGN_IDENTITY   Signing identity (default: "-" for ad-hoc signing)

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

SKIP_BUILD=0
NO_DMG=0
for arg in "$@"; do
    case "$arg" in
        --skip-build) SKIP_BUILD=1 ;;
        --no-dmg) NO_DMG=1 ;;
        -h|--help)
            echo "Usage: $0 [--skip-build] [--no-dmg]"
            exit 0
            ;;
        *)
            echo "Unknown option: $arg" >&2
            exit 2
            ;;
    esac
done

VERSION="${RELEASE_VERSION:-$(awk -F'"' '/^version = / { print $2; exit }' "$ROOT/Cargo.toml")}"
ARCH="$(uname -m)"
CODESIGN_IDENTITY="${CODESIGN_IDENTITY:--}"
DIST_DIR="$ROOT/dist"
APP_BUNDLE="$DIST_DIR/Diskorust.app"
DMG_NAME="diskorust-${VERSION}-macos-${ARCH}.dmg"
DMG_PATH="$DIST_DIR/$DMG_NAME"
SUMS_PATH="$DIST_DIR/SHA256SUMS-macos-${ARCH}.txt"

if [[ "$SKIP_BUILD" -eq 0 ]]; then
    echo "==> Building release binaries (yd-app, yd-cli, yd-mcp)..."
    cargo build --release -p yd-app -p yd-cli -p yd-mcp
fi

for bin in diskorust diskorust-cli diskorust-mcp; do
    if [[ ! -x "$ROOT/target/release/$bin" ]]; then
        echo "Missing release binary: target/release/$bin" >&2
        exit 1
    fi
done

echo "==> Creating $APP_BUNDLE..."
rm -rf "$APP_BUNDLE"
mkdir -p "$APP_BUNDLE/Contents/MacOS" "$APP_BUNDLE/Contents/Resources"

cp "$ROOT/target/release/diskorust" "$APP_BUNDLE/Contents/MacOS/diskorust"
cp "$ROOT/target/release/diskorust-cli" "$APP_BUNDLE/Contents/MacOS/diskorust-cli"
cp "$ROOT/target/release/diskorust-mcp" "$APP_BUNDLE/Contents/MacOS/diskorust-mcp"
chmod 755 "$APP_BUNDLE/Contents/MacOS/diskorust" \
          "$APP_BUNDLE/Contents/MacOS/diskorust-cli" \
          "$APP_BUNDLE/Contents/MacOS/diskorust-mcp"

echo "==> Generating AppIcon.icns from assets/icon.png..."
TMP_ICON_DIR="$(mktemp -d)"
trap 'rm -rf "$TMP_ICON_DIR" "${DMG_STAGE:-}"' EXIT
ICONSET="$TMP_ICON_DIR/AppIcon.iconset"
mkdir -p "$ICONSET"
SRC_PNG="$ROOT/assets/icon.png"

for sz in 16 32 128 256 512; do
    sips -z "$sz" "$sz" "$SRC_PNG" --out "$ICONSET/icon_${sz}x${sz}.png" >/dev/null
    sz2=$((sz * 2))
    if [[ "$sz2" -le 512 ]]; then
        sips -z "$sz2" "$sz2" "$SRC_PNG" --out "$ICONSET/icon_${sz}x${sz}@2x.png" >/dev/null
    fi
done
iconutil -c icns "$ICONSET" -o "$APP_BUNDLE/Contents/Resources/AppIcon.icns"

cat > "$APP_BUNDLE/Contents/Info.plist" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>CFBundleDevelopmentRegion</key>
    <string>ru</string>
    <key>CFBundleDisplayName</key>
    <string>Diskorust</string>
    <key>CFBundleExecutable</key>
    <string>diskorust</string>
    <key>CFBundleIconFile</key>
    <string>AppIcon</string>
    <key>CFBundleIdentifier</key>
    <string>dev.redgitor.diskorust</string>
    <key>CFBundleInfoDictionaryVersion</key>
    <string>6.0</string>
    <key>CFBundleName</key>
    <string>Diskorust</string>
    <key>CFBundlePackageType</key>
    <string>APPL</string>
    <key>CFBundleShortVersionString</key>
    <string>${VERSION}</string>
    <key>CFBundleVersion</key>
    <string>${VERSION}</string>
    <key>LSApplicationCategoryType</key>
    <string>public.app-category.utilities</string>
    <key>LSMinimumSystemVersion</key>
    <string>12.0</string>
    <key>NSHighResolutionCapable</key>
    <true/>
    <key>NSHumanReadableCopyright</key>
    <string>GPL-3.0-only, Redgitor Petrov</string>
</dict>
</plist>
EOF

echo "==> Signing $APP_BUNDLE (identity: ${CODESIGN_IDENTITY})..."
xattr -cr "$APP_BUNDLE"
codesign --force --deep --sign "$CODESIGN_IDENTITY" "$APP_BUNDLE"
codesign --verify --deep --strict --verbose=2 "$APP_BUNDLE"

if [[ "$NO_DMG" -eq 0 ]]; then
    echo "==> Creating $DMG_PATH..."
    rm -f "$DMG_PATH"
    DMG_STAGE="$(mktemp -d)"
    cp -R "$APP_BUNDLE" "$DMG_STAGE/Diskorust.app"
    ln -s /Applications "$DMG_STAGE/Applications"
    cp "$ROOT/README.md" "$ROOT/CHANGELOG.md" "$ROOT/LICENSE" "$DMG_STAGE/"
    mkdir -p "$DMG_STAGE/docs"
    cp "$ROOT/docs/mcp-examples.md" "$DMG_STAGE/docs/mcp-examples.md"

    hdiutil create \
        -volname "Diskorust ${VERSION}" \
        -srcfolder "$DMG_STAGE" \
        -ov \
        -format UDZO \
        "$DMG_PATH" >/dev/null

    (cd "$DIST_DIR" && shasum -a 256 "$DMG_NAME" > "$(basename "$SUMS_PATH")")
    cat "$SUMS_PATH"
fi

echo "==> Done:"
ls -lh "$APP_BUNDLE/Contents/MacOS/"
if [[ "$NO_DMG" -eq 0 ]]; then
    ls -lh "$DMG_PATH" "$SUMS_PATH"
fi
