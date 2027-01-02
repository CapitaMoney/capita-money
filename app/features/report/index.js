// SPDX-License-Identifier: AGPL-3.0-only
// Reporting (tasks 2.85, 2.16; ADR 0161, 0184): an offer, a bought work, a
// message, a room or a person, from the „…" beside it. The report goes sealed
// to those who decide, what it is about is hidden on this phone at once, and
// what came of it stands in News. This file is small; the work (report.js)
// loads with the first report.
//
// Others say "report.about" with what is meant (report.js says how) and ask
// "report.hidden" for what not to show; without this feature nobody answers
// and no „…" offers a report.
export const manifest = Object.freeze({
  id: "report",
  title: "Report",
  room: "you",
  screens: [{ id: "report", room: "*" }, "reports"],
  entries: [{ room: "you", label: "What you reported", go: "reports" }],
  parts: [],
  rules: ["safety"],
  uses: ["go", "toast", "words", "store", "news", "bus", "account.exists", "device.on", "device.current", "device.prove", "ui.button", "ui.plain"],
  events: { on: ["report.about", "report.hidden", "core.look", "core.account.gone", "core.network.left"], emit: ["market.hearing", "cases.open"] },
});

export const html = `
  <section class="screen" data-screen="report">
    <button class="back" data-back aria-label="Back">‹</button>
    <h2>Report</h2>
    <p class="who" id="report-about"></p>
    <form class="fields" id="report-form">
      <fieldset class="choices">
        <legend class="label">Why?</legend>
        <label class="choice"><input type="radio" name="report-cause" value="copies" required> It is somebody else's work</label>
        <label class="choice"><input type="radio" name="report-cause" value="law"> It is a forbidden thing</label>
        <label class="choice"><input type="radio" name="report-cause" value="child"> It harms a child</label>
        <label class="choice"><input type="radio" name="report-cause" value="harm"> It harms somebody</label>
        <label class="choice"><input type="radio" name="report-cause" value="junk"> Cheating</label>
        <label class="choice"><input type="radio" name="report-cause" value="other"> Something else</label>
      </fieldset>
      <label class="label" for="report-words">In your own words, if you like</label>
      <textarea class="field small" id="report-words" rows="4" maxlength="1000"></textarea>
      <p class="fine" id="report-quote" hidden>The words of this message go with your report.</p>
      <p class="fine" id="report-work" hidden>This work is registered. Your report stands on the ledger under your account, and the seller is asked. If it was stolen, you get a reward.</p>
      <p class="fine">Whom you report is not told. It is for those who decide.</p>
      <p class="fine" id="report-wait"></p>
      <button class="btn primary" type="submit" id="report-send">Send the report</button>
    </form>
    <p class="sub" id="report-state" role="status"></p>
  </section>
  <section class="screen" data-screen="reports">
    <button class="back" data-back aria-label="Back">‹</button>
    <h2>What you reported</h2>
    <p class="fine">Only on this phone. What you reported stays hidden here until you show it again.</p>
    <p class="sub" id="reports-note" role="status"></p>
    <ul class="list" id="reports-list"></ul>
  </section>`;

export const parts = {};

/** What is kept, without loading the rest: [{ keys, hidden, … }]. */
export const kept = (store) => {
  try { const v = JSON.parse(store.get("book")); return Array.isArray(v) ? v : []; } catch { return []; }
};

export function install(core) {
  const { bus, store, go, news } = core;
  let loading = null, pending = null;
  const desk = () => (loading ??= import("./report.js").then((m) => m.reporting(core, () => pending)).catch((e) => { loading = null; throw e; }));
  const with_ = (f) => desk().then(f).catch((e) => console.warn("report", e));
  bus.on("report.about", (subject) => {
    pending = subject;
    go("report");
  });
  bus.on("report.hidden", () => new Set(kept(store).filter((r) => r.hidden).flatMap((r) => r.keys)));
  bus.on("core.look", () => { if (kept(store).length) with_((x) => x.look()); });
  const forget = () => {
    pending = null;
    news("ready", null);
    for (const r of kept(store)) for (const n of ["outcome", "work", "paid"]) news(`${n}-${r.at}`, null);
    store.del("book");
  };
  bus.on("core.account.gone", forget);
  bus.on("core.network.left", forget);
  return {
    render: { report: () => { with_((x) => x.form()); }, reports: () => { with_((x) => x.list()); } },
    entries: [{ room: "you", label: "What you reported", go: "reports", visible: () => kept(store).length > 0 }],
  };
}
