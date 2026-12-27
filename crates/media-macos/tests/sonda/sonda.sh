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

passo captura
limite 60 "$W/tela" provas
passo "captura parada"
limite 30 "$W/tela" parada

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

abrir "botão de cancelar"
ordem metodos; ordem abre; seletor abre 5; sleep 1; aperta Cancel; seletor fecha 5; sleep 6; fim

abrir "Esc, e abrir outra vez"
ordem abre; seletor abre 5; sleep 1; echo "-- Esc"; "$M" tecla 53; seletor fecha 5; sleep 8
ordem abre; seletor abre 5; sleep 1; aperta Cancel; seletor fecha 5; sleep 2; fim

abrir "desativar"
ordem abre; seletor abre 5; sleep 1; ordem inativo; seletor fecha 8; ordem solta; seletor fecha 3; ordem zero; seletor fecha 3; fim

abrir "zero capturas"
ordem abre; seletor abre 5; sleep 1; ordem zero; seletor fecha 4; ordem inativo; seletor fecha 4; fim

abrir "pedir de novo"
ordem abre; seletor abre 5; sleep 1; ordem abre; seletor fecha 3; ordem nada; seletor fecha 3; ordem presente; seletor fecha 3; foto presente
ordem inativo; seletor fecha 3; ordem abre; seletor fecha 3; fim

abrir "trocar a configuração"
ordem abre; seletor abre 5; sleep 1; ordem configura; seletor fecha 3; ordem inativo; seletor fecha 3; fim

abrir "sair com ele aberto"
ordem abre; seletor abre 5; sleep 1; ordem sai; seletor fecha 6; fim

abrir "terminar com ele aberto"
ordem abre; seletor abre 5; sleep 1; ordem termina; seletor fecha 6; fim

abrir "escolher depois de desativar"
ordem abre; seletor abre 5; sleep 1; ordem inativo; sleep 1; aperta "Share Apple"; seletor fecha 5; sleep 3; janelas; fim

abrir "escolher depois de desativar e soltar"
ordem abre; seletor abre 5; sleep 1; ordem solta; ordem inativo; sleep 1; aperta "Share Apple"; seletor fecha 5; sleep 3; janelas; fim

abrir "sem janela e sem ficar na frente" quieto
ordem abre; seletor abre 5; sleep 1; aperta "Share Apple"; seletor fecha 5; sleep 2; "$M" menus; janelas; foto quieto
ordem inativo; sleep 2; "$M" menus; ordem para; sleep 1; "$M" menus; janelas; fim

abrir "parar pelo sistema"
ordem abre; seletor abre 5; sleep 1; aperta "Share Apple"; seletor fecha 5; sleep 2; "$M" menus; foto barra
for i in Screen Shar Video audio-video Ensaio; do limite 20 "$M" menus "$i" > "$W/menu"; grep -q apertar "$W/menu" && break; done; cat "$W/menu"; foto menu
limite 20 "$M" aperta 0 Stop; sleep 4; janelas; "$M" menus; foto parado; fim

passo codificadores
limite 200 "$W/codec"

passo "tela que some"
rm -f /tmp/remover-tela; mkfifo "$W/entrada"; "$W/virtual" < "$W/entrada" & V=$!
exec 3> "$W/entrada"; sleep 5
( while [ ! -e /tmp/remover-tela ]; do sleep 0.1; done; echo x >&3 ) & R=$!
limite 40 "$W/tela" some
kill $R 2>/dev/null; exec 3>&-; sleep 1; kill $V 2>/dev/null

passo "tela que dorme"
limite 60 "$W/tela" dorme
passo "tela trancada"
limite 60 "$W/tela" trava; foto trancada

passo fim; uptime
exit 0
