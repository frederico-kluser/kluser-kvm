#!/bin/bash
# PROVISÓRIO: lint, amostra, medidas e ensaios no runner descartável do macOS. Sai antes da revisão.
S=$PWD; cd ../../../.. || exit 1
W=$(mktemp -d)
passo() { echo; echo "################ $*"; }
limite() { perl -e 'alarm shift; exec @ARGV' "$@"; }

passo sistema
sw_vers; sysctl -n machdep.cpu.brand_string hw.ncpu; uptime
ioreg -r -d 1 -w 0 -c IOAccelerator | grep -o '"Device Utilization %"=[0-9]*' || echo "a placa não diz quanto trabalha"

passo amostra
KKVM_AMOSTRA="$W/macos.h264" cargo test --locked -p kkvm-media-macos --lib -- --ignored --nocapture gravar_amostra 2>&1 | tail -8
echo AMOSTRA-INICIO; base64 -b 2000 -i "$W/macos.h264"; echo AMOSTRA-FIM; shasum -a 256 "$W/macos.h264" | cut -c1-64
if [ ! -f fixtures/video/macos.h264 ]; then
  mkdir -p fixtures/video && cp "$W/macos.h264" fixtures/video/
  cargo test --locked -p kkvm-media-macos --test amostras 2>&1 | tail -25
fi

passo medidas
cargo test --release --locked -p kkvm-media-macos --lib --no-run 2>&1 | tail -3
uptime
cargo test --release --locked -p kkvm-media-macos --lib -- --ignored --nocapture medir 2>&1 | grep -v "^$" | tail -20

passo exemplo
cargo build --release --locked -p kkvm-media-macos --example imagem 2>&1 | tail -3
for f in motorista virtual fecha; do
  clang -O2 -fobjc-arc -Wno-deprecated-declarations -framework Cocoa -framework ScreenCaptureKit -framework VideoToolbox \
    -framework CoreMedia -framework CoreVideo -framework ApplicationServices -o "$W/$f" "$S/$f.m" 2>&1 | grep -E "error|undefined" -A3
done
M="$W/motorista"
# Um pacote aberto pelo sistema não herda as permissões do runner.
A="$W/Ensaio.app/Contents"; mkdir -p "$A/MacOS"; cp target/release/examples/imagem "$A/MacOS/imagem" || exit 0
cat > "$A/Info.plist" <<P
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
<key>CFBundleIdentifier</key><string>com.example.ensaio</string>
<key>CFBundleExecutable</key><string>imagem</string>
<key>CFBundleName</key><string>Ensaio</string>
<key>CFBundlePackageType</key><string>APPL</string>
<key>LSMinimumSystemVersion</key><string>14.0</string>
</dict></plist>
P
codesign -s - --force "$W/Ensaio.app" 2>&1

N=0
ensaia() { # ensaia <título> <argumentos do exemplo>
  N=$((N + 1)); L="$W/$N.log"; : > "$L"; passo "$1"; shift
  open -n -W --stdout "$L" --stderr "$L" "$W/Ensaio.app" --args "$@" & O=$!
}
abre() { "$M" espera abre 10; }
aperta() { limite 20 "$M" aperta 0 "$1"; "$M" espera fecha 5; }
ate() { for _ in $(seq 1 "$2"); do grep -q "$1" "$L" && return; sleep 1; done; echo "   nada de “$1” em $2 s"; }
fim() {
  for _ in $(seq 1 "${1:-60}"); do kill -0 $O 2>/dev/null || break; sleep 1; done
  kill -0 $O 2>/dev/null && { echo "   não terminou"; pkill -f Ensaio.app; }
  if [ "$("$M" seletor | tr -dc 0-9)" != 0 ]; then echo "   seletor aberto depois do fim"; aperta Cancel; fi
  cat "$L"
}
indicador() {
  "$M" menus | grep -i -e "controlcenter$" -e recording | sed 's/.*Description=/   indicador: /'
  pmset -g assertions | grep -i "imagem\|DisplaySleep" | sed 's/^/   acordado: /'
}
foto() {
  screencapture -x -t jpg "$W/f.jpg" && sips -Z 900 -s formatOptions 50 "$W/f.jpg" >/dev/null 2>&1 \
    && { echo "FOTO-INICIO $1"; base64 -b 2000 -i "$W/f.jpg"; echo "FOTO-FIM $1"; }
}
"$M" move 500 5

passo "fechar o seletor pelo programa"
F="$W/Fecha.app/Contents"; mkdir -p "$F/MacOS"; cp "$W/fecha" "$F/MacOS/imagem"
sed 's/com.example.ensaio/com.example.fecha/; s/Ensaio/Fecha/' "$A/Info.plist" > "$F/Info.plist"
codesign -s - --force "$W/Fecha.app" 2>&1
open -n -W --stdout "$W/fecha.log" --stderr "$W/fecha.log" "$W/Fecha.app" & O=$!
for _ in $(seq 1 60); do kill -0 $O 2>/dev/null || break; sleep 1; done
kill -0 $O 2>/dev/null && pkill -f Fecha.app
cat "$W/fecha.log"
if [ "$("$M" seletor | tr -dc 0-9)" != 0 ]; then echo "   seletor aberto depois do fim"; aperta Cancel; fi

ensaia "cancelar no botão" tela 5; abre; aperta Cancel; fim
ensaia "cancelar com Esc" tela 5; abre; sleep 1; "$M" tecla 53; "$M" espera fecha 5; fim
ensaia "desistir, e escolher depois no seletor que ficou" desistir; abre; ate "se o seletor" 20; "$M" seletor; aperta "Share Apple"; sleep 2; indicador; fim

ensaia "outro pedido antes de encerrar o primeiro" trocar; abre; aperta "Share Apple"; abre; aperta "Share Apple"; fim 30

"$M" modo 1920 1080 600 & D=$!
sleep 3; "$M" afasta; sleep 1; "$M" afasta
ensaia "cena em 1080p" cena 20; abre; aperta "Share Apple"; sleep 6; indicador; foto cena; ate "captura encerrada\|ERRADO" 90; sleep 2; indicador; fim
ensaia "ponteiro em cima da cena" cena 3; abre; aperta "Share Apple"; sleep 2; "$M" move 1020 755; fim; "$M" move 500 5
ensaia "a tela muda de modo" tela 14; abre; aperta "Share Apple"; sleep 5; kill $D; sleep 1; echo "   voltou ao modo inicial"; fim
"$M" afasta
ensaia "cena em 1024 × 768" cena 8; abre; aperta "Share Apple"; fim

mkfifo "$W/entrada"; "$W/virtual" < "$W/entrada" & V=$!
exec 3> "$W/entrada"; sleep 5
ensaia "cena em uma tela Retina" cena 10; abre; aperta "Share Ensaio"; fim 90
ensaia "a segunda tela muda de escala, de forma, de lugar e some" tela 40; abre; limite 20 "$M" arvore 0 | grep AXButton; aperta "Share Ensaio"; sleep 4
echo 1 >&3; sleep 4; echo 900 >&3; sleep 4; echo "1024 50" >&3; sleep 4; echo fora >&3; fim
exec 3>&-; sleep 1; kill $V 2>/dev/null

ensaia "abrir e fechar 50 vezes" repetir 50
while kill -0 $O 2>/dev/null; do "$M" espera abre 3; aperta "Share Apple"; done > "$W/apertos"
grep -c "apertar: 0" "$W/apertos"; fim

ensaia "a tela dorme" tela 30; abre; aperta "Share Apple"; sleep 4; pmset displaysleepnow; sleep 4; caffeinate -u -t 3; fim

passo fim; uptime
exit 0
