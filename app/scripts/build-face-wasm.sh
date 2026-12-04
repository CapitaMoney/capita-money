#!/usr/bin/env bash
# SPDX-License-Identifier: AGPL-3.0-only
# Builds the face check's WebAssembly module of the app (ADR 0038) from
# crates/capita-face-wasm into app/features/verify/face.wasm (about 11 MB:
# not in the repository; the Android and iPhone builds make it).
#   app/scripts/build-face-wasm.sh
# Paths are written without the builder's folders (as build-ballot-wasm.sh).
# `getrandom` has no source of randomness in a bare WebAssembly module; the
# face check needs none (the challenge comes from the identity service).
set -euo pipefail
cd "$(dirname "$0")/../.."
export RUSTUP_TOOLCHAIN="${RUSTUP_TOOLCHAIN:-$(sed -n 's/^  RUSTUP_TOOLCHAIN: "\(.*\)"$/\1/p' .github/workflows/ci.yml)}"
rustup target add wasm32-unknown-unknown >/dev/null
sysroot=$(rustc --print sysroot)
commit=$(rustc -vV | sed -n 's/^commit-hash: //p')
export RUSTFLAGS="--cfg getrandom_backend=\"unsupported\" --remap-path-prefix=$PWD=/capita --remap-path-prefix=${CARGO_HOME:-$HOME/.cargo}=/cargo --remap-path-prefix=$sysroot=/rust --remap-path-prefix=$sysroot/lib/rustlib/src/rust=/rustc/$commit"
export CARGO_TARGET_DIR=target/face-wasm
cargo build -q --locked -p capita-face-wasm --profile wasm --target wasm32-unknown-unknown
built=target/face-wasm/wasm32-unknown-unknown/wasm/capita_face_wasm.wasm
shipped=app/features/verify/face.wasm
mkdir -p "$(dirname "$shipped")"
cp "$built" "$shipped"
ls -l "$shipped"
sha256sum "$shipped"
