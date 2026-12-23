#!/usr/bin/env bash
# SPDX-License-Identifier: AGPL-3.0-only
# The weights of a pallet, measured by its benchmarks (frame-benchmarking):
# runs `capita-node benchmark pallet` and writes the pallet's weights.rs.
#
#   scripts/benchmark-pallet.sh [--host HOST] [PALLET] [WEIGHTS]
#
#   PALLET   default pallet_capita_ballot
#   WEIGHTS  default pallets/ballot/src/weights.rs
#   --host   measure on HOST over ssh (the reference machine, ADR 0035: the
#            mini server `capita-mini`): the node and the template go to
#            ~/capita-bench there, the benchmark runs there at low priority
#            in its own folder (no port, no service touched), the weights
#            come back.
#
# The node: target/release/capita-node built with
#   SKIP_FRAME_STORAGE_ACCESS_TEST_RUNTIME_WASM_BUILD=1 \
#     cargo build --release -p capita-node --features runtime-benchmarks
# (or NODE=path). The variable skips the WebAssembly of a test runtime that
# only `benchmark storage` uses (not wired here); its build fails outside
# the polkadot-sdk workspace. STEPS and REPEAT: 50 and 20 unless set.
# EXTRINSIC: one call only (all unless set).
set -euo pipefail
cd "$(dirname "$0")/.."
host=""
if [ "${1:-}" = "--host" ]; then host="$2"; shift 2; fi
pallet="${1:-pallet_capita_ballot}"
out="${2:-pallets/ballot/src/weights.rs}"
node="${NODE:-target/release/capita-node}"
steps="${STEPS:-50}"
repeat="${REPEAT:-20}"
calls="${EXTRINSIC:-*}"
[ -x "$node" ] || { echo "no node at $node: see the head of $0 for how to build it" >&2; exit 1; }
args=(benchmark pallet --chain dev --pallet "$pallet" --extrinsic "$calls"
  --steps "$steps" --repeat "$repeat" --wasm-execution compiled
  --template frame-weight-template.hbs --header weights-header.txt --output weights.rs)

if [ -z "$host" ]; then
  work=$(mktemp -d)
  trap 'rm -rf "$work"' EXIT
  cp scripts/frame-weight-template.hbs scripts/weights-header.txt "$work/"
  ln -s "$(realpath "$node")" "$work/capita-node"
  # run from the folder: the file names the command as given, no paths
  (cd "$work" && nice -n 10 ./capita-node "${args[@]}" --base-path ./base)
  cp "$work/weights.rs" "$out"
else
  ssh "$host" 'mkdir -p capita-bench && rm -rf capita-bench/base capita-bench/weights.rs'
  scp -q "$node" scripts/frame-weight-template.hbs scripts/weights-header.txt "$host:capita-bench/"
  quoted=$(printf '%q ' "${args[@]}")
  ssh "$host" "cd capita-bench && nice -n 10 ./capita-node $quoted --base-path ./base"
  scp -q "$host:capita-bench/weights.rs" "$out"
fi
echo "weights of $pallet in $out"
