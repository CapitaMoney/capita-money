#!/usr/bin/env bash
# SPDX-License-Identifier: AGPL-3.0-only
# Builds the module that makes a seller's files ready on the phone (ADR
# 0151) from crates/capita-goods-wasm into app/features/market/goods.wasm (a
# few MB: not in the repository; the app builds make it).
#   app/scripts/build-goods-wasm.sh
# Paths are written without the builder's folders (as build-ballot-wasm.sh).
# It needs no randomness and nothing else of its host.
set -euo pipefail
cd "$(dirname "$0")/../.."
export RUSTUP_TOOLCHAIN="${RUSTUP_TOOLCHAIN:-$(sed -n 's/^  RUSTUP_TOOLCHAIN: "\(.*\)"$/\1/p' .github/workflows/ci.yml)}"
rustup target add wasm32-unknown-unknown >/dev/null
sysroot=$(rustc --print sysroot)
commit=$(rustc -vV | sed -n 's/^commit-hash: //p')
export RUSTFLAGS="--cfg getrandom_backend=\"unsupported\" --remap-path-prefix=$PWD=/capita --remap-path-prefix=${CARGO_HOME:-$HOME/.cargo}=/cargo --remap-path-prefix=$sysroot=/rust --remap-path-prefix=$sysroot/lib/rustlib/src/rust=/rustc/$commit"
export CARGO_TARGET_DIR=target/goods-wasm
cargo build -q --locked --manifest-path tools/book/Cargo.toml -p capita-goods-wasm --profile wasm --target wasm32-unknown-unknown
built=target/goods-wasm/wasm32-unknown-unknown/wasm/capita_goods_wasm.wasm
shipped=app/features/market/goods.wasm
cp "$built" "$shipped"
ls -l "$shipped"
sha256sum "$shipped"
