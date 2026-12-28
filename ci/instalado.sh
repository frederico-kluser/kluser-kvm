#!/usr/bin/env bash
# Executar pelo montador do DEB na VM de teste, sem acesso à sessão do hospedeiro.
set -euo pipefail
[[ -n ${SUDO_USER:-} && ${SUDO_USER:-root} != root ]] || exit 2
test -x /usr/bin/kluser-kvm
test -x target/debug/kkvm-lab-window
test -x "$1"
export KKVM_TESTE_PORTAL="$1"
source ci/duas-redes.sh
test -x target/debug/kluser-kvm-signal
test -x target/debug/examples/relay-deb
for online in 0 1 relay; do
  KKVM_TESTE_ONLINE=$online timeout --kill-after=10s 120 /usr/bin/python3 -IB ci/janela-linux.py "$lab"
done
