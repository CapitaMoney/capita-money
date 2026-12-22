#!/usr/bin/env bash
# SPDX-License-Identifier: AGPL-3.0-only
# Builds the chat's WebAssembly module of the app (ADR 0070) from
# crates/capita-chat-wasm into app/features/chat/module/ (chat.js,
# chat_bg.wasm, a few MB: not in the repository; the app builds make it).
#   app/scripts/build-chat-wasm.sh
# Needs clang for ring's C code (a Mac's own clang knows no WebAssembly:
# the llvm of Homebrew does; the script finds it). The bindings are written by
# wasm-bindgen in exactly the version of Cargo.lock.
set -euo pipefail
cd "$(dirname "$0")/../.."
export RUSTUP_TOOLCHAIN="${RUSTUP_TOOLCHAIN:-$(sed -n 's/^  RUSTUP_TOOLCHAIN: "\(.*\)"$/\1/p' .github/workflows/ci.yml)}"
rustup target add wasm32-unknown-unknown >/dev/null
if [ -z "${CC_wasm32_unknown_unknown:-}" ] && ! clang --target=wasm32-unknown-unknown -c -x c /dev/null -o /dev/null 2>/dev/null; then
  for llvm in /opt/homebrew/opt/llvm /opt/homebrew/opt/llvm@* /usr/local/opt/llvm /usr/local/opt/llvm@*; do
    if [ -x "$llvm/bin/clang" ]; then
      export CC_wasm32_unknown_unknown="$llvm/bin/clang" AR_wasm32_unknown_unknown="$llvm/bin/llvm-ar"
    fi
  done
fi
version=$(sed -n '/^name = "wasm-bindgen"$/{n;s/^version = "\(.*\)"$/\1/p;}' Cargo.lock)
tools=target/wasm-tools/$version
if [ ! -x "$tools/bin/wasm-bindgen" ]; then
  CARGO_TARGET_DIR=target/wasm-tools/build cargo install -q --locked --root "$tools" --version "$version" wasm-bindgen-cli
fi
sysroot=$(rustc --print sysroot)
commit=$(rustc -vV | sed -n 's/^commit-hash: //p')
# Randomness comes from the browser (getrandom's JavaScript backend). Paths
# are written without the builder's folders (as build-ballot-wasm.sh).
export RUSTFLAGS="--cfg getrandom_backend=\"wasm_js\" --remap-path-prefix=$PWD=/capita --remap-path-prefix=${CARGO_HOME:-$HOME/.cargo}=/cargo --remap-path-prefix=$sysroot=/rust --remap-path-prefix=$sysroot/lib/rustlib/src/rust=/rustc/$commit"
export CARGO_TARGET_DIR=target/chat-wasm
cargo build -q --locked -p capita-chat-wasm --profile wasm --target wasm32-unknown-unknown
out=app/features/chat/module
mkdir -p "$out"
"$tools/bin/wasm-bindgen" --target web --no-typescript --out-name chat --out-dir "$out" \
  target/chat-wasm/wasm32-unknown-unknown/wasm/capita_chat_wasm.wasm
ls -l "$out"
