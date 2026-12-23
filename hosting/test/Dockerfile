# SPDX-License-Identifier: AGPL-3.0-only
# A small computer with systemd, to try the hosting kit on (hosting/test/run.sh).
FROM debian:trixie-slim
RUN apt-get update && apt-get install -y --no-install-recommends systemd dbus curl ca-certificates jq age procps && rm -rf /var/lib/apt/lists/* \
 && systemctl mask systemd-udevd systemd-modules-load systemd-sysctl systemd-binfmt.service systemd-logind getty.target console-getty.service sys-kernel-debug.mount dev-hugepages.mount
STOPSIGNAL SIGRTMIN+3
CMD ["/lib/systemd/systemd"]
