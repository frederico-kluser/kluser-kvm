#!/usr/bin/env bash
# Só em uma VM descartável. Uma fonte de barras de cor, sem sessão gráfica.
set -euo pipefail
if [[ ${RUNNER_ENVIRONMENT:-} != github-hosted && ${KKVM_VM_DESCARTAVEL:-} != 1 ]]; then
  echo 'Este ensaio precisa de uma VM descartável com KKVM_VM_DESCARTAVEL=1.' >&2
  exit 2
fi
profile=()
case ${KKVM_PERFIL_VIDEO:-} in
  '') ;;
  curto|amostra|completo)
    [[ -z ${KKVM_VIDEO_SEGUNDOS:-} ]] || exit 2
    profile=(--release) ;;
  *) exit 2 ;;
esac
cargo test --locked "${profile[@]}" -p kkvm-imagem-linux --test portal --no-run
export CARGO_HOME=${CARGO_HOME:-"$HOME/.cargo"}
export RUSTUP_HOME=${RUSTUP_HOME:-"$HOME/.rustup"}
lab=$(mktemp -d)
trap 'rm -rf "$lab"' EXIT
export HOME="$lab" XDG_RUNTIME_DIR="$lab" XDG_CACHE_HOME="$lab/cache"
unset WAYLAND_DISPLAY DISPLAY XDG_SESSION_TYPE DBUS_SESSION_BUS_ADDRESS PIPEWIRE_REMOTE
seconds=${KKVM_VIDEO_SEGUNDOS:-0}
[[ $seconds =~ ^[0-9]{1,4}$ ]] && ((10#$seconds <= 7200)) || exit 2
case ${KKVM_PERFIL_VIDEO:-} in
  amostra) seconds=300 ;;
  completo) seconds=1500 ;;
esac
timeout "$((90 + 10#$seconds))" dbus-run-session -- bash -eu <<'LAB'
trap 'kill $(jobs -p) 2>/dev/null || true' EXIT
source ci/pipewire.sh
if [[ -n ${KKVM_PERFIL_VIDEO:-} ]]; then
  # A primeira carga cataloga todos os plugins do sistema. Faça isso uma
  # vez no cache privado, antes de cronometrar a publicação de cada fonte.
  gst-inspect-1.0 pipewiresink >/dev/null
  KKVM_FONTE=numerada cargo test --locked --release -p kkvm-imagem-linux --test portal -- --ignored --nocapture --exact seletor_e_captura
  exit
fi
source ci/fonte-linux.sh
cargo test --locked -p kkvm-imagem-linux --test portal -- --ignored --nocapture --exact seletor_e_captura
LAB
