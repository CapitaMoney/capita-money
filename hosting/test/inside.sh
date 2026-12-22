#!/usr/bin/env bash
# SPDX-License-Identifier: AGPL-3.0-only
# Runs in the container of run.sh: what a member does, from the first day on.
set -euo pipefail
say() { printf '\n== %s\n' "$*"; }
no() { echo "FAILED: $*"; exit 1; }
well() { for _ in $(seq 40); do capita-host check >/tmp/check && return 0; sleep 2; done; cat /tmp/check; return 1; }
cd /tmp && mkdir a && tar xzf /given/package.tar.gz -C a && cd a/capita-host-*/
version=$(jq -r .version package.json)

say "install (trial chain)"
all="node mailbox issuer door works keyshare"
./capita-host install $all --trial-chain --relay https://relay.example.org --url https://holder.example.org
well || no "not well after the installation"
sudo_free=$(ps -o user= -C capita-node,capita-chat-mailb,capita-issuer,capita-door,capita-works,capita-keyshare | sort -u); echo "$sudo_free"
[ "$(echo "$sudo_free" | wc -l)" = 6 ] || no "six services, six users"
echo "$sudo_free" | grep -q root && no "a service runs as root"
cat /tmp/check

say "each service sees only its own"
pid=$(systemctl show -p MainPID --value capita-door)
[ "$(ls /proc/$pid/root/etc/capita)" = door ] || no "the door sees other settings"
[ "$(ls /proc/$pid/root/var/lib/capita)" = door ] || no "the door sees other data"

say "nothing listens to the outside but the ports for direct paths"
grep -h -v local_address /proc/net/tcp /proc/net/tcp6 | awk '$4 == "0A" {print $2}' | grep -Ev '7F:|^0{24}01000000:' && no "open to the outside" || true

say "how tight the units are"
for s in $all; do
  score=$(systemd-analyze security --no-pager capita-$s | tail -1); echo "$s: $score"
  systemd-analyze security --no-pager --threshold=25 capita-$s >/dev/null || no "$s is too open"
done

say "the chain makes blocks"
rpc() { curl -s -H 'Content-Type: application/json' -d "{\"id\":1,\"jsonrpc\":\"2.0\",\"method\":\"$1\",\"params\":$2}" http://127.0.0.1:${3:-9944}; }
for _ in $(seq 20); do n=$(rpc chain_getHeader '[]' | jq -r .result.number); [ "$n" != 0x0 ] && break; sleep 3; done
[ "$n" != 0x0 ] || no "no blocks"
rpc author_rotateKeysWithOwner '["0x90b5ab205c6974c9ea841be688864633dc9ca8a357843eeacf2314649965fe22"]' | jq -e .error >/dev/null || no "9944 gives keys"
rpc author_rotateKeysWithOwner '["0x90b5ab205c6974c9ea841be688864633dc9ca8a357843eeacf2314649965fe22"]' 9945 | jq -e .result.keys >/dev/null || no "9945 gives no keys"

say "installing again changes nothing"
sum() { find /etc/capita -type f -exec sha256sum {} + | sort | sha256sum; }
before=$(sum); ./capita-host install $all --trial-chain --relay https://other.example.org >/dev/null; [ "$before" = "$(sum)" ] || no "settings changed"

say "backup"
echo '{"kept":true}' > /var/lib/capita/door/mark; chown capita-door: /var/lib/capita/door/mark
printf 'a passphrase of my own\n' > /tmp/pass
capita-host backup /tmp/b.age --passphrase-file /tmp/pass
well || no "not well after the backup"

say "an update that does not run goes back by itself"
make() { # $1 = number, $2 = broken?
  rm -rf /tmp/new; mkdir /tmp/new; cp -r /tmp/a/capita-host-* /tmp/new/; cd /tmp/new; mv capita-host-* "capita-host-t$1"; cd "capita-host-t$1"
  if [ "$2" = yes ]; then printf '#!/bin/sh\nexit 1\n' > bin/capita-door; else printf '\n' >> rules/dev-fast.toml; fi
  jq --arg v "t$1" --argjson n "$((900000 + $1))" --arg d "$(sha256sum bin/capita-door | cut -c1-64)" --arg r "$(sha256sum rules/dev-fast.toml | cut -c1-64)" \
    '.version=$v | .number=$n | .files["bin/capita-door"]=$d | .files["rules/dev-fast.toml"]=$r' package.json > p && mv p package.json
  cd /tmp/new && tar czf "/tmp/t$1.tar.gz" "capita-host-t$1"
}
make 1 yes; cd /tmp
capita-host update /tmp/t1.tar.gz --sha256 "$(sha256sum /tmp/t1.tar.gz | cut -c1-64)" && no "a broken version stayed"
[ "$(readlink /opt/capita/now)" = "versions/$version" ] || no "not back"
well || no "not well after going back"

say "an update that runs, and back"
make 2 no; cd /tmp
capita-host update /tmp/t2.tar.gz --sha256 0000 && no "wrong hash taken"
capita-host update /tmp/t2.tar.gz --sha256 "$(sha256sum /tmp/t2.tar.gz | cut -c1-64)"
[ "$(readlink /opt/capita/now)" = versions/t2 ] || no "not updated"
capita-host back; well || no "not well after back"
[ "$(readlink /opt/capita/now)" = "versions/$version" ] || no "back did not turn"

say "changed programs are noticed"
cp -a /opt/capita/now/bin/capita-works /tmp/w; echo >> /opt/capita/now/bin/capita-works
capita-host check >/tmp/check && no "a changed program was not noticed"; grep "capita-works" /tmp/check; cp -a /tmp/w /opt/capita/now/bin/capita-works

say "restore"
rm /var/lib/capita/door/mark
printf 'wrong\n' | capita-host restore /tmp/b.age && no "a wrong passphrase opened it"
capita-host restore /tmp/b.age --passphrase-file /tmp/pass
[ -e /var/lib/capita/door/mark ] || no "not brought back"
well || no "not well after the restore"

say "remove"
capita-host remove $all; systemctl list-units --all 'capita-*' --no-legend | grep -q . && no "units left"
[ -d /var/lib/capita/door ] && [ ! -e /opt/capita ] || no "data gone or programs left"
echo; echo "ALL WELL"
