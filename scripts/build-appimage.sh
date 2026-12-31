#!/usr/bin/env bash
# Builds the laptop app: one AppImage with ffmpeg and the server relay inside.
# Needs `npm ci --prefix .github/release` (the Tauri CLI) to have run.
# Usage: scripts/build-appimage.sh <version> <output file>
set -euo pipefail
ROOT=$(cd "$(dirname "$0")/.." && pwd)
VERSION=$1
OUT=$(realpath -m "$2")
export APPIMAGE_EXTRACT_AND_RUN=1
cd "$ROOT"

test -x src-tauri/binaries/backseat-ffmpeg-x86_64-unknown-linux-gnu || scripts/fetch-ffmpeg.sh
TARGET=${CARGO_TARGET_DIR:-$ROOT/target}
rm -rf "$TARGET/release/bundle/appimage"
.github/release/node_modules/.bin/tauri build --ci --bundles appimage \
  --config "{\"version\":\"$VERSION\"}"
BUILT=$(realpath "$(ls "$TARGET"/release/bundle/appimage/*.AppImage | head -n 1)")

WORK=$(mktemp -d)
trap 'rm -rf "$WORK"' EXIT
(cd "$WORK" && "$BUILT" --appimage-extract >/dev/null)
APP="$WORK/squashfs-root"

# linuxdeploy rewrites every program in usr/bin. FFmpeg needs none of that.
cp src-tauri/binaries/backseat-ffmpeg-x86_64-unknown-linux-gnu "$APP/usr/bin/backseat-ffmpeg"
# What "Use it away from home" puts on a server. Added after linuxdeploy, which
# must not touch these.
scripts/build-relay.sh "$APP/usr/lib/backseat-relay"
# What "Unlock after a restart" installs: one static program, which runs as root.
rustup target add x86_64-unknown-linux-musl
CARGO_TARGET_X86_64_UNKNOWN_LINUX_MUSL_LINKER=rust-lld CARGO_PROFILE_RELEASE_STRIP=symbols \
  cargo build --release --locked -p backseat-unlock --target x86_64-unknown-linux-musl
install -m 755 "$TARGET/x86_64-unknown-linux-musl/release/backseat-unlock" "$APP/usr/lib/backseat-unlock"
patchelf --remove-rpath "$APP/usr/bin/backseat"
# The sound server's library has to be the system's own, to match the server.
rm -f "$APP"/usr/lib/libpipewire-0.3.so*

# Newer desktops (Arch, CachyOS) stall on an older bundled WebKit under Wayland,
# so the system's libraries are used whenever they are all there.
cat >"$APP/AppRun.new" <<'RUN'
#!/usr/bin/env bash
set -e
here="$(dirname "$(readlink -f "$0")")"
export APPDIR="${APPDIR:-$here}"
if ! ldd "$here/usr/bin/backseat" 2>/dev/null | grep -q "not found"; then
  exec "$here/usr/bin/backseat" "$@"
fi
export LD_LIBRARY_PATH="$here/usr/lib${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}"
if [ -f "$here/apprun-hooks/linuxdeploy-plugin-gtk.sh" ]; then
  source "$here/apprun-hooks/linuxdeploy-plugin-gtk.sh"
fi
exec "$here/AppRun.wrapped" "$@"
RUN
test -e "$APP/AppRun.wrapped" || ln -s usr/bin/backseat "$APP/AppRun.wrapped"
rm "$APP/AppRun"
mv "$APP/AppRun.new" "$APP/AppRun"
chmod 755 "$APP/AppRun"
chmod -R a+rX "$APP"

TOOL="$WORK/appimagetool"
curl -fsSL --retry 3 -o "$TOOL" \
  https://github.com/AppImage/appimagetool/releases/download/1.9.1/appimagetool-x86_64.AppImage
echo "ed4ce84f0d9caff66f50bcca6ff6f35aae54ce8135408b3fa33abfc3cb384eb0  $TOOL" | sha256sum -c -
chmod +x "$TOOL"
ARCH=x86_64 "$TOOL" --no-appstream "$APP" "$OUT"
chmod +x "$OUT"
