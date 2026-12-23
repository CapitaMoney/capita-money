# SPDX-License-Identifier: AGPL-3.0-only
# The room the hosting packages are built in (ADR 0100): the same compilers
# and libraries for everybody, so that two people who build the same commit
# get the same bytes. Everything is named exactly: the image by its hash, the
# Debian packages by the day of the archive, the Rust compiler by version.
# Debian 12, because programs built here run on every Linux with glibc 2.36
# or newer (Debian 12, Raspberry Pi OS 12, Ubuntu 24.04, RockOS).
FROM debian:bookworm-slim@sha256:8fc23199a66929a35c183c2592c022cd5a99f07fd512fc0e1b9cee4b7329fe2c

ARG SNAPSHOT=20261215T000000Z
RUN rm -f /etc/apt/sources.list.d/* \
 && printf 'deb [check-valid-until=no] http://snapshot.debian.org/archive/debian/%s bookworm main\ndeb [check-valid-until=no] http://snapshot.debian.org/archive/debian-security/%s bookworm-security main\n' "$SNAPSHOT" "$SNAPSHOT" > /etc/apt/sources.list \
 && printf 'Acquire::Retries "5";\n' > /etc/apt/apt.conf.d/80-retries \
 && apt-get update \
 && apt-get install -y --no-install-recommends \
      ca-certificates curl git make perl pkg-config protobuf-compiler python3 \
      clang gcc g++ libc6-dev \
      gcc-aarch64-linux-gnu g++-aarch64-linux-gnu libc6-dev-arm64-cross \
      gcc-riscv64-linux-gnu g++-riscv64-linux-gnu libc6-dev-riscv64-cross \
 && rm -rf /var/lib/apt/lists/*

ENV RUSTUP_HOME=/opt/rustup CARGO_HOME=/opt/cargo PATH=/opt/cargo/bin:/usr/sbin:/usr/bin:/sbin:/bin
# rustup by hash; the compiler itself is checked by rustup.
ARG RUST=1.97.0
RUN curl -fsSL -o /tmp/rustup-init https://static.rust-lang.org/rustup/archive/1.28.2/x86_64-unknown-linux-gnu/rustup-init \
 && echo "20a06e644b0d9bd2fbdbfd52d42540bdde820ea7df86e92e533c073da0cdd43c  /tmp/rustup-init" | sha256sum -c - \
 && chmod +x /tmp/rustup-init \
 && /tmp/rustup-init -y --no-modify-path --profile minimal --component rust-src --default-toolchain "$RUST" \
      --target wasm32v1-none,aarch64-unknown-linux-gnu,riscv64gc-unknown-linux-gnu \
 && rm /tmp/rustup-init \
 && chmod -R a+rwX /opt/cargo /opt/rustup

ENV CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_LINKER=aarch64-linux-gnu-gcc \
    CARGO_TARGET_RISCV64GC_UNKNOWN_LINUX_GNU_LINKER=riscv64-linux-gnu-gcc \
    CARGO_INCREMENTAL=0 LC_ALL=C TZ=UTC
WORKDIR /src
