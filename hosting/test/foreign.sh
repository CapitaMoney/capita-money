#!/usr/bin/env bash
# SPDX-License-Identifier: AGPL-3.0-only
# The programs of a package for another processor, run in emulation (QEMU, in
# a container; nothing is set up on this computer):
#   hosting/test/foreign.sh <package.tar.gz>
set -euo pipefail
package=$(realpath "$1"); [ -f "$package" ] || { echo "no package: $1" >&2; exit 2; }
case "$package" in
  *-arm64.tar.gz) q=aarch64 t=aarch64-linux-gnu ;;
  *-riscv64.tar.gz) q=riscv64 t=riscv64-linux-gnu ;;
  *) echo "a package for arm64 or riscv64, please"; exit 2 ;;
esac
docker build -q -t capita-qemu - >/dev/null <<'D'
FROM debian:trixie-slim
RUN apt-get update && apt-get install -y --no-install-recommends qemu-user curl jq procps ca-certificates \
      libc6-arm64-cross libstdc++6-arm64-cross libc6-riscv64-cross libstdc++6-riscv64-cross && rm -rf /var/lib/apt/lists/*
D
docker run --rm -i -v "$package:/p.tar.gz:ro" -e Q=qemu-$q -e QEMU_LD_PREFIX=/usr/$t capita-qemu bash -s <<'S'
set -euo pipefail
no() { echo "FAILED: $*"; tail -n 15 /tmp/*.log 2>/dev/null; exit 1; }
cd /tmp && tar xzf /p.tar.gz && cd capita-host-*/
"$Q" ./capita-host services | head -2
"$Q" bin/capita-node export-chain-spec --chain dev --raw > /tmp/chain.json 2>/tmp/spec.log || no "the node gives no chain"
# `--root /`: the files as on a real computer, but systemd is not asked.
"$Q" ./capita-host --root / install node mailbox issuer door works keyshare --chain /tmp/chain.json \
  --relay https://relay.example.org --url https://h.example.org >/dev/null
printf "%064d" 7 >/tmp/key; genesis=
start() { (exec "$Q" /opt/capita/now/bin/"$@") >/tmp/"$1".log 2>&1 & }
start capita-node --chain /tmp/chain.json --alice --force-authoring --tmp --node-key-file /tmp/key --no-telemetry --no-prometheus --no-mdns
rpc() { curl -s -m 20 -H 'Content-Type: application/json' -d "{\"id\":1,\"jsonrpc\":\"2.0\",\"method\":\"$1\",\"params\":$2}" http://127.0.0.1:9944; }
for _ in $(seq 100); do
  n=$(rpc chain_getHeader '[]' | jq -r '.result.number // "0x0"' 2>/dev/null || echo 0x0)
  [ "${n:-0x0}" != 0x0 ] && break; pgrep -f bin/capita-node >/dev/null || no "the node stopped"; sleep 3
done
[ "${n:-0x0}" != 0x0 ] || no "the node makes no blocks"
echo "node: block $n"
genesis=$(rpc chain_getBlockHash '[0]' | jq -r .result)
printf '22%.0s' $(seq 32) > /etc/capita/issuer/secrets/person.hex; echo "Bearer x" > /etc/capita/door/secrets/merchant-authorization.txt
chmod 600 /etc/capita/*/secrets/*
for f in /etc/capita/*/*.toml; do
  sed -i -e "/^audience/s/FILL-IN/$genesis/; /^person_key/s#FILL-IN#/etc/capita/issuer/secrets/person.hex#; s/^test = false/test = true/; s/FILL-IN/0/" "$f"
done
start capita-issuer /etc/capita/issuer/issuer.toml
start capita-door /etc/capita/door/door.toml
start capita-works /etc/capita/works/works.toml
start capita-keyshare serve /etc/capita/keyshare/keyshare.toml
start capita-chat-mailbox /etc/capita/mailbox/mailbox.toml
for s in issuer:8787 door:8790 works:8795 keyshare:9101; do
  for _ in $(seq 30); do curl -sf -m 5 "http://127.0.0.1:${s#*:}/v1/info" >/tmp/info && break; sleep 1; done
  [ -s /tmp/info ] || no "${s%:*} does not answer"; echo "${s%:*}: answers"; : > /tmp/info
done
for _ in $(seq 30); do [ -s /var/lib/capita/mailbox/data/hop.toml ] && break; sleep 1; done
[ -s /var/lib/capita/mailbox/data/hop.toml ] || no "the mailbox does not run"; echo "mailbox: runs"
printf 'http = "127.0.0.1:3340"\npublic_urls = ["http://127.0.0.1:3340"]\n' > /tmp/relay.toml
start capita-chat-relay /tmp/relay.toml
for _ in $(seq 30); do curl -s -m 5 -o /dev/null -w '%{http_code}' http://127.0.0.1:3340/generate_204 | grep -q 204 && ok=1 && break; sleep 1; done
[ "${ok:-}" = 1 ] || no "the relay does not answer"; echo "relay: answers"
pkill -f qemu- || true
echo; echo "ALL WELL"
S
