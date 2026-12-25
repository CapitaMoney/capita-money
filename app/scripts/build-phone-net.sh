#!/usr/bin/env bash
# SPDX-License-Identifier: AGPL-3.0-only
# Builds the network part inside the phone app (ADR 0150) from
# crates/capita-phone-net into the shells, where it is not in the repository:
#   app/scripts/build-phone-net.sh android           phones (arm64, 32-bit arm)
#   app/scripts/build-phone-net.sh android-emulator  the emulator on a computer (x86_64)
#   app/scripts/build-phone-net.sh ios               iPhone and simulator (on a Mac)
# Android needs its NDK (ANDROID_NDK_LATEST_HOME or ANDROID_NDK_HOME). A shell
# built without this script works, over relays only.
set -euo pipefail
cd "$(dirname "$0")/../.."
what=${1:-}
export RUSTUP_TOOLCHAIN="${RUSTUP_TOOLCHAIN:-$(sed -n 's/^  RUSTUP_TOOLCHAIN: "\(.*\)"$/\1/p' .github/workflows/ci.yml)}"
export CARGO_TARGET_DIR=target/phone-net
sysroot=$(rustc --print sysroot)
commit=$(rustc -vV | sed -n 's/^commit-hash: //p')
# Paths are written without the builder's folders (as build-chat-wasm.sh).
remap="--remap-path-prefix=$PWD=/capita --remap-path-prefix=${CARGO_HOME:-$HOME/.cargo}=/cargo --remap-path-prefix=$sysroot=/rust --remap-path-prefix=$sysroot/lib/rustlib/src/rust=/rustc/$commit"

# What runs only on a computer is built fast, not small.
quick="--config profile.phone.lto=false --config profile.phone.codegen-units=16 --config profile.phone.opt-level=1"

android() { # Rust's name, the compiler's name, Android's name, more for cargo
  local clang="$ndk/$2$api-clang" name=${1//-/_}
  rustup target add "$1" >/dev/null
  # Newer phones have memory pages of 16 KB.
  env "CARGO_TARGET_$(tr a-z A-Z <<<"$name")_LINKER=$clang" "CC_$name=$clang" "AR_$name=$ndk/llvm-ar" \
    RUSTFLAGS="$remap -C link-arg=-Wl,-z,max-page-size=16384 -C link-arg=-Wl,-soname,libcapita_phone_net.so" \
    cargo rustc -q --locked -p capita-phone-net --lib --crate-type cdylib --profile phone --target "$1" ${4:-}
  mkdir -p "$out/$3"
  cp "$CARGO_TARGET_DIR/$1/phone/libcapita_phone_net.so" "$out/$3/"
}

apple() { # Rust's name, more for cargo
  rustup target add "$1" >/dev/null
  IPHONEOS_DEPLOYMENT_TARGET=15.0 RUSTFLAGS="$remap" \
    cargo rustc -q --locked -p capita-phone-net --lib --crate-type staticlib --profile phone --target "$1" ${2:-}
}

case $what in
  android | android-emulator)
    ndk="${ANDROID_NDK_LATEST_HOME:-${ANDROID_NDK_HOME:?no Android NDK}}/toolchains/llvm/prebuilt/linux-x86_64/bin"
    api=$(sed -n 's/.*minSdkVersion = \([0-9]*\).*/\1/p' app/android/variables.gradle)
    out=app/android/app/src/main/jniLibs
    if [ "$what" = android ]; then
      android aarch64-linux-android aarch64-linux-android arm64-v8a
      android armv7-linux-androideabi armv7a-linux-androideabi armeabi-v7a
    else
      android x86_64-linux-android x86_64-linux-android x86_64 "$quick"
    fi
    ls -l "$out"/*
    ;;
  ios)
    out=app/plugins/capita-ios/CapitaPhoneNet.xcframework
    lib=libcapita_phone_net.a sim=$CARGO_TARGET_DIR/ios-simulator include=crates/capita-phone-net/include
    apple aarch64-apple-ios
    for target in aarch64-apple-ios-sim x86_64-apple-ios; do apple "$target" "$quick"; done
    mkdir -p "$sim"
    lipo -create "$CARGO_TARGET_DIR/aarch64-apple-ios-sim/phone/$lib" "$CARGO_TARGET_DIR/x86_64-apple-ios/phone/$lib" -output "$sim/$lib"
    rm -rf "$out"
    xcodebuild -create-xcframework \
      -library "$CARGO_TARGET_DIR/aarch64-apple-ios/phone/$lib" -headers "$include" \
      -library "$sim/$lib" -headers "$include" -output "$out"
    ls -l "$out"/*
    ;;
  *)
    echo "usage: $0 android | android-emulator | ios" >&2
    exit 2
    ;;
esac
