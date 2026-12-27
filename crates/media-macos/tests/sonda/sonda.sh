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
janelas() { "$M" janelas | grep -v "Cursor\|Backstop\|Finder\|Dock |\|UserNotificationCenter"; }
limite() { perl -e 'alarm shift; exec @ARGV' "$@"; }

passo sistema
sw_vers; uptime

passo "ritmo da captura"
limite 90 "$W/tela" ritmo

passo "tela que muda de lugar"
mkfifo "$W/entrada"; "$W/virtual" < "$W/entrada" & V=$!
exec 3> "$W/entrada"; sleep 5
limite 60 "$W/tela" lugar
exec 3>&-; sleep 1; kill $V 2>/dev/null

# Um programa que obedece ordens por uma fila. O pacote, aberto pelo sistema, não herda permissão do runner.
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
N=0
abrir() { # abrir <nome> [quieto]
  N=$((N + 1)); L="$W/$N.log"; F="$W/$N.fila"; mkfifo "$F"
  passo "seletor: $1"
  open -n "$W/Ensaio.app" --args "$L" "${2:-normal}" "$F"
  exec 4<> "$F"
  sleep 1; ordem prepara
}
ordem() { echo "-- $*"; echo "$1" >&4; }
seletor() { "$M" espera "$1" "$2"; }
aperta() { echo "-- apertar $1"; limite 20 "$M" aperta 0 "$1"; }
fim() {
  sleep 1; exec 4>&-; pkill -f Ensaio.app; sleep 1
  # O que sobrou aberto é fechado como uma pessoa faria, para não atrapalhar o próximo.
  if [ "$("$M" seletor | tr -dc 0-9)" != 0 ]; then echo "-- sobrou aberto"; limite 20 "$M" aperta 0 Cancel; seletor fecha 3; fi
  echo "-- registro"; cat "$L"
}

for vez in 1 2; do
abrir "pacote, Esc $vez"
ordem abre; seletor abre 5; sleep 1; echo "-- Esc"; "$M" tecla 53; seletor fecha 5; sleep 3; fim
done

abrir "seletor órfão, e outro pedido do mesmo programa"
ordem abre; seletor abre 5; sleep 1; ordem solta; ordem inativo; sleep 1; ordem prepara; ordem abre; sleep 1; "$M" seletor
aperta "Share Apple"; seletor fecha 5; sleep 2; ordem mexe; sleep 2; ordem conta; ordem inativo; sleep 2; ordem conta; sleep 2; ordem conta
ordem para; sleep 1; fim

abrir "seletor órfão de outro programa: quem morre"
ordem abre; seletor abre 5; sleep 1; ordem sai; sleep 1; echo "-- registro"; cat "$L"; exec 4>&-
abrir "seletor órfão de outro programa: quem chega"
ordem abre; sleep 1; "$M" seletor; aperta "Share Apple"; seletor fecha 5; sleep 2; "$M" seletor; fim

abrir "parar pelo sistema"
ordem abre; seletor abre 5; sleep 1; aperta "Share Apple"; seletor fecha 5; sleep 2; ordem mexe
limite 20 "$M" menus "Control Center" > /dev/null; sleep 1
limite 20 "$M" detalhe AXUnknown sensor-indicator; foto detalhe
for b in Stop Parar Sharing; do limite 20 "$M" aperta 0 $b && break; done
sleep 3; "$M" menus; foto depois; ordem conta; fim

# Sem pacote, como quem roda pelo terminal.
solto() {
  N=$((N + 1)); L="$W/$N.log"; F="$W/$N.fila"; mkfifo "$F"
  passo "programa solto: $1"
  "$W/seletor" "$L" normal "$F" & S=$!
  exec 4<> "$F"; sleep 1; ordem prepara
}
for vez in 1 2; do
solto "Esc $vez"
ordem abre; seletor abre 5; sleep 1; echo "-- Esc"; "$M" tecla 53; seletor fecha 5; sleep 3; kill $S; fim
done
solto "botão de cancelar"
ordem abre; seletor abre 5; sleep 1; aperta Cancel; seletor fecha 5; sleep 3; kill $S; fim

passo fim; uptime
exit 0
