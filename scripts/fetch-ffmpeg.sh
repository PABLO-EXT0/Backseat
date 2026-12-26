#!/usr/bin/env bash
# Fetches the static GPL FFmpeg (BtbN/FFmpeg-Builds) that the laptop app ships
# inside, as src-tauri/binaries/backseat-ffmpeg-<target>, with its licence.
#
# Usage: scripts/fetch-ffmpeg.sh
set -euo pipefail

BIN_DIR="$(cd "$(dirname "$0")/.." && pwd)/src-tauri/binaries"
# Pinned. BtbN keeps month-end builds for about two years and deletes daily ones.
RELEASE_TAG="autobuild-2026-11-30-12-45"
FFMPEG_VERSION="n8.1.3-1018-g945159fc5b"
ARCHIVE_NAME="ffmpeg-${FFMPEG_VERSION}-linux64-gpl-8.1.tar.xz"
SHA256="3bd3f0fbc19de29dc1ab395ca8539cd4f202d6a95be6a7ff7a8e2ddb966f92da"
URL="https://github.com/BtbN/FFmpeg-Builds/releases/download/${RELEASE_TAG}/${ARCHIVE_NAME}"

WORK="$(mktemp -d)"
trap 'rm -rf "$WORK"' EXIT
curl -fsSL --retry 3 -o "$WORK/$ARCHIVE_NAME" "$URL"
echo "$SHA256  $WORK/$ARCHIVE_NAME" | sha256sum -c -
tar -xJf "$WORK/$ARCHIVE_NAME" -C "$WORK"
FOUND=$(find "$WORK" -maxdepth 3 -type f -path '*/bin/ffmpeg' | head -n 1)
test -n "$FOUND" || { echo "No ffmpeg inside the archive" >&2; exit 1; }

mkdir -p "$BIN_DIR"
install -m 755 "$FOUND" "$BIN_DIR/backseat-ffmpeg-x86_64-unknown-linux-gnu"
cp "$(dirname "$(dirname "$FOUND")")/LICENSE.txt" "$BIN_DIR/FFmpeg-LICENSE.txt"
cat > "$BIN_DIR/FFmpeg-NOTICE.txt" <<EOF
Backseat ships FFmpeg (as backseat-ffmpeg), an unmodified static GPL build of
FFmpeg ${FFMPEG_VERSION}. See FFmpeg-LICENSE.txt.

Build: ${URL}
Build scripts: https://github.com/BtbN/FFmpeg-Builds
FFmpeg source: https://github.com/FFmpeg/FFmpeg (commit ${FFMPEG_VERSION##*-g})
EOF
