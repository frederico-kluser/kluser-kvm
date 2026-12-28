#!/usr/bin/env bash
# Bibliotecas do sistema usadas na compilação e nos testes em Ubuntu.
set -euo pipefail
sudo apt-get update -qq
# Para os testes do adaptador de Linux.
desktop=(libx11-xcb1 libxcursor1 libxkbcommon-x11-0 dbus-daemon x11-xserver-utils)
if [ "${GITHUB_JOB:-}" = testes ]; then
  # Um KDE Plasma, que roda sem tela, com os portais de verdade.
  desktop+=(
    kwin-common kwin-wayland xwayland xdg-desktop-portal-kde qt6-wayland
    pipewire-bin wireplumber gstreamer1.0-tools gnome-keyring iproute2 dpkg-dev coturn nftables
    python3-xlib python3-pyatspi openssl at-spi2-core libglib2.0-bin desktop-file-utils xauth
    qml6-module-org-kde-kirigami qml6-module-qtquick-controls qml6-module-qtquick-layouts
    qml6-module-qt5compat-graphicaleffects
  )
fi
# Em algumas máquinas do CI, o espelho mais próximo leva minutos. Depois de um, ele é esquecido, e o
# que falta vem do principal.
mirrors=/etc/apt/apt-mirrors.txt
if [ -f "$mirrors" ] && ! sudo timeout 60 \
  apt-get install -y -qq --no-install-recommends --download-only "${desktop[@]}"; then
  sudo sed -i '/azure/d' "$mirrors"
  echo "Espelho lento, trocado por:" && cat "$mirrors"
fi
sudo apt-get install -y -qq --no-install-recommends "${desktop[@]}"
sudo apt-get install -y -qq --no-install-recommends \
  pkg-config libxkbcommon-dev libwayland-dev libx11-dev libxi-dev xvfb mesa-vulkan-drivers

# O processo da imagem é separado da janela. Os testes usam só cenas sintéticas.
sudo apt-get install -y -qq --no-install-recommends \
  libgstreamer1.0-dev libgstreamer-plugins-base1.0-dev \
  gstreamer1.0-plugins-base gstreamer1.0-plugins-good gstreamer1.0-plugins-ugly \
  gstreamer1.0-libav gstreamer1.0-pipewire
