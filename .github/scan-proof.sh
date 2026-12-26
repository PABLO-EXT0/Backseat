#!/usr/bin/env bash
set -uo pipefail
P=space.vortexmc.backseat
mkdir -p proof
tap() { # tap the first thing on screen with this text
  for _ in $(seq 20); do
    adb shell uiautomator dump /sdcard/u.xml >/dev/null 2>&1
    at=$(adb shell cat /sdcard/u.xml | tr '>' '\n' | grep -m1 -E "(text|content-desc)=\"$1\"" | sed -n 's/.*bounds="\[\([0-9]*\),\([0-9]*\)\]\[\([0-9]*\),\([0-9]*\)\]".*/\1 \2 \3 \4/p')
    if [ -n "$at" ]; then read -r a b c d <<<"$at"; adb shell input tap $(((a + c) / 2)) $(((b + d) / 2)); return 0; fi
    sleep 3
  done
  echo "not on screen: $1"; return 1
}
for v in before after; do
  adb uninstall $P >/dev/null 2>&1
  adb install "$RUNNER_TEMP/$v.apk"
  adb logcat -c
  adb shell am start -n $P/.MainActivity
  sleep 10
  tap "Scan the code" || true
  sleep 4
  tap "While using the app" || true
  sleep 8
  adb exec-out screencap -p >proof/$v.png
  adb logcat -d >proof/$v.log
  echo "== $v"
  adb shell dumpsys activity activities | grep -i -E "topResumedActivity|mResumedActivity"
  grep -A8 "FATAL EXCEPTION" proof/$v.log | head -20
  echo "process: $(adb shell pidof $P)"
done
