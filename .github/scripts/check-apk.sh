#!/usr/bin/env bash
# The scanner library uses androidx classes it doesn't declare as dependencies. Without them the
# build still passes and the app closes when the scanner opens, so look inside the APK.
set -euo pipefail
apk=$1
dexdump=$(find "$ANDROID_HOME/build-tools" -name dexdump -type f | sort -V | tail -n 1)
out=$(mktemp)
"$dexdump" -d "$apk" >"$out"
missing=$(comm -23 \
  <(grep -o 'Landroidx/[A-Za-z0-9/_$]*;' "$out" | sort -u) \
  <(sed -n "s/.*Class descriptor *: '\(.*\)'.*/\1/p" "$out" | sort -u))
rm "$out"
if [ -n "$missing" ]; then
  printf 'The app uses classes that are not in the APK:\n%s\n' "$missing" >&2
  exit 1
fi
