#!/usr/bin/env bash
# Confere o que os programas de verdade, já compilados, respondem no Linux.
set -euo pipefail

# Mostra o diagnóstico e exige estas linhas nele.
confere() {
  local resposta linha
  resposta=$(target/debug/kluser-kvm diagnostico)
  echo "$resposta"
  for linha in "$@"; do
    grep -qxF "$linha" <<< "$resposta" || { echo "Faltou a linha: $linha"; exit 1; }
  done
}

rede="Aparecer na rede local: O sistema não confirma [Mdns]"

unset DISPLAY WAYLAND_DISPLAY XDG_SESSION_TYPE
confere "Sessão gráfica: nenhuma" \
  "Imagem da tela: mostra a daqui, sim; abre a de outro, sim" \
  "Controlar outro computador: Não há sessão gráfica" \
  "Receber teclado e mouse: Não há sessão gráfica" \
  "$rede"

Xvfb :99 -nolisten tcp -noreset 2> /dev/null &
servidor=$!
trap 'kill "$servidor"' EXIT
timeout 30 bash -c 'until [ -S /tmp/.X11-unix/X99 ]; do sleep 0.1; done'
export DISPLAY=:99
confere "Sessão gráfica: X11" \
  "Controlar outro computador: Pronto [X11]" \
  "Receber teclado e mouse: Pronto [X11]" \
  "$rede"


# Sem o processo de vídeo, o controle continua disponível e o diagnóstico explica o que falta.
pasta=$(mktemp -d)
trap 'kill "$servidor"; rm -rf "$pasta"' EXIT
cp target/debug/{kluser-kvm,kluser-kvm-agent} "$pasta/"
resposta=$("$pasta/kluser-kvm" diagnostico)
grep -qxF 'Controlar outro computador: Pronto [X11]' <<< "$resposta"
grep -qF 'Falta o programa kluser-kvm-imagem' <<< "$resposta"
