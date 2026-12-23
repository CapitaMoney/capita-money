# Capita Money – a whole GNU Taler system to try the door on
# SPDX-License-Identifier: AGPL-3.0-only
#
# Bank, exchange, merchant and wallet of the Taler project itself, from its
# own package archive, with test money that exists only in this container.
FROM debian:trixie-slim
ENV DEBIAN_FRONTEND=noninteractive
RUN apt-get update -q && apt-get install -yq --no-install-recommends ca-certificates curl jq procps postgresql >/dev/null \
 && curl -fsSL -o /etc/apt/keyrings/taler-systems.gpg https://taler.net/taler-systems.gpg \
 && echo 'deb [signed-by=/etc/apt/keyrings/taler-systems.gpg] https://deb.taler.net/apt/debian/ trixie main' > /etc/apt/sources.list.d/taler.list \
 && printf '#!/bin/sh\nexit 101\n' > /usr/sbin/policy-rc.d && chmod +x /usr/sbin/policy-rc.d \
 && apt-get update -q && apt-get install -yq --no-install-recommends \
      taler-exchange taler-exchange-offline taler-merchant taler-wallet-cli taler-harness libtalerexchange-dev >/dev/null \
 && rm -rf /var/lib/apt/lists/*
