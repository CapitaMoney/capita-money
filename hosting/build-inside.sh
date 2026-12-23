#!/usr/bin/env bash
# SPDX-License-Identifier: AGPL-3.0-only
# The part of build.sh that runs in the container. Not for calling by hand.
set -euo pipefail
# Always the same place, so that no path of a builder's computer gets in.
cp -a /given/. /src/ && cd /src
declare -A triple=([x86-64]=x86_64-unknown-linux-gnu [arm64]=aarch64-unknown-linux-gnu [riscv64]=riscv64gc-unknown-linux-gnu)
declare -A strip=([x86-64]=x86_64-linux-gnu-strip [arm64]=aarch64-linux-gnu-strip [riscv64]=riscv64-linux-gnu-strip)
targets=(); for a in $ARCHS; do targets+=(--target "${triple[$a]}"); done

# One library of the node, parity-db, refuses to be compiled for RISC-V. It is
# one line; the code after it is the plain one ARM uses, and the node keeps
# its data in RocksDB, not in this one. The line goes, for all processors
# alike. hosting/test/foreign.sh runs the node that comes out.
cargo fetch --locked --quiet
for f in "$CARGO_HOME"/registry/src/*/parity-db-0.4.13/src/lib.rs; do
  sed -i '/^compile_error!("parity-db only supports x86_64/d; /^#\[cfg(not(any(target_arch = "x86_64"/d' "$f"
  ! grep -q 'only supports x86_64' "$f" || { echo "parity-db: the line is still there" >&2; exit 1; }
done

# The chain's program is built by a build of its own; without this it would not
# find the versions of Cargo.lock and take the newest of the day.
export WASM_BUILD_WORKSPACE_HINT=/src

# Some libraries write the time of the build into the program. Always the same
# one: what is kept from an earlier build has that of an older commit in it.
stamp=$SOURCE_DATE_EPOCH; export SOURCE_DATE_EPOCH=1767225600

services=(capita-host capita-holder capita-chat-relay capita-chat-mailbox capita-door capita-issuer capita-keyshare capita-works)
cargo build --release --locked "${targets[@]}" -p capita-host -p capita-holder -p capita-chat-relay -p capita-chat-mailbox \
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
    # The linker's own number of a program is made from parts that are cut off
    # here, and differs when only those do.
    "${strip[$a]}" --strip-all --remove-section=.note.gnu.build-id "$out/bin/$s"
  done
  mv "$out/bin/capita-host" "$out/bin/capita-holder" "$out/"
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
  tar c -C /tmp/pack --sort=name --owner=0 --group=0 --numeric-owner --mtime="@$stamp" --format=gnu "$name" | gzip -9n > "/dist/$name.tar.gz"
done
# The chain's own program: what an upgrade puts on the chain. Anybody can
# build it again and compare before a vote or a signature.
if [ "$NODE" = 1 ]; then
  wasm=() ; for a in $ARCHS; do wasm+=("/target/${triple[$a]}/release/wbuild/capita-runtime/capita_runtime.compact.compressed.wasm"); done
  [ "$(sha256sum "${wasm[@]}" | cut -c1-64 | sort -u | wc -l)" = 1 ] || { echo "the chain's program differs between processors" >&2; exit 1; }
  install -m 644 "${wasm[0]}" "/dist/capita-runtime-$VERSION.wasm"
fi
cd /dist && rm -f SHA256SUMS capita-release.json && sha256sum -- * > SHA256SUMS && cat SHA256SUMS
# The same as a list for several people to sign (ADR 0102): capita-holder sign.
python3 -I - > capita-release.json <<'PY'
import json, os
files = dict(reversed(l.split()) for l in open("SHA256SUMS"))
text = json.dumps({"v": 1, "version": os.environ["VERSION"], "number": int(os.environ["NUMBER"]),
                   "commit": os.environ["COMMIT"], "files": dict(sorted(files.items()))}, separators=(",", ":"))
print(json.dumps({"list": text, "signatures": []}, indent=1))
PY
chown -R "$OWNER" /dist
