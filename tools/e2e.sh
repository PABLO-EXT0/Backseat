#!/usr/bin/env bash
# The phone's Kotlin link against the real laptop side. Run inside a Sway or
# Hyprland session with PipeWire; needs foot, wl-clipboard and parecord.
# It types into a terminal it opens, and uses the clipboard.
set -euo pipefail
ROOT=$(cd "$(dirname "$0")/.." && pwd)
WORK=$(mktemp -d)
# BACKSEAT=<AppImage> tests the built app in place of a debug build.
if [ -z "${BACKSEAT:-}" ]; then cargo build -q -p phone-remote-host --manifest-path "$ROOT/Cargo.toml"; fi
mkfifo "$WORK/in"
foot sh -c "stty -echonl; cat > '$WORK/typed.txt'" >/dev/null 2>&1 &
FOOT=$!
PHONE_REMOTE_DIR="$WORK/data" ${BACKSEAT:-"$ROOT/target/debug/phone-remote-host"} ${BACKSEAT:+--service} < "$WORK/in" > "$WORK/host.log" 2>&1 &
HOST=$!
exec 3>"$WORK/in"
trap 'kill $HOST $FOOT 2>/dev/null || true' EXIT
sleep 1
if command -v swaymsg >/dev/null && swaymsg -t get_version >/dev/null 2>&1; then
    swaymsg -q "bindsym Mod4+k exec touch $WORK/super_k"
    swaymsg -q "bindsym --whole-window Mod4+button5 exec touch $WORK/super_scroll"
fi
echo pair >&3
[ -z "${BACKSEAT:-}" ] || sleep 8
sleep 1
export PHONE_REMOTE_LINK
PHONE_REMOTE_LINK=$(grep -o 'phoneremote://.*' "$WORK/host.log" | sed "s/&at=.*/\&at=127.0.0.1:47810/")
(cd "$ROOT/android-link" && gradle --no-daemon -q ${GRADLE_ARGS:-} test)
echo "--- phones known to the running server:"
PHONE_REMOTE_DIR="$WORK/data" ${BACKSEAT:-"$ROOT/target/debug/phone-remote-host"} list | cut -c1-12,65-
kill -TERM $HOST
wait $HOST && echo "stopped cleanly"
test ! -e "$WORK/data/control.sock"
echo "--- typed into the terminal:"
cat -v "$WORK/typed.txt"
echo "--- shortcuts seen by the desktop:"
ls "$WORK" | grep super_ || true
echo "--- laptop side:"
grep -v phoneremote "$WORK/host.log"
echo "work folder: $WORK"
