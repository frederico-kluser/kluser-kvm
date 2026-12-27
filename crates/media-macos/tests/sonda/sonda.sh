#!/bin/bash
# PROVISÓRIO: sonda do runner descartável. Sai antes da revisão.
cd "$(dirname "$0")" || exit 1
W=$(mktemp -d)
passo() { echo; echo "################ $*"; }
compila() {
  clang -O2 -fobjc-arc -Wno-deprecated-declarations -framework Cocoa -framework ScreenCaptureKit -framework VideoToolbox \
    -framework CoreMedia -framework CoreVideo -framework QuartzCore -framework IOSurface -framework ApplicationServices \
    -o "$W/$1" "$1.m" 2>&1 | grep -E "error|undefined|symbol" -A3
}
for f in codec tela seletor motorista virtual; do compila $f; done
M="$W/motorista"
foto() {
  screencapture -x -t jpg "$W/f.jpg" && sips -Z 1000 -s formatOptions 50 "$W/f.jpg" >/dev/null 2>&1 \
    && { echo "FOTO-INICIO $1"; base64 -b 2000 -i "$W/f.jpg"; echo "FOTO-FIM $1"; }
}
novas() { "$M" janelas > "$W/depois"; grep -vxFf "$W/antes" "$W/depois"; }
limite() { perl -e 'alarm shift; exec @ARGV' "$@"; }

passo sistema
sw_vers; sysctl -n machdep.cpu.brand_string hw.model hw.ncpu hw.memsize; uptime; csrutil status
system_profiler SPDisplaysDataType 2>/dev/null | head -30

passo codificadores
limite 240 "$W/codec"

passo captura
limite 120 "$W/tela" provas

passo "tela que some"
rm -f /tmp/remover-tela; mkfifo "$W/entrada"; "$W/virtual" < "$W/entrada" & V=$!
exec 3> "$W/entrada"; sleep 5
( while [ ! -e /tmp/remover-tela ]; do sleep 0.1; done; echo x >&3 ) & R=$!
limite 40 "$W/tela" some
kill $R 2>/dev/null; exec 3>&-; sleep 1; kill $V 2>/dev/null

# O programa em um pacote, aberto pelo sistema: responde por si, sem herdar permissão alguma do runner.
A="$W/Ensaio.app/Contents"; mkdir -p "$A/MacOS"; cp "$W/seletor" "$A/MacOS/seletor"
cat > "$A/Info.plist" <<P
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
<key>CFBundleIdentifier</key><string>com.example.ensaio</string>
<key>CFBundleExecutable</key><string>seletor</string>
<key>CFBundleName</key><string>Ensaio</string>
<key>CFBundlePackageType</key><string>APPL</string>
<key>LSMinimumSystemVersion</key><string>14.0</string>
</dict></plist>
P
codesign -s - --force "$W/Ensaio.app" 2>&1

"$M" janelas > "$W/antes"
passo "janelas antes"; cat "$W/antes"; foto antes

passo "seletor, programa solto, Esc"
"$W/seletor" "$W/a.log" & P=$!
sleep 6; echo "-- janelas novas"; novas; foto solto
for pid in $(novas | awk '{print $2}' | sort -u); do echo "-- árvore de $pid"; limite 20 "$M" arvore "$pid"; done
"$M" tecla 53; sleep 2; echo "-- depois do Esc"; novas; foto esc
kill $P; sleep 2; echo "-- depois do fim"; novas; echo "-- registro"; cat "$W/a.log"

passo "seletor, pacote, escolha"
open -n "$W/Ensaio.app" --args "$W/b.log"
sleep 7; echo "-- janelas novas"; novas; foto pacote
for pid in $(novas | awk '{print $2}' | sort -u); do
  echo "-- árvore de $pid"; limite 20 "$M" arvore "$pid" | head -80
  for t in "Share" "Screen" "Display" "Entire"; do limite 20 "$M" aperta "$pid" "$t" && break; done
done
sleep 5; echo "-- depois de apertar"; novas; foto apertado; cat "$W/b.log"
if ! grep -q ESCOLHIDO "$W/b.log"; then
  "$M" clica 512 384; sleep 4; echo "-- depois do clique no meio"; novas; foto meio; cat "$W/b.log"
fi
sleep 3; echo "-- registro"; cat "$W/b.log"
pkill -f Ensaio.app; sleep 2; echo "-- depois do fim"; novas

passo "seletor fechado pelo programa"
"$W/seletor" "$W/c.log" fecha 6 & P=$!
sleep 5; echo "-- aberto"; novas; sleep 2; echo "-- fechado"; novas; foto fechado; kill $P; cat "$W/c.log"
"$W/seletor" "$W/d.log" fecha 6 solta prende & P=$!
sleep 5; echo "-- aberto"; novas; sleep 2; echo "-- fechado, com a principal presa"; novas; kill $P; sleep 1; cat "$W/d.log"

passo "seletor de um programa morto"
"$W/seletor" "$W/e.log" & P=$!
sleep 5; echo "-- aberto"; novas; kill -9 $P; sleep 2; echo "-- depois de SIGKILL"; novas; foto morto

passo fim; uptime
exit 0
