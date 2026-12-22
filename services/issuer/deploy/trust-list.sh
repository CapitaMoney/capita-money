#!/bin/sh
# Capita Money - the monthly renewal of the countries' signing certificates
# SPDX-License-Identifier: AGPL-3.0-only
#
#   trust-list.sh <capita-issuer> <configuration file>
#
# Fetches the ICAO master list the German BSI publishes, over TLS, and lets
# the identity service put it in place (ADR 0051): only if it is readable and
# not suddenly much shorter than the one in use. On any problem the list in
# use stays and the script ends with an error, which the timer reports.
# Restart the service afterwards (the unit beside this file does).
set -eu
[ $# -eq 2 ] || { echo "usage: $0 <capita-issuer> <configuration file>" >&2; exit 2; }
url="${CAPITA_MASTER_LIST_URL:-https://www.bsi.bund.de/SharedDocs/Downloads/DE/BSI/ElekAusweise/CSCA/GermanMasterList.zip?__blob=publicationFile}"
dir="$(mktemp -d)"
trap 'rm -rf "$dir"' EXIT
curl --fail --silent --show-error --location --proto '=https' --proto-redir '=https' \
  --max-time 120 --max-filesize 20000000 --output "$dir/list.zip" "$url"
# The archive holds one master list; its name carries the date.
name="$(unzip -Z1 "$dir/list.zip" | grep -i '\.ml$' | head -n 1)"
[ -n "$name" ] || { echo "no master list (.ml) in the archive" >&2; exit 1; }
unzip -p "$dir/list.zip" "$name" > "$dir/list.ml"
"$1" "$2" trust-list "$dir/list.ml"
