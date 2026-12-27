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
export HOME="$lab" XDG_RUNTIME_DIR="$lab"
unset WAYLAND_DISPLAY DISPLAY XDG_SESSION_TYPE DBUS_SESSION_BUS_ADDRESS PIPEWIRE_REMOTE
seconds=${KKVM_VIDEO_SEGUNDOS:-0}
[[ $seconds =~ ^[0-9]{1,4}$ ]] && ((10#$seconds <= 7200)) || exit 2
case ${KKVM_PERFIL_VIDEO:-} in
  amostra) seconds=300 ;;
  completo) seconds=1500 ;;
esac
timeout "$((90 + 10#$seconds))" dbus-run-session -- bash -eu <<'LAB'
trap 'kill $(jobs -p) 2>/dev/null || true' EXIT
pipewire >/dev/null 2>&1 &
wireplumber >/dev/null 2>&1 &
for i in {1..100}; do
  if [[ -S "$XDG_RUNTIME_DIR/pipewire-0" ]]; then break; fi
  sleep .05
done
if [[ -n ${KKVM_PERFIL_VIDEO:-} ]]; then
  KKVM_FONTE=numerada cargo test --locked --release -p kkvm-imagem-linux --test portal -- --ignored --nocapture --exact seletor_e_captura
  exit
fi
gst-launch-1.0 -q videotestsrc is-live=true pattern=smpte ! \
  video/x-raw,format=BGRx,width=640,height=360,framerate=30/1 ! \
  pipewiresink mode=provide stream-properties='props,node.name=kkvm-lab,media.class=Video/Source,media.role=Screen' \
  >/dev/null 2>&1 &
export KKVM_FONTE
KKVM_FONTE=$(python3 - <<'PY'
import json, subprocess, time
for _ in range(100):
    for item in json.loads(subprocess.check_output(["pw-dump"])):
        props = (item.get("info") or {}).get("props", {})
        if props.get("node.name") == "kkvm-lab":
            print(item["id"], props["object.serial"])
            raise SystemExit
    time.sleep(.05)
raise SystemExit("O PipeWire não publicou a imagem de teste.")
PY
)
cargo test --locked -p kkvm-imagem-linux --test portal -- --ignored --nocapture --exact seletor_e_captura
LAB
