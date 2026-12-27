#!/usr/bin/env bash
# Bibliotecas do sistema usadas na compilação e nos testes em Ubuntu.
set -euo pipefail
sudo apt-get update -qq
sudo apt-get install -y -qq --no-install-recommends \
  pkg-config libxkbcommon-dev libwayland-dev libx11-dev libxi-dev xvfb \
  libx11-xcb1 libxcursor1 libxkbcommon-x11-0 dbus-daemon

# Só os testes precisam de um KDE Plasma, que roda sem tela, com os portais de verdade.
if [ "${GITHUB_JOB:-}" = testes ]; then
  sudo apt-get install -y -qq --no-install-recommends \
    kwin-common kwin-wayland xwayland xdg-desktop-portal-kde qt6-wayland \
    qml6-module-org-kde-kirigami qml6-module-qtquick-controls qml6-module-qtquick-layouts \
    qml6-module-qt5compat-graphicaleffects
fi
