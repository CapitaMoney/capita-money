#!/usr/bin/env bash
# SPDX-License-Identifier: AGPL-3.0-only
# The hosting kit on a real systemd, in a container that is thrown away:
#   hosting/test/run.sh <package.tar.gz>        a package for this processor
# A systemd in a container needs rights that come close to those of root on
# this computer: only for packages built here, or on a computer that is
# thrown away afterwards too (CI).
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
package=$(realpath "$1"); [ -f "$package" ] || { echo "no package: $1" >&2; exit 2; }
docker build -q -t capita-host-test "$here" >/dev/null
box=$(docker run -d --rm --cgroupns=private --tmpfs /run --tmpfs /tmp:exec \
  --cap-add SYS_ADMIN --cap-add SYS_PTRACE --security-opt writable-cgroups=true --security-opt seccomp=unconfined --security-opt apparmor=unconfined \
  -v "$package:/given/package.tar.gz:ro" -v "$here/inside.sh:/given/inside.sh:ro" capita-host-test)
trap 'docker rm -f "$box" >/dev/null 2>&1' EXIT
for _ in $(seq 30); do docker exec "$box" systemctl is-system-running 2>/dev/null | grep -Eq 'running|degraded' && break; sleep 1; done
docker exec "$box" bash /given/inside.sh || { docker exec "$box" journalctl --no-pager -n 80 -u 'capita-*'; exit 1; }
