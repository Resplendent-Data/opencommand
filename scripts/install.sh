#!/usr/bin/env sh
set -eu

REPO="Resplendent-Data/opencommand"
APP_NAME="OpenCommand.app"

if [ "$(uname -s)" != "Darwin" ]; then
    echo "error: OpenCommand is built for macOS." >&2
    exit 1
fi

ARCH="$(uname -m)"
case "$ARCH" in
    arm64|aarch64) ARCH_LABEL="arm64" ;;
    x86_64)        ARCH_LABEL="x86_64" ;;
    *)
        echo "error: unsupported macOS architecture: $ARCH" >&2
        exit 1
        ;;
esac

echo "Checking latest OpenCommand release from github.com/$REPO..."
RELEASE_JSON="$(curl -fsSL -H "Accept: application/vnd.github+json" -H "User-Agent: OpenCommand-Installer" \
    "https://api.github.com/repos/$REPO/releases/latest")"

TAG="$(printf '%s\n' "$RELEASE_JSON" | sed -n 's/.*"tag_name"[[:space:]]*:[[:space:]]*"\([^"]*\)".*/\1/p' | head -n 1)"
if [ -z "$TAG" ]; then
    echo "error: could not determine latest release tag." >&2
    exit 1
fi

ZIP_NAME="OpenCommand-${TAG}-macos-${ARCH_LABEL}.zip"
ZIP_URL="https://github.com/$REPO/releases/download/${TAG}/${ZIP_NAME}"
SUMS_URL="https://github.com/$REPO/releases/download/${TAG}/SHA256SUMS.txt"

TMP_DIR="$(mktemp -d)"
trap 'rm -rf "$TMP_DIR"' EXIT

echo "Downloading $ZIP_NAME ($TAG)..."
curl -fsSL -o "$TMP_DIR/$ZIP_NAME" "$ZIP_URL"

if curl -fsSL -o "$TMP_DIR/SHA256SUMS.txt" "$SUMS_URL" 2>/dev/null; then
    EXPECTED="$(awk -v f="$ZIP_NAME" '{ name=$2; sub(/^.*\//, "", name); if (name == f) { print $1; exit } }' "$TMP_DIR/SHA256SUMS.txt")"
    if [ -n "$EXPECTED" ]; then
        ACTUAL="$(shasum -a 256 "$TMP_DIR/$ZIP_NAME" | awk '{ print $1 }')"
        if [ "$ACTUAL" != "$EXPECTED" ]; then
            echo "error: SHA-256 verification failed for $ZIP_NAME" >&2
            exit 1
        fi
        echo "Verified SHA-256 checksum."
    fi
fi

mkdir -p "$TMP_DIR/extracted"
ditto -xk "$TMP_DIR/$ZIP_NAME" "$TMP_DIR/extracted"

if [ ! -d "$TMP_DIR/extracted/$APP_NAME" ]; then
    echo "error: $APP_NAME not found in archive" >&2
    exit 1
fi

if [ -w "/Applications" ]; then
    INSTALL_DIR="/Applications"
else
    INSTALL_DIR="$HOME/Applications"
    mkdir -p "$INSTALL_DIR"
fi

DEST="$INSTALL_DIR/$APP_NAME"
echo "Installing to $DEST..."

# Stop a running OpenCommand instance before replacing the bundle.
pkill -x opencommand 2>/dev/null || true
sleep 0.2

rm -rf "${DEST}.bak"
if [ -d "$DEST" ]; then
    mv "$DEST" "${DEST}.bak"
fi
if mv "$TMP_DIR/extracted/$APP_NAME" "$DEST"; then
    rm -rf "${DEST}.bak"
else
    if [ -d "${DEST}.bak" ]; then
        mv "${DEST}.bak" "$DEST" || true
    fi
    echo "error: failed to install $APP_NAME" >&2
    exit 1
fi

xattr -dr com.apple.quarantine "$DEST" 2>/dev/null || true

echo "Launching OpenCommand ($TAG)..."
open "$DEST"
echo "Installed $DEST. Press Cmd+Space to open, or enable 'Launch at Login' from the menu bar icon."
