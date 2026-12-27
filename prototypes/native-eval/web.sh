#!/usr/bin/env bash
# Packages the NSH prototype for the web (WSL or Linux) into
# ~/verre-native-eval/nsh-web/.nsh/out/. Needs clang, llvm-ar, the Rust wasm32
# target and nsh-cli:
#
#   sudo apt-get install clang llvm
#   rustup target add wasm32-unknown-unknown
#   cargo install nsh-cli --version 0.11.1 --locked --root ~/verre-native-eval/tools
set -euo pipefail
source_dir=$(cd "$(dirname "$0")" && pwd)
work=$HOME/verre-native-eval
mkdir -p "$work"
rm -rf "$work/nsh-web/src" "$work/common"
mkdir -p "$work/nsh-web"
cp -r "$source_dir/nsh-web/." "$work/nsh-web/"
cp -r "$source_dir/common" "$work/common"
cd "$work/nsh-web"
export PATH="$HOME/.cargo/bin:/usr/local/bin:/usr/bin:/bin"
CC_wasm32_unknown_unknown=clang AR_wasm32_unknown_unknown=llvm-ar \
    "$work/tools/bin/nsh" package --target web
find .nsh/out -type f -printf '%s %p\n' | sort -rn
