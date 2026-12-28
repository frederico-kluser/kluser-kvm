#!/usr/bin/env bash
# Compartilhado pelos ensaios de ci/imagem-linux.sh e ci/gnome.sh, dentro
# do barramento e do diretório temporário exclusivos da sessão de teste.
if [[ $HOME != "$XDG_RUNTIME_DIR" || -n ${DISPLAY:-} || $0 == "$BASH_SOURCE" ]]; then
  echo 'Inicie a bancada pelo lançador de uma VM descartável.' >&2
  exit 2
fi

unset PIPEWIRE_REMOTE PIPEWIRE_RUNTIME_DIR PIPEWIRE_CORE
pipewire >/dev/null 2>&1 &
server=$!
for i in {1..100}; do
  kill -0 "$server"
  if [[ -S "$XDG_RUNTIME_DIR/pipewire-0" ]] && pw-cli info 0 >/dev/null 2>&1; then break; fi
  sleep .05
done
pw-cli info 0 >/dev/null 2>&1 || { echo 'O PipeWire da bancada não iniciou.' >&2; exit 1; }

# Se o gerenciador iniciar antes do servidor, ele pode sair e deixar os
# dois nós de vídeo publicados, mas sem ligação.
wireplumber >/dev/null 2>&1 &
manager=$!
python3 - <<'PY'
import json
import subprocess
import time

for _ in range(100):
    nodes = json.loads(subprocess.check_output(["pw-dump"], stderr=subprocess.DEVNULL))
    for node in nodes:
        props = (node.get("info") or {}).get("props") or {}
        if node["type"].endswith(":Client") and props.get("application.name") == "WirePlumber":
            raise SystemExit(0)
    time.sleep(0.05)
raise SystemExit("O WirePlumber não entrou no servidor da bancada.")
PY
kill -0 "$manager"
