// SPDX-License-Identifier: AGPL-3.0-only
// Offline shell: the app opens without network. VERSION is stamped by
// scripts/build-www.mjs with the hash of every shipped file, so each change
// that ships makes a new cache and phones get it (no hand-kept number).
const VERSION = "capita-dev";
const FILES = ["./", "index.html", "app.js", "opening.js",
  // the core (ADR 0034 point 5)
  "core/index.js", "core/device.js", "core/store.js", "core/bus.js", "core/loader.js", "core/ui.js", "core/scan.js", "core/theme.js", "core/words.js", "core/lang.js", "core/content.js", "core/md.js",
  // the rooms, the news, the lock and the doors (ADR 0180)
  "core/rules.js", "core/rooms.js", "core/notes.js", "core/lock.js", "core/doors.js",
  "doors/list.js", "doors/oneness.json", "doors/merchants.json", "doors/birthday.json", "doors/research.json", "doors/revolution.json",
  // the language tables (ADR 0047): read at start when the phone speaks one
  "lang/de.json",
  "chain/keys.js", "chain/ed25519.js", "chain/blake2b.js", "chain/calls.js", "chain/xxhash.js", "chain/light.js", "chain/price.js", "chain/prices.json", "chain/market.js", "chain/deciders.js", "chain/peers.js",
  "native/chip.js", "native/card.js", "native/card-openpgp.js", "native/film.js", "native/phone.js", "native/verify.js", "native/desk.js", "native/net.js", "native/reminder.js",
  // the face check on the phone (ADR 0038); its module (11 MB) loads when a check is made
  "native/ondevice.js", "native/face-worker.js", "native/unlock.js",
  // the features (features/list.js)
  "features/list.js", "features/wallet/index.js", "features/wallet/logic.js", "features/wallet/money.js", "features/wallet/years.js",
  // from looking around to an account (ADR 0181)
  "features/join/index.js", "features/join/mail.js", "features/join/join.css",
  "features/kudos/index.js",
  // the market (ADR 0182); its module (a few MB) loads with the first look on a network, the picture model (8.5 MB, ADR 0187) with the first photo of a thing
  "features/market/bring.js", "features/market/move.js", "features/market/buy.js", "features/market/codes.js", "features/market/eyes.js", "features/market/lookup.js", "features/market/picture-worker.js", "features/market/quick.js", "features/market/things.js",
  "features/market/library.js", "features/market/own.js", "features/market/played.js", "features/market/player.js", "features/market/reader.js", "features/market/save.js", "features/market/shown.js",
  "features/market/drafts.js", "features/market/examples.js", "features/market/files.js", "features/market/goods-worker.js",
  "features/market/goods.js", "features/market/html.js", "features/market/index.js", "features/market/logic.js", "features/market/look.js",
  "features/market/market.js", "features/market/names.js", "features/market/packages.js", "features/market/photo.js", "features/market/play.js",
  "features/market/rules.js", "features/market/sell.js", "features/market/store.js", "features/market/tickets.js", "features/market/upload.js", "features/market/market.css",
  // the order of a shop (ADR 0091)
  "features/shop/index.js", "features/shop/order.js", "features/shop/rules.js",
  // reserved kudos (ADR 0048)
  "features/kudos/chain.js", "features/kudos/rules.js", "features/kudos/reserve.js", "features/kudos/kudos.css",
  "features/verify/index.js", "features/devices/index.js", "features/helper/index.js", "features/helper/cards.js", "features/helper/chain.js", "features/helper/rules.js", "features/network/index.js",
  "features/help/index.js", "features/help/help.css",
  // the voting feature; its module and key (1.7 MB) load when a vote is made
  "features/voting/index.js", "features/voting/chain.js", "features/voting/wasm.js",
  "features/voting/rules.js", "features/voting/voting.css", "features/voting/trustee.js", "features/voting/hint.js", "features/voting/gate.js", "features/voting/pin.js", "features/voting/petition.js", "features/voting/topics.js", "features/voting/ratings.js",
  // the funnel notice (ADR 0046)
  "features/funnel/index.js", "features/funnel/chain.js", "features/funnel/rules.js",
  // the guided tour and reporting (ADR 0184): all but their index loads late
  "features/tour/index.js", "features/tour/rules.js", "features/tour/stops.js", "features/tour/tour.js",
  "features/report/index.js", "features/report/rules.js", "features/report/report.js", "features/report/note.js",
  // who decides a quarrel (ADR 0196): all but its index loads late
  "features/cases/index.js", "features/cases/rules.js", "features/cases/cases.js", "features/cases/ledger.js", "features/cases/names.js", "features/cases/demo.js",
  "features/statistics/index.js", "features/statistics/chain.js", "features/statistics/logic.js", "features/statistics/page.js", "features/statistics/rules.js",
  // the chat (ADR 0070); its module (a few MB) loads when somebody chats
  "features/chat/index.js", "features/chat/phone.js", "features/chat/texts.js", "features/chat/call.js", "features/chat/store.js", "features/chat/rules.js", "features/chat/chat.css",
  "vendor/qrcode.mjs", "vendor/jsQR.js", "manifest.webmanifest",
  "icons/icon.svg", "icons/icon-192.png",
  // the look (design/): other scripts' letters load when a page needs them
  "design/css/app.css", "design/css/measures.css", "design/css/tokens.css", "design/css/schriften.css", "design/js/designwahl.js",
  "design/css/kontor/altpapier.webp",
  "design/css/kontor/bank-guilloche-wolken-hoch.svg",
  "design/css/kontor/bank-guilloche-wolken.svg",
  "design/css/kontor/bank-guilloche.svg",
  "design/css/kontor/druckplatte-dunkel.webp",
  "design/css/kontor/papier.webp",
  "design/css/kontor/stahl-dunkel.webp",
  "design/css/kontor/stahl-guilloche-wolken-hoch.svg",
  "design/css/kontor/stahl-guilloche-wolken.svg",
  "design/css/kontor/stahl-guilloche.svg",
  "design/css/kontor/stahl-hell.webp",
  "design/css/kontor/wildleder.webp",
  "design/fonts/Manrope-Variable.woff2",
  "design/fonts/IBMPlexSans-Regular-Latin1.woff2",
  "design/fonts/IBMPlexSans-Regular-Latin2.woff2",
  "design/fonts/IBMPlexSans-Regular-Pi.woff2",
  "design/fonts/IBMPlexSans-SemiBold-Latin1.woff2",
  "design/fonts/IBMPlexSans-SemiBold-Latin2.woff2",
  "design/fonts/IBMPlexSans-SemiBold-Pi.woff2"];
self.addEventListener("install", (e) => e.waitUntil(caches.open(VERSION).then((c) => c.addAll(FILES)).then(() => self.skipWaiting())));
self.addEventListener("activate", (e) => e.waitUntil(
  // The face models (native/ondevice.js) and the content pages (core/content.js)
  // the app fetched stay: they are checked by hash.
  caches.keys().then((ks) => Promise.all(ks.filter((k) => k !== VERSION && k !== "capita-face-models" && k !== "capita-content").map((k) => caches.delete(k))))
    .then(() => self.clients.claim())));
self.addEventListener("fetch", (e) => {
  if (e.request.method !== "GET") return;
  e.respondWith(caches.match(e.request).then((hit) => hit || fetch(e.request)));
});
