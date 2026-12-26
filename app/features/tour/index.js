// SPDX-License-Identifier: AGPL-3.0-only
// The guided tour (task 2.16, ADR 0184): about a dozen stops, at most one a
// day, one tap turns it off for good. This file is small on purpose: the
// stops (stops.js) and what decides which one comes next (tour.js) load only
// once Money is shown or somebody goes somewhere, never with the first
// screen. What somebody has seen stays on the phone.
import { RULES } from "./rules.js";

export const manifest = Object.freeze({
  id: "tour",
  title: "Tour",
  room: "you",
  screens: [{ id: "tour", account: "any" }],
  entries: [{ room: "you", label: "Tour", go: "tour" }],
  parts: [],
  rules: [],
  uses: ["go", "words", "store", "news", "shows", "account.exists", "door.tour", "ui.row", "bus"],
  events: { on: ["core.screen.home", "core.look", "core.account.gone"], emit: [] },
});

export const html = `
  <section class="screen" data-screen="tour">
    <button class="back" data-back aria-label="Back">‹</button>
    <h2>Tour</h2>
    <p class="fine">What there is to see. What you have seen stays on this phone.</p>
    <ul class="list pick" id="tour-list"></ul>
    <div class="grow"></div>
    <button class="btn" id="tour-switch"></button>
  </section>`;

export const parts = {};

export function install(core) {
  if (!RULES.on) return { render: {}, entries: [] };
  const { bus, store } = core;
  let loading = null;
  const tour = () => (loading ??= import("./tour.js").then((m) => m.tour(core)).catch((e) => { loading = null; throw e; }));
  const with_ = (f) => tour().then(f).catch((e) => console.warn("tour", e));
  bus.on("core.screen.home", () => { with_((x) => x.card()); });
  bus.on("core.look", () => { with_((x) => x.card()); });
  bus.on("core.account.gone", () => { store.del("state"); core.news("next", null); });
  // A stop counts as seen once its screen was open, however one got there.
  window.addEventListener("hashchange", () => { with_((x) => x.visited()); });
  return { render: { tour: () => { with_((x) => x.paint()); } } };
}
