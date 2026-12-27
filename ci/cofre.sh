#!/usr/bin/env bash
# Nunca use o cofre de uma pessoa. No Linux, inicie também uma sessão D-Bus privada.
set -euo pipefail
if [[ ${RUNNER_ENVIRONMENT:-} != github-hosted && ${KKVM_VM_DESCARTAVEL:-} != 1 ]]; then
  echo 'Este ensaio só roda em uma máquina descartável.' >&2
  exit 2
fi
cargo build --locked -p kkvm-identity --features os-vault --example cofre
if [[ $(uname -s) != Linux ]]; then
  exec target/debug/examples/cofre
fi
lab=$(mktemp -d)
trap 'rm -rf "$lab"' EXIT
export HOME="$lab" XDG_RUNTIME_DIR="$lab" XDG_DATA_HOME="$lab/.local/share" XDG_CONFIG_HOME="$lab/.config"
unset DISPLAY WAYLAND_DISPLAY DBUS_SESSION_BUS_ADDRESS GNOME_KEYRING_CONTROL
timeout 30 dbus-run-session -- bash -eu <<'LAB'
# O cofre e sua senha temporária não são compartilhados com outra sessão.
head -c 24 /dev/urandom | base64 | gnome-keyring-daemon --unlock --components=secrets >/dev/null
target/debug/examples/cofre
LAB
