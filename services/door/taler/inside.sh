#!/usr/bin/env bash
# SPDX-License-Identifier: AGPL-3.0-only
# Runs in the container of run.sh.
set -euo pipefail
say() { printf '\n== %s\n' "$*"; }
no() { echo "FAILED: $*"; tail -n 20 /tmp/door.log /tmp/taler.log 2>/dev/null | cut -c1-300; exit 1; }
is() { [ "$2" = "$3" ] || no "$1: '$2', expected '$3'"; }

say "a Taler system starts"
service postgresql start >/dev/null
su postgres -c "createuser -s root"; createdb root
export PGHOST=/var/run/postgresql
mkdir /tmp/w && cd /tmp/w
# It ends when somebody presses a key: nobody does.
(sleep 3600 | taler-harness advanced env-full >/tmp/taler.log 2>&1) &
for _ in $(seq 120); do grep -q '^setup done' /tmp/taler.log 2>/dev/null && break; sleep 1; done
grep -q '^setup done' /tmp/taler.log || no "Taler does not start"
shop=http://localhost:8083/instances/minst1/
curl -s ${shop}config | jq -c '{version, currency}'

say "a key for the door that can open orders and look at them, nothing else"
# "123": what Taler's own test system gives every shop.
key() { curl -s -u minst1:123 ${shop}private/token -d "{\"scope\":\"$1\",\"duration\":{\"d_us\":\"forever\"},\"description\":\"door\"}" | jq -r .access_token; }
token=$(key order-simple)
echo "Bearer $token" > /tmp/w/authorization.txt
code() { curl -s -o /dev/null -w '%{http_code}' -H "Authorization: Bearer $token" "$@"; }
is "orders may be read" "$(code ${shop}private/orders)" 200
[ "$(code ${shop}private/accounts)" != 200 ] || no "the key also shows the bank accounts"

say "two doors: one as the rules are, one that sells (trial only)"
sed -e '/^\[door\.open\]/,/^status/s/^value = .*/value = true/' -e '/^\[verification\.price_eur\]/,/^status/s/^value = .*/value = "1.00"/' \
  /door/rules/alpha.toml > /tmp/w/rules-trial.toml
printf '%064d' 5 > /tmp/w/seed.hex
door() { # $1 name, $2 port, $3 rules
  cat > "/tmp/w/$1.toml" <<T
listen = "127.0.0.1:$2"
rules = "$3"
store = "/tmp/w/$1.jsonl"
[host]
audience = "0x$(printf '7%.0s' $(seq 64))"
door = 0
[keys]
signing_seed_file = "/tmp/w/seed.hex"
[merchant]
base_url = "$shop"
authorization_file = "/tmp/w/authorization.txt"
currency = "TESTKUDOS"
T
  /door/capita-door "/tmp/w/$1.toml" >>/tmp/door.log 2>&1 &
  for _ in $(seq 20); do curl -sf "127.0.0.1:$2/v1/info" >/dev/null && return; sleep 0.5; done; no "door $1 does not start"
}
door rules 8790 /door/rules/alpha.toml
door trial 8791 /tmp/w/rules-trial.toml
post() { curl -s -H 'Content-Type: application/json' -d "$2" "127.0.0.1:$1"; }
order() { curl -s "127.0.0.1:$1/v1/orders/$2?wait=${3:-0}"; }

say "a wallet gets test money from the test bank"
wallet() { taler-wallet-cli --wallet-db=/tmp/w/wallet.sqlite3 "$@"; }
wait_tx() { wallet wait-tx "$1" --timeout=90s >/tmp/wallet.log 2>&1 || { tail -n 20 /tmp/wallet.log; no "the wallet does not finish: $1"; }; }
tx=$(wallet advanced api --expect-success withdrawTestBalance \
  '{"amount":"TESTKUDOS:40","corebankApiBaseUrl":"http://localhost:8082/","exchangeBaseUrl":"http://localhost:8081/"}' | jq -r .result.transactionId)
wait_tx "$tx"
money() { wallet balance | jq -r '.balances[0].available'; }
echo "in the wallet: $(money)"
pay() { wallet handle-uri --yes "$1" >/tmp/wallet.log 2>&1 || { tail -n 20 /tmp/wallet.log; no "the wallet does not pay"; }; }

say "as the rules are, nothing is for sale"
account=0x$(printf '05%.0s' $(seq 32))
is "Capita" "$(post 8790/v1/buy "{\"account\":\"$account\",\"euro\":\"5\"}" | jq -r .error)" closed
is "verifications, which are free" "$(post 8790/v1/tickets '{"count":3}' | jq -r .error)" request

say "three verification tickets"
opened=$(post 8791/v1/tickets '{"count":3}'); id=$(jq -r .order <<<"$opened"); uri=$(jq -r .pay <<<"$opened")
echo "$opened" | jq -c .
is "the price" "$(jq -r .amount <<<"$opened")" TESTKUDOS:3.00
is "before it is paid" "$(order 8791 "$id" | jq -r .state)" unpaid
order 8791 "$id" 25 > /tmp/w/waiting.json & waiting=$!
pay "$uri"
paid=$(order 8791 "$id" 25)
is "paid" "$(jq -r .state <<<"$paid")" paid
is "tickets" "$(jq '.tickets | length' <<<"$paid")" 3
is "asked again, the same tickets" "$(order 8791 "$id" | jq -c .tickets)" "$(jq -c .tickets <<<"$paid")"
wait $waiting; is "who waited is told at once" "$(jq -r .state /tmp/w/waiting.json)" paid

say "Capita, in the trial only"
opened=$(post 8791/v1/buy "{\"account\":\"$account\",\"euro\":\"5.50\"}"); id=$(jq -r .order <<<"$opened")
pay "$(jq -r .pay <<<"$opened")"
paid=$(order 8791 "$id" 25)
is "paid" "$(jq -r .state <<<"$paid")" paid
is "a voucher over" "$(jq -r .voucher.amount <<<"$paid")" 550
is "for" "$(jq -r .voucher.account <<<"$paid")" "$account"

say "no money back with this key, no order swapped for a cheaper one"
opened=$(post 8791/v1/tickets '{"count":1}'); id=$(jq -r .order <<<"$opened")
all=$(key all)
given=$(curl -s -o /dev/null -w '%{http_code}' -H "Authorization: Bearer $token" "${shop}private/orders/$id/refund" -d '{"refund":"TESTKUDOS:1","reason":"no"}')
[ "$given" != 200 ] || no "the door's key could give money back"
# Even the shop's owner cannot put a cheaper order under the same number.
again=$(curl -s -o /dev/null -w '%{http_code}' -H "Authorization: Bearer $all" "${shop}private/orders" \
  -d "{\"order\":{\"order_id\":\"$id\",\"amount\":\"TESTKUDOS:0.01\",\"summary\":\"cheap\"}}")
[ "$again" != 200 ] || no "an order can be replaced by a cheaper one"
is "still not paid" "$(order 8791 "$id" | jq -r .state)" unpaid

say "a shop that is away, and a door that was away"
pay "$(jq -r .pay <<<"$opened")"
pkill -f 'capita-door /tmp/w/trial.toml'; sleep 1
door trial 8791 /tmp/w/rules-trial.toml
paid=$(order 8791 "$id" 25)
is "paid while the door was off" "$(jq -r .state <<<"$paid")" paid
first=$(jq -c .tickets <<<"$paid")
pkill -f 'capita-door /tmp/w/trial.toml'; sleep 1; door trial 8791 /tmp/w/rules-trial.toml
is "the same ticket after a restart" "$(order 8791 "$id" | jq -c .tickets)" "$first"
echo "Bearer secret-token:wrong" > /tmp/w/authorization.txt
pkill -f 'capita-door /tmp/w/trial.toml'; sleep 1; door trial 8791 /tmp/w/rules-trial.toml
is "with a wrong key" "$(post 8791/v1/tickets '{"count":1}' | jq -r .error)" payment-service

echo; echo "left in the wallet: $(money)"; echo "ALL WELL"
