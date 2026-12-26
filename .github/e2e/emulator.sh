#!/usr/bin/env bash
# Boots an Android emulator with a screen lock and the on-screen keyboard.
set -euo pipefail
echo 'KERNEL=="kvm", GROUP="kvm", MODE="0666", OPTIONS+="static_node=kvm"' | sudo tee /etc/udev/rules.d/99-kvm4all.rules
sudo udevadm control --reload-rules
sudo udevadm trigger --name-match=kvm
BIN=$(dirname "$(find "$ANDROID_HOME/cmdline-tools" -name sdkmanager -type f | sort -V | tail -n 1)")
IMAGE="system-images;android-${API:-36};google_apis;x86_64"
yes | "$BIN/sdkmanager" --licenses >/dev/null 2>&1 || true
"$BIN/sdkmanager" emulator platform-tools "$IMAGE" >/dev/null
export ANDROID_AVD_HOME="$HOME/.android/avd"
mkdir -p "$ANDROID_AVD_HOME"
echo no | "$BIN/avdmanager" create avd --force -n phone -k "$IMAGE" -d pixel_7
printf 'hw.keyboard=no\nhw.ramSize=3072\n' >>"$ANDROID_AVD_HOME/phone.avd/config.ini"
nohup "$ANDROID_HOME/emulator/emulator" -avd phone -no-window -no-audio -no-boot-anim -no-snapshot \
  -gpu ${GPU:-swiftshader_indirect} ${EMULATOR_ARGS:-} >"$RUNNER_TEMP/emulator.log" 2>&1 &
ADB="$ANDROID_HOME/platform-tools/adb"
"$ADB" wait-for-device
timeout 600 bash -c "until [ \"\$($ADB shell getprop sys.boot_completed | tr -d '\r')\" = 1 ]; do sleep 5; done"
"$ADB" shell settings put secure show_ime_with_hard_keyboard 1
"$ADB" shell settings put global window_animation_scale 0
# Android's one-time "Viewing full screen" box would sit over the app.
"$ADB" shell settings put secure immersive_mode_confirmations confirmed
"$ADB" shell settings put system screen_off_timeout 1800000
"$ADB" shell svc power stayon true
"$ADB" shell locksettings set-pin 1111
# A phone with a lock starts locked: unlock it once, as its owner would.
sleep 5
"$ADB" shell input keyevent 224
"$ADB" shell wm dismiss-keyguard
sleep 2
"$ADB" shell input text 1111
"$ADB" shell input keyevent 66
sleep 3
"$ADB" shell dumpsys window | grep -i -E "keyguard|mCurrentFocus" | head -8
echo "$ANDROID_HOME/platform-tools" >>"$GITHUB_PATH"
