#!/usr/bin/env bash
# What building the laptop app needs on the Ubuntu runners.
set -euo pipefail
sudo apt-get update
sudo apt-get install -y libpipewire-0.3-dev libclang-dev pkg-config libwebkit2gtk-4.1-dev \
  libgtk-3-dev librsvg2-dev libappindicator3-dev libxdo-dev patchelf
