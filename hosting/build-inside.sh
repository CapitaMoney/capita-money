#!/usr/bin/env bash
# SPDX-License-Identifier: AGPL-3.0-only
# The part of build.sh that runs in the container. Not for calling by hand.
set -euo pipefail
# Always the same place, so that no path of a builder's computer gets in.
cp -a /given/. /src/ && cd /src
declare -A triple=([x86-64]=x86_64-unknown-linux-gnu [arm64]=aarch64-unknown-linux-gnu [riscv64]=riscv64gc-unknown-linux-gnu)
declare -A strip=([x86-64]=x86_64-linux-gnu-strip [arm64]=aarch64-linux-gnu-strip [riscv64]=riscv64-linux-gnu-strip)
targets=(); for a in $ARCHS; do targets+=(--target "${triple[$a]}"); done

services=(capita-host capita-chat-relay capita-chat-mailbox capita-door capita-issuer capita-keyshare capita-works)
cargo build --release --locked "${targets[@]}" -p capita-host -p capita-chat-relay -p capita-chat-mailbox \
  -p capita-door-service -p capita-issuer -p capita-keyshare-service -p capita-works-service \
  --features capita-issuer/openssl-built-in
if [ "$NODE" = 1 ]; then
  cargo build --release --locked "${targets[@]}" -p capita-node
  services+=(capita-node)
fi

for a in $ARCHS; do
  name=capita-host-$VERSION-$a; out=/tmp/pack/$name
  mkdir -p "$out/bin" "$out/rules" "$out/content" "$out/desk" "$out/trust"
  for s in "${services[@]}"; do
    install -m 755 "/target/${triple[$a]}/release/$s" "$out/bin/$s"
    "${strip[$a]}" --strip-all "$out/bin/$s"
  done
  mv "$out/bin/capita-host" "$out/capita-host"
  cp rules/*.toml rules/*.csv "$out/rules/"
  cp app/content/* "$out/content/"
  cp -r services/desk/. "$out/desk/"
  cp -r services/issuer/trust/. "$out/trust/"
  cp LICENSE hosting/README.md "$out/"
  chmod -R u=rwX,go=rX "$out"
  python3 -I - "$out" "$a" <<'PY'
import hashlib, json, os, sys
out, arch = sys.argv[1:]
files = {}
for folder, _, names in os.walk(out):
    for n in names:
        p = os.path.join(folder, n)
        files[os.path.relpath(p, out)] = hashlib.sha256(open(p, "rb").read()).hexdigest()
json.dump({"v": 1, "name": "capita-host", "version": os.environ["VERSION"], "number": int(os.environ["NUMBER"]),
           "commit": os.environ["COMMIT"], "arch": arch, "files": dict(sorted(files.items()))},
          open(os.path.join(out, "package.json"), "w"), indent=1)
PY
  tar c -C /tmp/pack --sort=name --owner=0 --group=0 --numeric-owner --mtime="@$SOURCE_DATE_EPOCH" --format=gnu "$name" | gzip -9n > "/dist/$name.tar.gz"
done
# The chain's own program: what an upgrade puts on the chain. Anybody can
# build it again and compare before a vote or a signature.
if [ "$NODE" = 1 ]; then
  wasm=() ; for a in $ARCHS; do wasm+=("/target/${triple[$a]}/release/wbuild/capita-runtime/capita_runtime.compact.compressed.wasm"); done
  [ "$(sha256sum "${wasm[@]}" | cut -c1-64 | sort -u | wc -l)" = 1 ] || { echo "the chain's program differs between processors" >&2; exit 1; }
  install -m 644 "${wasm[0]}" "/dist/capita-runtime-$VERSION.wasm"
fi
cd /dist && rm -f SHA256SUMS && sha256sum -- * > SHA256SUMS && cat SHA256SUMS
chown -R "$OWNER" /dist
