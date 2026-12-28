#!/usr/bin/env bash
# GNOME com um monitor virtual e sem X11. Somente em VM isolada.
set -euo pipefail
if [[ $(uname -s) != Linux || ${KKVM_VM_DESCARTAVEL:-} != 1 || $EUID == 0 ]]; then
  echo 'Use uma conta comum numa VM Linux descartável com KKVM_VM_DESCARTAVEL=1.' >&2
  exit 2
fi
cargo build --locked -p kkvm-lab-window
cargo test --locked -p kkvm-platform-linux --test gnome --no-run
cargo test --locked -p kkvm-imagem-linux --test gnome --no-run
lab=$(mktemp -d)
cleanup() {
  # Os serviços ativados pelo barramento saem com ele. Dê tempo à última gravação do dconf.
  for i in {1..20}; do
    rm -rf "$lab" 2>/dev/null && return
    sleep .1
  done
  rm -rf "$lab"
}
trap cleanup EXIT
ulimit -c 0
# Não herdar a sessão, as permissões nem o barramento de acessibilidade de quem invocou o ensaio.
timeout 75 env -i PATH="$PATH" HOME="$lab" XDG_RUNTIME_DIR="$lab" LANG=C.UTF-8 \
  CARGO_HOME="${CARGO_HOME:-$HOME/.cargo}" RUSTUP_HOME="${RUSTUP_HOME:-$HOME/.rustup}" \
  XDG_SESSION_TYPE=wayland XDG_CURRENT_DESKTOP=GNOME XDG_SESSION_DESKTOP=gnome \
  KKVM_VM_DESCARTAVEL=1 WAYLAND_DISPLAY=kkvm-test LIBGL_ALWAYS_SOFTWARE=1 \
  dbus-run-session -- bash -eu -o pipefail 3>&2 2>/dev/null <<'LAB'
# Só os diagnósticos da bancada, sem os registros dos serviços da sessão.
exec 2>&3 3>&-
trap 'kill $(jobs -p) 2>/dev/null || true' EXIT
gsettings set org.gnome.desktop.interface toolkit-accessibility true
gsettings set org.gnome.shell start-in-overview false
gsettings set org.gnome.shell welcome-dialog-last-shown-version '50.1'
source ci/pipewire.sh
gnome-shell --headless --wayland --wayland-display="$WAYLAND_DISPLAY" --no-x11 \
  --virtual-monitor=1280x720 >/dev/null 2>&1 &
pid=$!
property() {
  gdbus call --session --dest "$1" --object-path "$2" \
    --method org.freedesktop.DBus.Properties.Get "$3" "$4"
}
for i in {1..200}; do
  kill -0 "$pid"
  if property org.gnome.Shell /org/gnome/Shell org.gnome.Shell ShellVersion 2>/dev/null; then
    break
  fi
  sleep .05
done
test -S "$XDG_RUNTIME_DIR/$WAYLAND_DISPLAY"
dbus-update-activation-environment WAYLAND_DISPLAY XDG_CURRENT_DESKTOP XDG_SESSION_TYPE
/usr/libexec/xdg-desktop-portal-gnome >/dev/null 2>&1 &
/usr/libexec/xdg-desktop-portal --replace >/dev/null 2>&1 &
for iface in InputCapture RemoteDesktop ScreenCast; do
  property org.freedesktop.portal.Desktop /org/freedesktop/portal/desktop \
    "org.freedesktop.portal.$iface" version
done
touch "$XDG_RUNTIME_DIR/portal-privado"
stdbuf -oL dbus-monitor --profile "type='method_call'" | python3 -B ci/gnome.py observar &
for i in {1..100}; do
  if [[ -f $XDG_RUNTIME_DIR/observando ]]; then break; fi
  sleep .05
done
test -f "$XDG_RUNTIME_DIR/observando"
python3 -B ci/gnome.py aceitar &
helper=$!
timeout 30 cargo test --locked --offline -p kkvm-platform-linux --test gnome -- --ignored
wait "$helper"
python3 -B ci/gnome.py responder &
controller=$!
timeout 35 cargo test --locked --offline -p kkvm-imagem-linux --test gnome -- --ignored
wait "$controller"
test -f "$XDG_RUNTIME_DIR/abrir-1"
test ! -f "$XDG_RUNTIME_DIR/abrir-2"
test ! -f "$XDG_RUNTIME_DIR/mostrar-4"
echo 'Entrada cancelada, ativada e devolvida. Três seleções de tela, uma abertura do PipeWire.'
LAB
