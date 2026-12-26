#!/usr/bin/env bash
# The laptop download: the program, its installer and what the installer places.
# Usage: pack-laptop.sh <built program> <output .tar.gz>
set -euo pipefail
ROOT=$(cd "$(dirname "$0")/../.." && pwd)
WORK=$(mktemp -d)
trap 'rm -rf "$WORK"' EXIT
mkdir "$WORK/backseat"
cp "$ROOT"/packaging/* "$ROOT/LICENSE" "$WORK/backseat/"
cp "$1" "$WORK/backseat/backseat"
tar -C "$WORK" -czf "$2" backseat
