#!/usr/bin/env bash
# SPDX-License-Identifier: AGPL-3.0-only
# Builds the module that looks at photos of things (ADR 0187) from
# crates/capita-picture into app/features/market/picture.wasm. The model it
# reads lies beside it: tools/picture-model/make.py.
#   app/scripts/build-picture-wasm.sh          build and copy
#   app/scripts/build-picture-wasm.sh --check  build, fail if the shipped
#                                             file differs (CI)
# Four numbers at once (simd128): every browser since 2021, Safari since
# 16.4; an older phone cannot load it and shows no proposals.
# Paths are written without the builder's folders (as build-ballot-wasm.sh).
set -euo pipefail
cd "$(dirname "$0")/../.."
export RUSTUP_TOOLCHAIN="${RUSTUP_TOOLCHAIN:-$(sed -n 's/^  RUSTUP_TOOLCHAIN: "\(.*\)"$/\1/p' .github/workflows/ci.yml)}"
rustup target add wasm32-unknown-unknown >/dev/null
sysroot=$(rustc --print sysroot)
commit=$(rustc -vV | sed -n 's/^commit-hash: //p')
export RUSTFLAGS="-C target-feature=+simd128 --remap-path-prefix=$PWD=/capita --remap-path-prefix=${CARGO_HOME:-$HOME/.cargo}=/cargo --remap-path-prefix=$sysroot=/rust --remap-path-prefix=$sysroot/lib/rustlib/src/rust=/rustc/$commit"
export CARGO_TARGET_DIR=target/picture-wasm
# For speed, not for size: it reckons for a second on a phone.
export CARGO_PROFILE_WASM_OPT_LEVEL=3
cargo build -q --locked -p capita-picture --profile wasm --target wasm32-unknown-unknown
built=target/picture-wasm/wasm32-unknown-unknown/wasm/capita_picture.wasm
shipped=app/features/market/picture.wasm
if [ "${1:-}" = "--check" ]; then
  if ! cmp -s "$built" "$shipped"; then
    echo "::error::app/features/market/picture.wasm is not what crates/capita-picture builds: run app/scripts/build-picture-wasm.sh and commit it"
    sha256sum "$built" "$shipped" || true
    exit 1
  fi
  echo "picture.wasm matches its source"
else
  cp "$built" "$shipped"
  ls -l "$shipped"
fi
