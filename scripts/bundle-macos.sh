#!/usr/bin/env bash
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
APP_NAME="OpenCommand"
BUNDLE_ID="dev.opencommand.launcher"
OUT_DIR="$ROOT/dist"
TARGET=""
SKIP_BUILD=0
PACKAGE=0

while [ $# -gt 0 ]; do
    case "$1" in
        --target)
            TARGET="${2:?missing target triple}"
            shift 2
            ;;
        --out-dir)
            OUT_DIR="${2:?missing out dir}"
            shift 2
            ;;
        --skip-build)
            SKIP_BUILD=1
            shift
            ;;
        --package)
            PACKAGE=1
            shift
            ;;
        *)
            OUT_DIR="$1"
            shift
            ;;
    esac
done

VERSION="$(awk -F'"' '/^version = / { print $2; exit }' "$ROOT/Cargo.toml")"
: "${VERSION:=0.1.0}"

if [ -n "$TARGET" ]; then
    BIN="$ROOT/target/$TARGET/release/opencommand"
    case "$TARGET" in
        aarch64-apple-darwin) ARCH_LABEL="arm64" ;;
        x86_64-apple-darwin)  ARCH_LABEL="x86_64" ;;
        *)                    ARCH_LABEL="$TARGET" ;;
    esac
else
    BIN="$ROOT/target/release/opencommand"
    case "$(uname -m)" in
        arm64|aarch64) ARCH_LABEL="arm64" ;;
        x86_64)        ARCH_LABEL="x86_64" ;;
        *)             ARCH_LABEL="$(uname -m)" ;;
    esac
fi

if [ "$SKIP_BUILD" -eq 0 ]; then
    echo "Building $APP_NAME v$VERSION ($ARCH_LABEL)..."
    if [ -n "$TARGET" ]; then
        (cd "$ROOT" && cargo build --release --target "$TARGET")
    else
        (cd "$ROOT" && cargo build --release)
    fi
fi

if [ ! -f "$BIN" ]; then
    echo "error: release binary not found at $BIN" >&2
    exit 1
fi

APP_DIR="$OUT_DIR/$APP_NAME.app"
rm -rf "$APP_DIR"
mkdir -p "$APP_DIR/Contents/MacOS" "$APP_DIR/Contents/Resources"
cp "$BIN" "$APP_DIR/Contents/MacOS/opencommand"
chmod +x "$APP_DIR/Contents/MacOS/opencommand"

# Generate native macOS AppIcon.icns from assets/AppIcon.png when available.
ICON_PNG="$ROOT/assets/AppIcon.png"
ICON_PLIST_ENTRY=""
if [ -f "$ICON_PNG" ] && command -v sips >/dev/null 2>&1 && command -v python3 >/dev/null 2>&1; then
    ICONSET_DIR="$(mktemp -d)/AppIcon.iconset"
    mkdir -p "$ICONSET_DIR"
    sips -s format png -z 16 16     "$ICON_PNG" --out "$ICONSET_DIR/icon_16x16.png"      >/dev/null
    sips -s format png -z 32 32     "$ICON_PNG" --out "$ICONSET_DIR/icon_16x16@2x.png"   >/dev/null
    sips -s format png -z 32 32     "$ICON_PNG" --out "$ICONSET_DIR/icon_32x32.png"      >/dev/null
    sips -s format png -z 64 64     "$ICON_PNG" --out "$ICONSET_DIR/icon_32x32@2x.png"   >/dev/null
    sips -s format png -z 128 128   "$ICON_PNG" --out "$ICONSET_DIR/icon_128x128.png"    >/dev/null
    sips -s format png -z 256 256   "$ICON_PNG" --out "$ICONSET_DIR/icon_128x128@2x.png" >/dev/null
    sips -s format png -z 256 256   "$ICON_PNG" --out "$ICONSET_DIR/icon_256x256.png"    >/dev/null
    sips -s format png -z 512 512   "$ICON_PNG" --out "$ICONSET_DIR/icon_256x256@2x.png" >/dev/null
    sips -s format png -z 512 512   "$ICON_PNG" --out "$ICONSET_DIR/icon_512x512.png"    >/dev/null
    sips -s format png -z 1024 1024 "$ICON_PNG" --out "$ICONSET_DIR/icon_512x512@2x.png" >/dev/null
    python3 - "$ICONSET_DIR" "$APP_DIR/Contents/Resources/AppIcon.icns" <<'PY'
import os, struct, sys
d, out = sys.argv[1], sys.argv[2]
mapping = [
    (b"icp4", "icon_16x16.png"),
    (b"ic11", "icon_16x16@2x.png"),
    (b"icp5", "icon_32x32.png"),
    (b"ic12", "icon_32x32@2x.png"),
    (b"ic07", "icon_128x128.png"),
    (b"ic13", "icon_128x128@2x.png"),
    (b"ic08", "icon_256x256.png"),
    (b"ic14", "icon_256x256@2x.png"),
    (b"ic09", "icon_512x512.png"),
    (b"ic10", "icon_512x512@2x.png"),
]
chunks = bytearray()
for tag, fname in mapping:
    with open(os.path.join(d, fname), "rb") as f:
        data = f.read()
    chunks += tag + struct.pack(">I", len(data) + 8) + data
with open(out, "wb") as f:
    f.write(b"icns" + struct.pack(">I", len(chunks) + 8) + chunks)
PY
    rm -rf "$(dirname "$ICONSET_DIR")"
    ICON_PLIST_ENTRY="    <key>CFBundleIconFile</key>
    <string>AppIcon</string>"
fi

cat > "$APP_DIR/Contents/Info.plist" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>CFBundleDevelopmentRegion</key>
    <string>en</string>
    <key>CFBundleDisplayName</key>
    <string>$APP_NAME</string>
    <key>CFBundleExecutable</key>
    <string>opencommand</string>
    <key>CFBundleIdentifier</key>
    <string>$BUNDLE_ID</string>
    <key>CFBundleInfoDictionaryVersion</key>
    <string>6.0</string>
    <key>CFBundleName</key>
    <string>$APP_NAME</string>
    <key>CFBundlePackageType</key>
    <string>APPL</string>
    <key>CFBundleShortVersionString</key>
    <string>$VERSION</string>
    <key>CFBundleVersion</key>
    <string>$VERSION</string>
${ICON_PLIST_ENTRY}
    <key>LSMinimumSystemVersion</key>
    <string>14.0</string>
    <key>LSUIElement</key>
    <true/>
    <key>NSHighResolutionCapable</key>
    <true/>
</dict>
</plist>
EOF

if command -v codesign >/dev/null 2>&1; then
    if [ -n "${APPLE_SIGNING_IDENTITY:-}" ]; then
        echo "Signing $APP_DIR with Developer ID ($APPLE_SIGNING_IDENTITY)..."
        codesign --force --deep --options runtime --timestamp \
            --sign "$APPLE_SIGNING_IDENTITY" "$APP_DIR"
    else
        echo "Ad-hoc signing $APP_DIR..."
        codesign --force --deep --sign - "$APP_DIR"
    fi
fi

echo "Bundled: $APP_DIR"

if [ "$PACKAGE" -eq 1 ]; then
    ZIP_NAME="OpenCommand-v${VERSION}-macos-${ARCH_LABEL}.zip"
    DMG_NAME="OpenCommand-v${VERSION}-macos-${ARCH_LABEL}.dmg"
    ZIP_PATH="$OUT_DIR/$ZIP_NAME"
    DMG_PATH="$OUT_DIR/$DMG_NAME"

    rm -f "$ZIP_PATH" "$DMG_PATH"

    echo "Creating auto-updater archive: $ZIP_PATH"
    ditto -c -k --sequesterRsrc --keepParent "$APP_DIR" "$ZIP_PATH"

    echo "Creating drag-to-Applications DMG: $DMG_PATH"
    DMG_STAGE="$(mktemp -d)"
    cp -R "$APP_DIR" "$DMG_STAGE/"
    ln -s /Applications "$DMG_STAGE/Applications"
    hdiutil create \
        -volname "$APP_NAME" \
        -srcfolder "$DMG_STAGE" \
        -ov \
        -format UDZO \
        "$DMG_PATH" >/dev/null
    rm -rf "$DMG_STAGE"

    if [ -n "${APPLE_SIGNING_IDENTITY:-}" ] && command -v codesign >/dev/null 2>&1; then
        codesign --force --timestamp --sign "$APPLE_SIGNING_IDENTITY" "$DMG_PATH"
    fi

    echo "Packaged:"
    echo "  $ZIP_PATH"
    echo "  $DMG_PATH"
fi
