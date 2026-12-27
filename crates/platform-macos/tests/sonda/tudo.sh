#!/usr/bin/env bash
# Sonda temporária do runner macOS.
set -u
exec 2>&1
O="${RUNNER_TEMP:-/tmp}/sonda"; mkdir -p "$O"
R=../../../..; (cd $R && cargo build --locked -p kkvm-lab-window 2>&1 | tail -2); export LAB="$PWD/$R/target/debug/kkvm-lab-window"
F="-O1 -fobjc-arc -Wno-deprecated-declarations -framework AppKit -framework ApplicationServices -framework Carbon -framework IOKit"
for s in resto resto3 resto4 caps; do echo "== $s"; clang $F -o "$O/$s" $s.m && (cd "$O" && ./$s; echo "saida=$?"; grep -v ponteiro lab.txt); done
echo "== janela propria"; (cd "$O" && ./resto associa; ./resto dissocia)
