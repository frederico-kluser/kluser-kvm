#!/usr/bin/env bash
# Sonda temporária do runner macOS: permissões, sessão e comportamento de eventos.
set -u
exec 2>&1
O="${RUNNER_TEMP:-/tmp}/sonda"; mkdir -p "$O"
echo "== sistema"; sw_vers; csrutil status; launchctl managername; id -un
echo "== tcc"; sqlite3 "/Library/Application Support/com.apple.TCC/TCC.db" "select service, client, auth_value from access" 2>&1 | head -60
echo "== arvore"; p=$$; while [ "$p" -gt 1 ]; do ps -o pid=,ppid=,comm= -p "$p"; p=$(ps -o ppid= -p "$p" | tr -d ' '); done
echo "== teclado"; defaults read com.apple.HIToolbox AppleSelectedInputSources 2>&1 | head -20; hidutil list 2>/dev/null | cut -c1-170 | head -30
R=../../../..; (cd $R && cargo build --locked -p kkvm-lab-window 2>&1 | tail -2); export LAB="$PWD/$R/target/debug/kkvm-lab-window"; ls -la "$LAB"
for f in estado estados dissocia atalho; do
  clang -O1 -fobjc-arc -Wno-deprecated-declarations -framework AppKit -framework ApplicationServices -framework Carbon -framework IOKit -o "$O/$f" $f.m || continue
  echo "== $f"; (cd "$O" && ./$f); echo "saida=$?"
done
echo "== lab"; cat "$O/lab.txt"
