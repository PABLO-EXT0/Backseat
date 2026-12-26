#!/usr/bin/env bash
# Installs Backseat's laptop side for this user, starts it now and at every login.
# Run it again to update. "./install.sh remove" takes it away (paired phones are kept).
set -euo pipefail
HERE=$(cd "$(dirname "$0")" && pwd)
BIN="$HOME/.local/bin/backseat"
UNIT="${XDG_CONFIG_HOME:-$HOME/.config}/systemd/user/backseat.service"
APP="${XDG_DATA_HOME:-$HOME/.local/share}/applications/backseat-pair.desktop"

if [ "${1:-}" = remove ]; then
  systemctl --user disable --now backseat.service 2>/dev/null || true
  rm -f "$BIN" "$BIN-pair" "$UNIT" "$APP"
  echo "Backseat is removed."
  exit 0
fi

# What the program calls on. Anything missing is installed, which asks for your password.
missing=()
command -v ffmpeg >/dev/null || missing+=(ffmpeg)
command -v pw-metadata >/dev/null || missing+=(pipewire)
command -v wpctl >/dev/null || missing+=(wireplumber)
if [ ${#missing[@]} -gt 0 ]; then
  echo "Installing: ${missing[*]}"
  if command -v pacman >/dev/null; then sudo pacman -S --needed --noconfirm "${missing[@]}"
  elif command -v apt-get >/dev/null; then sudo apt-get install -y "${missing[@]/pipewire/pipewire-bin}"
  elif command -v dnf >/dev/null; then sudo dnf install -y "${missing[@]/pipewire/pipewire-utils}"
  else echo "Install these first: ${missing[*]}" >&2; exit 1; fi
fi

install -Dm755 "$HERE/backseat" "$BIN"
install -Dm755 "$HERE/backseat-pair" "$BIN-pair"
install -Dm644 "$HERE/backseat.service" "$UNIT"
mkdir -p "$(dirname "$APP")"
sed "s|@BIN@|$BIN-pair|" "$HERE/backseat-pair.desktop" >"$APP"
systemctl --user daemon-reload
systemctl --user enable backseat.service
systemctl --user restart backseat.service
echo "Backseat is running. To pair your phone, open \"Backseat: pair a phone\" or run: $BIN pair"
