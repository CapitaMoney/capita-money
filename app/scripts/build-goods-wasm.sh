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
# What the module asks of the browser: randomness, and nothing else.
node -e '
  const asked = WebAssembly.Module.imports(new WebAssembly.Module(require("fs").readFileSync(process.argv[1]))).map((i) => i.name);
  const more = asked.filter((n) => !/^(__wbg_getRandomValues_[0-9a-f]{16}|__wbindgen_init_externref_table)$/.test(n));
  if (more.length || !asked.length) { console.error("goods module asks for:", more.length ? more : "nothing, is this the module?"); process.exit(1); }
' "$out/goods-module_bg.wasm"
ls -l "$out"/goods-module*
