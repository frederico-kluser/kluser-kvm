#!/usr/bin/env bash
# Sonda temporária do runner macOS, com teclado e mouse HID virtuais.
set -u
exec 2>&1
O="${RUNNER_TEMP:-/tmp}/sonda"; mkdir -p "$O"
R=../../../..; (cd $R && cargo build --locked -p kkvm-lab-window 2>&1 | tail -2); export LAB="$PWD/$R/target/debug/kkvm-lab-window"
cat > "$O/ent.plist" <<'P'
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict><key>com.apple.developer.hid.virtual.device</key><true/></dict></plist>
P
F="-O1 -fobjc-arc -Wno-deprecated-declarations -framework AppKit -framework ApplicationServices -framework Carbon -framework IOKit"
clang $F -o "$O/virtual" virtual.m || exit 1
echo "== sem entitlement"; (cd "$O" && ./virtual); echo "saida=$?"
codesign -s - -f --entitlements "$O/ent.plist" "$O/virtual"; codesign -d --entitlements - "$O/virtual"
echo "== com entitlement"; (cd "$O" && ./virtual); echo "saida=$?"
echo "== lab"; cat "$O/lab-virtual.txt"
log show --last 3m --predicate 'process == "amfid" OR eventMessage CONTAINS "hid.virtual"' --style compact 2>/dev/null | tail -8
