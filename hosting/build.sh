#!/usr/bin/env bash
# SPDX-License-Identifier: AGPL-3.0-only
# Builds the hosting packages (ADR 0100), the same bytes for everybody:
#
#   hosting/build.sh                     all services, all three processors
#   hosting/build.sh --arch arm64        one processor (x86-64, arm64, riscv64)
#   hosting/build.sh --without-node      leave out the chain node (the longest part)
#   hosting/build.sh --working-tree      what lies here, instead of the last commit (to try things)
#   hosting/build.sh --fresh             nothing kept from earlier builds, for comparing hashes in earnest
#
# Needs git and docker, nothing else. Result: hosting/dist/<version>/ with one
# package per processor and SHA256SUMS. JOBS and MEMORY limit the container.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd); repo=$(cd "$here/.." && pwd)
archs=() node=1 tree=HEAD fresh=0
while [ $# -gt 0 ]; do case "$1" in
  --arch) archs+=("$2"); shift 2 ;;
  --without-node) node=0; shift ;;
  --working-tree) tree=work; shift ;;
  --fresh) fresh=1; shift ;;
  *) sed -n '3,13p' "$0"; exit 2 ;;
esac; done
[ ${#archs[@]} -gt 0 ] || archs=(x86-64 arm64 riscv64)
for a in "${archs[@]}"; do case "$a" in x86-64|arm64|riscv64) ;; *) echo "unknown processor: $a" >&2; exit 2 ;; esac; done

commit=$(git -C "$repo" rev-parse HEAD)
epoch=$(git -C "$repo" show -s --format=%ct HEAD)
number=$(git -C "$repo" rev-list --count HEAD)
version=$(sed -n '/^\[workspace.package\]/,/^\[/s/^version = "\(.*\)"/\1/p' "$repo/Cargo.toml")-$number
[ "$tree" = HEAD ] || version=$version-tried
dist=${DIST:-$here/dist}/$version
mkdir -p "$dist"

docker build -q -t capita-build "$here" >/dev/null
src=$(mktemp -d); trap 'rm -rf "$src"' EXIT
if [ "$tree" = HEAD ]; then git -C "$repo" archive HEAD | tar x -C "$src"
else git -C "$repo" ls-files -co --exclude-standard -z | (cd "$repo" && tar c --null -T - --ignore-failed-read 2>/dev/null) | tar x -C "$src"; fi
# Kept between builds: what other projects wrote. Our own sources count as new
# each time – cargo goes by the time of a file, and an older commit built after
# a newer one would otherwise pass as built. (No time gets into the packages.)
find "$src" -exec touch -h {} +
volume=${VOLUME:-capita-build}
if [ "$fresh" = 1 ]; then
  volume=capita-build-$$; trap 'rm -rf "$src"; docker volume rm -f "$volume-target" "$volume-registry" "$volume-git" >/dev/null' EXIT
fi

docker run --rm --init \
  --cpus "${JOBS:-6}" --memory "${MEMORY:-9g}" \
  -v "$src:/given:ro" -v "$dist:/dist" \
  -v "$volume-target:/target" -v "$volume-registry:/opt/cargo/registry" -v "$volume-git:/opt/cargo/git" \
  -e CARGO_BUILD_JOBS="${JOBS:-6}" -e CARGO_TARGET_DIR=/target -e SOURCE_DATE_EPOCH="$epoch" \
  -e SUBSTRATE_CLI_GIT_COMMIT_HASH="${commit:0:11}" \
  -e VERSION="$version" -e COMMIT="$commit" -e NUMBER="$number" -e ARCHS="${archs[*]}" -e NODE="$node" -e OWNER="$(id -u):$(id -g)" \
  capita-build bash /given/hosting/build-inside.sh
echo "built: $dist"
