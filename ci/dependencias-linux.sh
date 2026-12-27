#!/usr/bin/env bash
# Bibliotecas do sistema usadas na compilação e nos testes em Ubuntu.
set -euo pipefail
sudo apt-get update -qq
sudo apt-get install -y -qq --no-install-recommends \
  pkg-config libxkbcommon-dev libwayland-dev libx11-dev libxi-dev xvfb \
  libx11-xcb1 libxcursor1 libxkbcommon-x11-0 dbus-daemon
