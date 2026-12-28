#!/usr/bin/env bash
# Só serve uma fonte sintética ao painel iniciado no barramento do ensaio.
set -euo pipefail
[[ ${KKVM_VM_DESCARTAVEL:-} == 1 && -f "$HOME/privado" && $EUID != 0 ]] || exit 2
unset DISPLAY WAYLAND_DISPLAY
trap 'kill $(jobs -p) 2>/dev/null || true' EXIT
source ci/pipewire.sh
source ci/fonte-linux.sh
"$KKVM_TESTE_PORTAL" --ignored --exact seletor_da_instalacao
