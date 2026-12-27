#!/bin/bash
# PROVISÓRIO: confere o código de macOS no Linux, onde a fila é menor. Sai antes da revisão.
cd ../../../.. || exit 1
echo "################ lint"
rustup target add aarch64-apple-darwin 2>&1 | tail -1
cargo clippy --locked --target aarch64-apple-darwin --all-targets -p kkvm-media-macos -- -D warnings 2>&1 | grep -v "Compiling\|Checking [^k]\|Download"
# Sem os recursos que só os ensaios pedem, como quando o aplicativo usa o crate.
cargo check --locked --target aarch64-apple-darwin -p kkvm-media-macos 2>&1 | grep -v "Compiling\|Checking [^k]\|Download"
echo "################ fim"
exit 0
