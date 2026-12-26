#!/usr/bin/env bash
# A headless Sway desktop with sound and the real laptop side, then the app in the emulator.
# Usage: dbus-run-session -- .github/e2e/run.sh <debug apk> <folder for pictures and logs>
set -euo pipefail
APK=$1
OUT=$(mkdir -p "$2" && cd "$2" && pwd)
ROOT=$(cd "$(dirname "$0")/../.." && pwd)
WORK=$(mktemp -d)
export XDG_RUNTIME_DIR="$WORK/run"
mkdir -m 700 "$XDG_RUNTIME_DIR"
trap 'cp "$WORK"/*.log "$WORK"/typed.txt "$OUT"/ 2>/dev/null || true; kill $(jobs -p) 2>/dev/null || true' EXIT

pipewire >"$WORK/pipewire.log" 2>&1 &
sleep 1
wireplumber >"$WORK/wireplumber.log" 2>&1 &
pipewire-pulse >"$WORK/pulse.log" 2>&1 &
printf 'output HEADLESS-1 resolution 1920x1200\noutput HEADLESS-1 bg #1d1f2b solid_color\n' >"$WORK/sway.conf"
WLR_BACKENDS=headless WLR_RENDERER=pixman WLR_LIBINPUT_NO_DEVICES=1 sway -c "$WORK/sway.conf" >"$WORK/sway.log" 2>&1 &
timeout 30 bash -c "until ls $XDG_RUNTIME_DIR/wayland-? >/dev/null 2>&1; do sleep 1; done"
export WAYLAND_DISPLAY=wayland-1
export SWAYSOCK
SWAYSOCK=$(ls "$XDG_RUNTIME_DIR"/sway-ipc.*.sock)
foot -f 'monospace:size=20' sh -c "echo 'Backseat test laptop'; cat > '$WORK/typed.txt'" >"$WORK/foot.log" 2>&1 &

mkfifo "$WORK/in"
PHONE_REMOTE_DIR="$WORK/data" "$ROOT/target/debug/phone-remote-host" <"$WORK/in" >"$WORK/host.log" 2>&1 &
exec 3>"$WORK/in"
sleep 2
export PHONE_REMOTE_DIR="$WORK/data" # for "status" later
echo pair >&3
sleep 1
# 10.0.2.2 is how the emulator reaches the machine it runs on.
LINK=$(grep -ao 'phoneremote://[^[:space:]]*' "$WORK/host.log" | tail -n 1 | sed 's/&at=.*/\&at=10.0.2.2:47810/')
test -n "$LINK"

adb install -r "$APK"
adb shell pm grant space.vortexmc.backseat.debug android.permission.RECORD_AUDIO
adb shell pm grant space.vortexmc.backseat.debug android.permission.POST_NOTIFICATIONS
adb logcat -c
# Kept as it comes, so that it survives if the emulator dies.
adb logcat -v time >"$OUT/logcat.txt" 2>&1 &
status=0
LINK="$LINK" HOST="$ROOT/target/debug/phone-remote-host" OUT="$OUT" TYPED="$WORK/typed.txt" node "$ROOT/.github/e2e/drive.mjs" || status=$?
sudo dmesg | tail -n 60 >"$OUT/dmesg.txt" || true
pgrep -af qemu >"$OUT/emulator-process.txt" || echo "the emulator process is gone" >"$OUT/emulator-process.txt"
cp "$RUNNER_TEMP/emulator.log" "$OUT/" || true
# The pairing code is spent, but it has no business in an uploaded log.
sed -i 's/code=[A-Za-z0-9_-]*/code=…/g' "$WORK/host.log"
exit $status
