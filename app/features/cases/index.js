// SPDX-License-Identifier: AGPL-3.0-only
// Cases (task 2.97, ADR 0191, 0196): two people do not agree, and others
// decide – a board, later five members drawn by chance. Who quarrels opens a
// case and says their side; who decides reads both sides and answers. This
// file is small; the work (cases.js) loads when there is a case.
//
// Others ask "cases.state" with a subject ({ kind, id }, chain/deciders.js)
// for what a button beside it may say, and send "cases.open" with { subject,
// title, text, about, back } when it is pressed. The words of both sides go
// through the market's module: "market.hearing" answers it; "voting.seal" seals the
// answer of somebody drawn. While `deciders.on` is off, nothing of it shows.
import { RULES, WORDS_CHARS } from "./rules.js";

export const manifest = Object.freeze({
  id: "cases",
  title: "Cases",
  room: "you",
  screens: ["cases", "case", "reported"],
  entries: [{ room: "you", label: "Cases", go: "cases" }],
  parts: [],
  rules: ["deciders"],
  uses: ["go", "toast", "words", "store", "news", "shows", "bus", "account.exists", "ui.plain", "ui.button", "ui.row", "ui.para",
    "device.on", "device.current", "device.read", "device.under", "device.act", "device.waitFor"],
  events: { on: ["cases.state", "cases.open", "core.look", "core.account.gone", "core.network.left"], emit: ["market.hearing", "voting.seal"] },
});

export const html = `
  <section class="screen" data-screen="cases">
    <button class="back" data-back aria-label="Back">‹</button>
    <h2>Cases</h2>
    <p>Two people do not agree, and others decide. No names are shown, neither of who decides nor of who quarrels.</p>
    <p class="sub" id="cases-note" role="status"></p>
    <div id="cases-duty-box" hidden>
      <h3 class="section">You help to decide</h3>
      <ul class="list pick" id="cases-duty"></ul>
    </div>
    <div id="cases-own-box" hidden>
      <h3 class="section">Yours</h3>
      <ul class="list pick" id="cases-own"></ul>
    </div>
    <div class="card" id="cases-key" hidden>
      <p>Reports come sealed to the board. Your phone needs a key of its own to read them.</p>
      <button class="btn primary" id="cases-key-go">Get the key</button>
    </div>
    <div id="cases-reported-box" hidden>
      <h3 class="section">Reported to the board</h3>
      <ul class="list pick" id="cases-reported"></ul>
    </div>
    <div id="cases-past-box" hidden>
      <h3 class="section">Decided</h3>
      <ul class="list" id="cases-past"></ul>
    </div>
  </section>
  <section class="screen" data-screen="reported">
    <button class="back" data-back aria-label="Back">‹</button>
    <h2 id="reported-title"></h2>
    <p class="fine" id="reported-what"></p>
    <div id="reported-words"></div>
    <p class="fine" id="reported-note"></p>
    <button class="btn primary" id="reported-case" hidden>Let the board decide</button>
    <button class="btn" id="reported-done">I have seen to it</button>
    <p class="fine">This takes it off your list. The others on the board still see it.</p>
  </section>
  <section class="screen" data-screen="case">
    <button class="back" data-back aria-label="Back">‹</button>
    <h2 id="case-title"></h2>
    <p id="case-question"></p>
    <p class="fine" id="case-who"></p>
    <p class="sub" id="case-note" role="status"></p>
    <div class="card" id="case-ready" hidden>
      <p>What both sides wrote is locked, and only who decides can read it. Your phone needs a key of its own for it.</p>
      <button class="btn primary" id="case-ready-go">Get the key</button>
    </div>
    <div id="case-words"></div>
    <form class="fields" id="case-say" hidden>
      <label class="label" for="case-text">Your side, in your own words</label>
      <textarea class="field small" id="case-text" rows="6" maxlength="${WORDS_CHARS}" required></textarea>
      <p class="fine">Only who decides can read it. You can say it once, so look it over.</p>
      <button class="btn primary" type="submit" id="case-say-go"></button>
    </form>
    <form class="fields" id="case-answer" hidden>
      <fieldset class="choices">
        <legend class="label">What do you say?</legend>
        <div id="case-answers"></div>
      </fieldset>
      <p class="fine" id="case-rule"></p>
      <button class="btn primary" type="submit" id="case-answer-go">Send my answer</button>
      <button class="btn" type="button" id="case-decline">I would rather not</button>
    </form>
  </section>`;

export const parts = {};

/** What this phone has of cases, without loading the rest: [{ subject, … }]. */
export const kept = (store) => {
  try { const v = JSON.parse(store.get("book")); return Array.isArray(v) ? v : []; } catch { return []; }
};

export function install(core) {
  const { bus, store, go, news, account } = core;
  const on = () => RULES.on && account.exists();
  let loading = null, asked = null, there = false;
  const words = async () => {
    const [h] = await bus.emit("market.hearing").catch(() => []);
    if (!h) throw Object.assign(new Error("cases: no market"), { code: "no-market" });
    return h;
  };
  const seal = async (answer) => {
    const [call] = await bus.emit("voting.seal", answer);
    if (!call) throw Object.assign(new Error("cases: no voting"), { code: "refused" });
    return call;
  };
  const desk = () => (loading ??= import("./cases.js").then((m) => m.casework(core, { words, seal, asked: () => asked, ask: (a) => { asked = a; }, any: (yes) => { there = yes; } })).catch((e) => { loading = null; throw e; }));
  const with_ = (f) => desk().then(f).catch((e) => console.warn("cases", e));
  bus.on("cases.state", async (subject) => (on() ? (await desk()).state(subject) : null));
  bus.on("cases.open", (what) => { asked = what; go("case"); });
  bus.on("core.look", () => { if (on()) return with_((x) => x.look()); });
  const forget = () => {
    asked = null;
    there = false;
    for (const n of ["drawn", "board", "say", "stopped", "asked", "reported", ...kept(store).map((k) => `came-${k.name}`)]) news(n, null);
    for (const n of ["book", "demo", "done"]) store.del(n);
    loading?.then((x) => x.forget(), () => {});
  };
  bus.on("core.account.gone", forget);
  bus.on("core.network.left", forget);
  return {
    render: { cases: () => { with_((x) => x.list()); }, case: () => { with_((x) => x.one()); }, reported: () => { with_((x) => x.report()); } },
    entries: [{ room: "you", label: "Cases", go: "cases", visible: () => on() && (there || kept(store).length > 0) }],
  };
}
