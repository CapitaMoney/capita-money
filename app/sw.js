// SPDX-License-Identifier: AGPL-3.0-only
// Offline shell: the app opens without network. Change VERSION with every release.
const VERSION = "capita-proto-9";
const FILES = ["./", "index.html", "app.css", "app.js",
  // the core (ADR 0034 point 5)
  "core/index.js", "core/device.js", "core/store.js", "core/bus.js", "core/loader.js", "core/ui.js", "core/scan.js",
  "chain/keys.js", "chain/blake2b.js", "chain/calls.js", "chain/xxhash.js", "chain/light.js",
  "native/chip.js", "native/film.js", "native/phone.js", "native/verify.js",
  // the face check on the phone (ADR 0038); its module (11 MB) loads when a check is made
  "native/ondevice.js", "native/face-worker.js",
  // the features (features/list.js)
  "features/list.js", "features/wallet/index.js", "features/wallet/logic.js", "features/wallet/money.js",
  "features/verify/index.js", "features/devices/index.js", "features/helper/index.js", "features/network/index.js",
  // the voting feature; its module and key (1.7 MB) load when a vote is made
  "features/voting/index.js", "features/voting/chain.js", "features/voting/wasm.js",
  "features/voting/rules.js", "features/voting/voting.css", "features/voting/trustee.js",
  "vendor/qrcode.mjs", "vendor/jsQR.js", "manifest.webmanifest",
  "icons/icon.svg", "icons/icon-192.png", "fonts/chakra-petch-latin-500-normal.woff2", "fonts/chakra-petch-latin-600-normal.woff2",
  "fonts/ibm-plex-sans-latin-400-normal.woff2", "fonts/ibm-plex-sans-latin-500-normal.woff2"];
self.addEventListener("install", (e) => e.waitUntil(caches.open(VERSION).then((c) => c.addAll(FILES)).then(() => self.skipWaiting())));
self.addEventListener("activate", (e) => e.waitUntil(
  // The face models the app fetched (native/ondevice.js) stay: they are checked by hash.
  caches.keys().then((ks) => Promise.all(ks.filter((k) => k !== VERSION && k !== "capita-face-models").map((k) => caches.delete(k))))
    .then(() => self.clients.claim())));
self.addEventListener("fetch", (e) => {
  if (e.request.method !== "GET") return;
  e.respondWith(caches.match(e.request).then((hit) => hit || fetch(e.request)));
});
