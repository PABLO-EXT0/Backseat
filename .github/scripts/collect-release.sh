#!/usr/bin/env bash
# Copies the files a release is made of, and nothing else, out of the downloaded
# artifacts (one folder per artifact) into a new folder.
# Usage: RELEASE_VERSION=1.2.3 .github/scripts/collect-release.sh <downloads> <new folder>
set -euo pipefail

SRC=$1
OUT=$2
VERSION=${RELEASE_VERSION:?}

mkdir "$OUT"
take() {
  local file="$SRC/$1/$2"
  if [ -L "$SRC/$1" ] || [ -L "$file" ] || [ ! -f "$file" ] || [ ! -s "$file" ]; then
    echo "Refusing to release: $1/$2 is missing, empty or not a plain file" >&2
    exit 1
  fi
  cp -- "$file" "$OUT/$2"
}

take linux-artifacts "Backseat-${VERSION}-linux-x86_64.AppImage"
take android-artifacts "Backseat-${VERSION}-android-arm64.apk"
