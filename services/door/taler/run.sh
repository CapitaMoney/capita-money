#!/usr/bin/env bash
# Capita Money – the euro door against a real GNU Taler system
# SPDX-License-Identifier: AGPL-3.0-only
#
#   services/door/taler/run.sh [capita-door]
#
# Starts bank, exchange, merchant and wallet of the Taler project in a
# container without a way in, lets the door open orders there and a wallet
# pay them. Test money only (TESTKUDOS); nothing speaks to a real bank or to
# the demo system. The container and all in it are gone afterwards. Needs
# docker; the door is built here if none is given.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd); repo=$(cd "$here/../../.." && pwd)
door=${1:-}
if [ -z "$door" ]; then
  (cd "$repo" && cargo build --release -p capita-door-service)
  door=${CARGO_TARGET_DIR:-$repo/target}/release/capita-door
fi
docker build -q -t capita-taler "$here" >/dev/null
docker run --rm --network none \
  -v "$(realpath "$door"):/door/capita-door:ro" -v "$repo/rules:/door/rules:ro" \
  -v "$here/inside.sh:/door/inside.sh:ro" capita-taler bash /door/inside.sh
