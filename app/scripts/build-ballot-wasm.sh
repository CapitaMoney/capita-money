#!/usr/bin/env bash
# SPDX-License-Identifier: AGPL-3.0-only
# Builds the secret ballot's WebAssembly module of the app (ADR 0035) from
# crates/capita-ballot-wasm into app/features/voting/ballot.wasm.
#   app/scripts/build-ballot-wasm.sh          build and copy
#   app/scripts/build-ballot-wasm.sh --check  build, fail if the shipped
#                                             file differs (CI)
# Paths are written without the builder's folders, so that every machine
# with the same compiler builds the same bytes. The standard library's own
# paths are written as the compiler writes them without its source
# component (`/rustc/<commit>/library/…`): with rust-src installed it would
# name the local copy instead.
set -euo pipefail
cd "$(dirname "$0")/../.."
export RUSTUP_TOOLCHAIN="${RUSTUP_TOOLCHAIN:-$(sed -n 's/^  RUSTUP_TOOLCHAIN: "\(.*\)"$/\1/p' .github/workflows/ci.yml)}"
rustup target add wasm32-unknown-unknown >/dev/null
sysroot=$(rustc --print sysroot)
commit=$(rustc -vV | sed -n 's/^commit-hash: //p')
export RUSTFLAGS="--remap-path-prefix=$PWD=/capita --remap-path-prefix=${CARGO_HOME:-$HOME/.cargo}=/cargo --remap-path-prefix=$sysroot=/rust --remap-path-prefix=$sysroot/lib/rustlib/src/rust=/rustc/$commit"
export CARGO_TARGET_DIR=target/ballot-wasm
cargo build -q --locked -p capita-ballot-wasm --profile wasm --target wasm32-unknown-unknown
built=target/ballot-wasm/wasm32-unknown-unknown/wasm/capita_ballot_wasm.wasm
shipped=app/features/voting/ballot.wasm
if [ "${1:-}" = "--check" ]; then
  if ! cmp -s "$built" "$shipped"; then
    echo "::error::app/features/voting/ballot.wasm is not what crates/capita-ballot-wasm builds: run app/scripts/build-ballot-wasm.sh and commit it"
    sha256sum "$built" "$shipped" || true
    exit 1
  fi
  echo "ballot.wasm matches its source"
else
  mkdir -p "$(dirname "$shipped")"
  cp "$built" "$shipped"
  ls -l "$shipped"
fi
