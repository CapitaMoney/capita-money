#!/usr/bin/env bash
# SPDX-License-Identifier: AGPL-3.0-only
# A small network on this computer (ADR 0082): writers Alice and Bob and
# some more nodes, people at work on it, and – with a second runtime – an
# upgrade in the middle.
#
#   tools/network/rehearsal.sh <capita-node> <more nodes> <people> <payments each> [<new.wasm>]
#
# Everything listens on 127.0.0.1 only and lies in a folder that is deleted
# at the end. Needs `cargo run -p capita-runtime --example upgrade` built
# (UPGRADE=path) for the upgrade.
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
node="$(realpath "$1")"; more="$2"; people="$3"; payments="$4"; wasm="${5:-}"
if curl -s -o /dev/null http://127.0.0.1:32000; then echo "a network runs already (port 32000)"; exit 1; fi
work="$(mktemp -d)"; pids=()
finish() { kill "${pids[@]}" 2>/dev/null || true; wait 2>/dev/null || true; mkdir -p "${LOGS:-$work/logs}"; cp "$work"/*.log "${LOGS:-$work/logs}/" 2>/dev/null || true; rm -rf "$work"; }
trap finish EXIT
rpc() { curl -s -H 'Content-Type: application/json' -d "{\"id\":1,\"jsonrpc\":\"2.0\",\"method\":\"$2\",\"params\":$3}" "http://127.0.0.1:$1"; }
say() { python3 -c 'import json,sys; v=json.load(sys.stdin)["result"]
for k in sys.argv[1:]: v=v[k]
print(v)' "$@"; }
height() { python3 -c 'import sys; print(int(sys.argv[1],16))' "$(rpc "$1" chain_getHeader "[\"$(rpc "$1" "$2" '[]' | say)\"]" | say number)"; }
start() { # name, port, further arguments
  local name="$1" port="$2"; shift 2
  "$node" --chain "$work/spec.json" --base-path "$work/$name" --name "$name" --rpc-port $((port + 1000)) \
    --listen-addr "/ip4/127.0.0.1/tcp/$port" --no-telemetry --no-prometheus --no-mdns --allow-private-ip \
    --rpc-max-connections 5000 "$@" > "$work/$name.log" 2>&1 &
  pids+=($!)
}
for chain in local dev; do "$node" build-spec --chain "$chain" --raw > "$work/$chain.json" 2> /dev/null; done
node "$here/spec.mjs" "$work/local.json" "$work/dev.json" "${NEW_KEYS_PER_BLOCK:-200}" "$work/spec.json"
start alice 31000 --alice --validator --node-key "$(printf '%064d' 1)"
for _ in $(seq 60); do peer="$(rpc 32000 system_localPeerId '[]' | say 2>/dev/null || true)"; [ -n "$peer" ] && break; sleep 1; done
[ -n "$peer" ] || { echo "the first node does not run:"; tail -5 "$work/alice.log"; exit 1; }
boot="/ip4/127.0.0.1/tcp/31000/p2p/$peer"
start bob 31001 --bob --validator --bootnodes "$boot" --node-key "$(printf '%064d' 2)"
urls=(http://127.0.0.1:32000 http://127.0.0.1:32001)
for i in $(seq 2 $((more + 1))); do
  start "node$i" $((31000 + i)) --bootnodes "$boot"; urls+=("http://127.0.0.1:$((32000 + i))")
done
for _ in $(seq 60); do [ "$(height 32000 chain_getFinalizedHead 2>/dev/null || echo 0)" -gt 0 ] && break; sleep 2; done
[ "$(height 32000 chain_getFinalizedHead)" -gt 0 ] || { echo "nothing is finalised:"; tail -3 "$work"/*.log; exit 1; }
echo "finalised: $(height 32000 chain_getFinalizedHead); runtime $(rpc 32000 state_getRuntimeVersion '[]' | say specVersion)"
node "$here/load.mjs" "$people" "$payments" "${urls[@]}" || echo "some were refused"
if [ -n "$wasm" ]; then
  genesis="$(rpc 32000 chain_getBlockHash '[0]' | say)"
  spec="$(rpc 32000 state_getRuntimeVersion '[]' | say specVersion)"
  tx="$(rpc 32000 state_getRuntimeVersion '[]' | say transactionVersion)"
  "${UPGRADE:?path of the built example upgrade}" "$wasm" "$genesis" "$spec" "$tx" "$(rpc 32000 system_accountNextIndex '["5GrwvaEF5zXb26Fz9rcQpDWS57CtERHpNehXCPcNoHGKutQY"]' | say)" \
    | python3 -c 'import json,sys; print(json.dumps({"id":1,"jsonrpc":"2.0","method":"author_submitExtrinsic","params":[sys.stdin.read().strip()]}))' > "$work/upgrade.json"
  answer="$(curl -s -H 'Content-Type: application/json' -d @"$work/upgrade.json" http://127.0.0.1:32000)"
  echo "update sent: ${answer:0:200}"
  case "$answer" in *'"error"'*) exit 1 ;; esac
  for _ in $(seq 60); do now="$(rpc 32000 state_getRuntimeVersion '[]' | say specVersion)"; [ "$now" != "$spec" ] && break; sleep 2; done
  echo "runtime: $spec -> $now"; [ "$now" != "$spec" ]
  sleep 8 # until every node has that block: what is signed for the old version is refused
  node "$here/load.mjs" "$people" "$payments" "${urls[@]}" || echo "some were refused"
fi
sleep 12
for i in "${!urls[@]}"; do echo "node $i: best $(height $((32000 + i)) chain_getBlockHash 2>/dev/null || true) finalised $(height $((32000 + i)) chain_getFinalizedHead)"; done
grep -h "Prepared block" "$work"/{alice,bob}.log | sed -E 's/.*at ([0-9]+) \(([0-9]+) ms\).*/\2 \1/' | sort -rn | head -5 | sed 's/^/longest to build (ms, block): /'
grep -hiE "panick|error|essential task|equivoc" "$work"/*.log | cut -c1-200 | sort | uniq -c | sort -rn | head
