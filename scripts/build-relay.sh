#!/usr/bin/env bash
# Builds the relay the app puts on a server: static programs for x86_64 and
# aarch64, as <folder>/backseat-relay-<processor>.
# Usage: scripts/build-relay.sh <folder>
set -euo pipefail
ROOT=$(cd "$(dirname "$0")/.." && pwd)
OUT=$(realpath -m "$1")
cd "$ROOT"
TARGET=${CARGO_TARGET_DIR:-$ROOT/target}
mkdir -p "$OUT"
for arch in x86_64 aarch64; do
  triple=$arch-unknown-linux-musl
  rustup target add "$triple"
  # The relay is all Rust, so the linker that comes with Rust does for both.
  env "CARGO_TARGET_${arch^^}_UNKNOWN_LINUX_MUSL_LINKER=rust-lld" \
    CARGO_PROFILE_RELEASE_STRIP=symbols \
    cargo build --release --locked -p backseat-relay --target "$triple"
  install -m 755 "$TARGET/$triple/release/backseat-relay" "$OUT/backseat-relay-$arch"
done
