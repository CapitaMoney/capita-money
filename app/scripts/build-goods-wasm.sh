#!/usr/bin/env bash
# SPDX-License-Identifier: AGPL-3.0-only
# Builds the module that makes a seller's files ready on the phone (ADR
# 0151) from crates/capita-goods-wasm into app/features/market/
# (goods-module.js, goods-module_bg.wasm, 3 MB packed: not in the repository;
# the app builds make it once the market has screens, task 2.56).
#   app/scripts/build-goods-wasm.sh
# Paths are written without the builder's folders (as build-ballot-wasm.sh).
# Its own doors are plain (goods_run); wasm-bindgen, in exactly the version
# of the lock file, only binds the browser's randomness, which a reader of
# PDF links in. It asks for nothing else: checked below.
set -euo pipefail
cd "$(dirname "$0")/../.."
export RUSTUP_TOOLCHAIN="${RUSTUP_TOOLCHAIN:-$(sed -n 's/^  RUSTUP_TOOLCHAIN: "\(.*\)"$/\1/p' .github/workflows/ci.yml)}"
rustup target add wasm32-unknown-unknown >/dev/null
sysroot=$(rustc --print sysroot)
commit=$(rustc -vV | sed -n 's/^commit-hash: //p')
export RUSTFLAGS="--remap-path-prefix=$PWD=/capita --remap-path-prefix=${CARGO_HOME:-$HOME/.cargo}=/cargo --remap-path-prefix=$sysroot=/rust --remap-path-prefix=$sysroot/lib/rustlib/src/rust=/rustc/$commit"
export CARGO_TARGET_DIR=target/goods-wasm
cargo build -q --locked --manifest-path tools/book/Cargo.toml -p capita-goods-wasm --profile wasm --target wasm32-unknown-unknown
version=$(sed -n '/^name = "wasm-bindgen"$/{n;s/^version = "\(.*\)"$/\1/p;}' tools/book/Cargo.lock)
tools=target/wasm-tools/$version
if [ ! -x "$tools/bin/wasm-bindgen" ]; then
  RUSTFLAGS="" CARGO_TARGET_DIR=target/wasm-tools/build cargo install -q --locked --root "$tools" --version "$version" wasm-bindgen-cli
fi
out=app/features/market
"$tools/bin/wasm-bindgen" --target web --no-typescript --out-name goods-module --out-dir "$out" \
  target/goods-wasm/wasm32-unknown-unknown/wasm/capita_goods_wasm.wasm
# What the browser hands the module: randomness, and nothing else.
asked=$(sed -n '/^function __wbg_get_imports/,/^}/p' "$out/goods-module.js" | grep -oE '__wb[A-Za-z_]+[0-9a-f]*: function' | grep -vE '^__(wbg_getRandomValues_[0-9a-f]+|wbindgen_[a-z_]+): ' || true)
if [ -n "$asked" ]; then
  echo "goods module: asks for more than randomness: $asked" >&2
  exit 1
fi
ls -l "$out"/goods-module*
