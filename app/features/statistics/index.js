// SPDX-License-Identifier: AGPL-3.0-only
// The figures of the money, in the open (rules 23 and 4; task 2.16, ADR
// 0184): what the ledger counts itself, read from the chain as anybody can.
// In the demo there is no chain and no figure is made up. This file is small;
// the page's work (page.js) loads when the page is first opened.

export const manifest = Object.freeze({
  id: "statistics",
  title: "Statistics",
  screens: [{ id: "statistics", account: "any" }],
  room: "vote", // numbers are for deciding
  entries: [{ room: "vote", label: "Statistics", go: "statistics" }],
  parts: [],
  rules: ["statistics", "issuance", "ratings"],
  uses: ["words", "device.on", "device.read"],
  events: {},
});

export const html = `
  <section class="screen" data-screen="statistics">
    <button class="back" data-back aria-label="Back">‹</button>
    <h2>Statistics</h2>
    <p class="sub" id="stat-state" role="status"></p>
    <div class="stat-top" id="stat-top" hidden></div>
    <p id="stat-dose"></p>
    <div id="stat-got" hidden>
      <h3>What people got with {units} in the market</h3>
      <ul class="list sums" id="stat-kinds"></ul>
      <p class="fine" id="stat-few" hidden></p>
    </div>
    <div id="stat-curves"></div>
    <ul class="list sums" id="stat-list"></ul>
    <div id="stat-ages" hidden>
      <button class="btn small" id="stat-by-age">Members by age</button>
      <ul class="list sums" id="stat-groups"></ul>
      <p class="fine" id="stat-hidden" hidden></p>
    </div>
    <div id="stat-ratings" hidden></div>
    <p class="fine">Counted by the ledger itself. Anybody can read the same numbers and check them.</p>
  </section>`;

export const parts = {};

export function install(core) {
  let loading = null;
  const page = () => (loading ??= import("./page.js").then((m) => m.statisticsPage(core)).catch((e) => { loading = null; throw e; }));
  return { render: { statistics: () => { page().then((show) => show()).catch((e) => console.warn("statistics", e)); } } };
}
