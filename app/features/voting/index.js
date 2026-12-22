// SPDX-License-Identifier: AGPL-3.0-only
// The voting feature (ADR 0035): secret polls on the test network.
//
// The phone makes a voting secret of its own (rule 24: it never leaves the
// phone) and puts only its fingerprint into the chain's census. A ballot is
// made here, by the WebAssembly module, with the proofs the chain checks:
// "a verified person cast this", never which one. It travels without
// signer, after a random wait. The screens show no keys, ids or hashes
// (rule 16): questions, options, dates, "your vote is in", the count.
//
// A ballot needs a fresh look into the camera of the phone the voter was
// verified with (ADR 0053, native/unlock.js): it opens the voting secret and
// tells nobody anything. Once after a vote, at a later start of the app, the
// home screen says that it can be changed unseen (hint.js).
//
// Trustees have a screen of their own (trustee.js, from Settings): the
// steps of making the election key and of counting.
//
// Talks to the core only through `core` (install): navigation, a short
// note, its own storage (keys prefixed "voting."), and the device's chain
// services.
import * as V from "./chain.js";
import { RULES } from "./rules.js";
import { open as openWasm, randomHex } from "./wasm.js";
import * as H from "./hint.js";
import { lookIntoCamera } from "../../native/unlock.js";
import { phoneCheckPossible } from "../../native/phone.js";
import { openCamera, close as closeCamera } from "../../native/film.js";
import { html as trusteeHtml, installTrustee } from "./trustee.js";

export const manifest = Object.freeze({
  id: "voting",
  title: "Polls",
  screens: ["polls", "poll", "votes", "trustee"],
  entries: [{ place: "home", label: "Polls", go: "polls" }],
  settings: [{ label: "Trustee of polls", go: "trustee" }],
  parts: ["home.top"],
  rules: ["voting"],
  uses: ["go", "toast", "store", "words", "bus", "task", "device.face", "device.ready", "device.read", "device.act", "device.submitBare", "device.waitFor", "device.account", "device.current"],
  events: { on: ["core.screen.home"], emit: ["verify.for"] },
  styles: ["voting.css"],
});

export const html = `
  <section class="screen" data-screen="polls">
    <button class="back" data-back aria-label="Back">‹</button>
    <h2>Polls</h2>
    <p class="fine">Your vote is secret. Nobody – not {app}, not the people who count – sees what you chose, or whether you voted.</p>
    <div class="card" id="polls-join" hidden>
      <p>To vote, this phone makes a secret of its own. It never leaves the phone.</p>
      <button class="btn primary" id="polls-join-btn">Take part in polls</button>
    </div>
    <ul class="list" id="polls-list"></ul>
    <button class="link" data-go="votes">Vote history</button>
  </section>
  <!-- task 2.42 (O102): every poll, its proposal, research basis and count; never who voted -->
  <section class="screen" data-screen="votes">
    <button class="back" data-back aria-label="Back">‹</button>
    <h2>Vote history</h2>
    <p class="fine">Every closed poll with its proposal, the research it rests on and the count – kept for good. Never who voted.</p>
    <ul class="list pick" id="votes-list"></ul>
    <button class="link" id="votes-more" hidden>Older polls</button>
  </section>
  <section class="screen" data-screen="poll">
    <button class="back" data-back aria-label="Back">‹</button>
    <h2 id="poll-question"></h2>
    <p class="fine" id="poll-when"></p>
    <div class="vote-proposal" id="poll-proposal" hidden>
      <p class="label">Proposal</p>
      <p id="poll-proposal-text"></p>
      <p class="fine" id="poll-basis"></p>
    </div>
    <div id="poll-choices"></div>
    <div class="cam" id="poll-cam" hidden><video id="poll-video" playsinline muted></video></div>
    <button class="btn primary" id="poll-vote" hidden>Vote</button>
    <p class="sub" id="poll-status" role="status"></p>
    <button class="btn" id="poll-passport" hidden>Check my passport</button>
    <button class="link fine" id="poll-now" hidden>Send now</button>
    <div id="poll-result"></div>
    <p class="fine">Test network: polls without legal force.</p>
  </section>` + trusteeHtml;

export const parts = {
  "home.top": `
    <div class="card" id="vote-hint" hidden>
      <p class="label">Only you see this</p>
      <p>If anyone watched you vote, you can vote again now – nobody can see whether you did.</p>
      <div class="row">
        <button class="btn small primary" id="vote-hint-go">See the poll</button>
        <button class="btn small" id="vote-hint-ok">All is well</button>
      </div>
    </div>`,
};

/** Installs the feature into the core (its html is in place). Answers its screens and entries. */
export function install(core) {
  const { go, toast, store, bus, task, words: W, device: D } = core;
  const t = W.t;
  const base = new URL(".", import.meta.url);
  const $ = (sel) => document.querySelector(sel);
  let module = null;
  let chosenPoll = null;

  // ------------------------------------------------------------ the module
  async function wasm() {
    if (module) return module;
    const bytes = await (await fetch(new URL("ballot.wasm", base))).arrayBuffer();
    module = await openWasm(bytes);
    return module;
  }
  let keyLoaded = false;
  async function withKey() {
    const m = await wasm();
    if (!keyLoaded) {
      const pk = new Uint8Array(await (await fetch(new URL("keys/census-20.pk", base))).arrayBuffer());
      m.loadKey(pk);
      keyLoaded = true;
    }
    return m;
  }

  // ------------------------------------------------------------ reading
  async function readPoll(n) {
    const raw = await D.read(V.at.poll(n));
    return raw ? { n, ...V.decodePoll(raw) } : null;
  }
  async function readText(n) {
    const raw = await D.read(V.at.pollText(n));
    return raw ? V.decodePollText(raw) : null;
  }
  async function nextPoll() {
    const raw = await D.read(V.at.nextPoll());
    return raw ? new DataView(raw.buffer, raw.byteOffset).getUint32(0, true) : 0;
  }
  /** Up to `count` polls below number `below`, newest first. */
  async function polls(below = null, count = 20) {
    const next = below ?? (await nextPoll());
    const out = [];
    for (let n = next - 1; n >= 0 && n >= next - count; n--) {
      const p = await readPoll(n);
      if (p) out.push(p);
    }
    return out;
  }
  async function census(p) {
    const pages = [];
    for (let page = 0; page * V.PAGE < p.censusSize; page++) {
      const raw = await D.read(V.at.leaves(page));
      pages.push(raw ? V.decodeLeaves(raw) : []);
    }
    return V.censusOf(p, pages);
  }
  const secret = () => store.get("secret");
  async function myRound(p) {
    if (!secret()) return 0;
    const { nullifier } = (await wasm()).run("nullifier", { scope: p.scope, secret: secret() });
    const raw = await D.read(V.at.ballot(p.n, nullifier));
    return raw ? V.decodeStoredBallot(raw).round : 0;
  }

  // ------------------------------------------------------------ words
  const now = () => Math.floor(Date.now() / 1000);
  const date = (secs) => new Date(secs * 1000).toLocaleDateString(W.locale, { day: "numeric", month: "long" });
  function when(p) {
    const day = date(p.closes);
    if (now() < p.closes) return t("Open until {day}", { day });
    if (p.result) return t("Closed {day} · counted", { day });
    if (now() < p.closes + RULES.countWindow) return t("Closed {day} · being counted", { day });
    return t("Closed {day} · not counted in time", { day });
  }
  function words(e) {
    const m = String(e?.message ?? e);
    if (/NotAPerson|not.*person/i.test(m)) return t("Only verified persons take part in polls. Verify first.");
    if (/not in the census/i.test(m)) return t("This poll opened before this phone took part. You can vote in the next one.");
    return t("That did not work. Try again.");
  }

  // ------------------------------------------------------------ polls
  async function paintPolls() {
    const ul = $("#polls-list");
    $("#polls-join").hidden = !!secret() || !D.ready();
    $("#polls-join-btn").onclick = join;
    ul.replaceChildren();
    if (!D.ready()) {
      ul.append(Object.assign(document.createElement("li"), { className: "empty", textContent: t("Polls run on the test network. Connect in Settings.") }));
      return;
    }
    let list = [];
    try { list = await polls(); } catch { /* shown as empty */ }
    if (!list.length) {
      ul.append(Object.assign(document.createElement("li"), { className: "empty", textContent: t("No polls yet.") }));
      return;
    }
    for (const p of list) {
      const li = document.createElement("li");
      const left = document.createElement("span");
      left.textContent = p.question;
      const sub = Object.assign(document.createElement("span"), { className: "when", textContent: when(p) });
      left.append(sub);
      const right = Object.assign(document.createElement("span"), { className: "c" });
      li.append(left, right);
      li.addEventListener("click", () => { chosenPoll = p.n; go("poll"); });
      ul.append(li);
      if (now() < p.closes) myRound(p).then((r) => { if (r) { right.textContent = "✓"; right.classList.add("vote-ok"); } }).catch(() => {});
    }
  }

  async function join() {
    const btn = $("#polls-join-btn");
    btn.disabled = true;
    try {
      const m = await wasm();
      const made = m.run("secret", { random: randomHex(64) });
      const { call } = m.run("register", { commitment: made.commitment });
      await D.act(Uint8Array.from(call.match(/../g), (h) => parseInt(h, 16)), t("Take part in polls"));
      store.set("secret", made.secret);
      toast(t("You take part in polls from now on."));
      paintPolls();
    } catch (e) {
      toast(words(e));
    } finally {
      btn.disabled = false;
    }
  }

  // ------------------------------------------------------------ one poll
  async function paintPoll() {
    const p = chosenPoll === null ? null : await readPoll(chosenPoll).catch(() => null);
    if (!p) return go("polls", true);
    $("#poll-question").textContent = p.question;
    $("#poll-when").textContent = when(p);
    paintText(await readText(p.n).catch(() => null));
    $("#poll-status").textContent = "";
    $("#poll-now").hidden = true;
    const box = $("#poll-choices");
    const result = $("#poll-result");
    box.replaceChildren();
    result.replaceChildren();
    $("#poll-cam").hidden = true;
    $("#poll-passport").hidden = true;
    const open = now() < p.closes;
    $("#poll-vote").hidden = !open || !secret();
    if (!open) return paintResult(p, result);
    const type = p.max === 1 ? "radio" : "checkbox";
    p.options.forEach((text, i) => {
      const label = Object.assign(document.createElement("label"), { className: "vote-choice" });
      const input = Object.assign(document.createElement("input"), { type, name: "poll-choice", value: String(i) });
      label.append(input, document.createTextNode(text));
      box.append(label);
    });
    if (p.max > 1) $("#poll-when").textContent += " · " + (p.min === p.max ? t("choose {n}", { n: p.max }) : t("choose {min} to {max}", { min: p.min, max: p.max }));
    if (!secret()) $("#poll-status").textContent = t("Take part in polls first (on the list of polls).");
    const round = await myRound(p).catch(() => 0);
    if (round) {
      $("#poll-status").textContent = t("Your vote is in. You can change it until {day}.", { day: date(p.closes) });
      $("#poll-vote").textContent = t("Change my vote");
      if (round > RULES.maxRevotes) $("#poll-vote").hidden = true;
    } else {
      $("#poll-vote").textContent = t("Vote");
    }
    $("#poll-vote").onclick = () => vote(p, round);
  }

  // The proposal and its research basis, if the poll has them. Text nodes
  // only; a web address becomes a link that opens outside the app.
  function paintText(text) {
    $("#poll-proposal").hidden = !text;
    if (!text) return;
    $("#poll-proposal-text").textContent = text.proposal || t("No proposal text: a plain question.");
    const basis = $("#poll-basis");
    basis.replaceChildren();
    if (!text.basis) return;
    const href = V.basisLink(text.basis);
    basis.append(t("Research:") + " ");
    if (!href) return basis.append(text.basis);
    const a = Object.assign(document.createElement("a"), { href, textContent: text.basis, target: "_blank", rel: "noopener noreferrer" });
    basis.append(a);
  }

  // ------------------------------------------------------------ vote history
  let older = null; // the number below which the next page of history starts
  async function paintVotes(more = false) {
    const ul = $("#votes-list");
    const btn = $("#votes-more");
    btn.onclick = () => paintVotes(true);
    if (!more) { ul.replaceChildren(); older = null; }
    btn.hidden = true;
    const empty = (text) => ul.append(Object.assign(document.createElement("li"), { className: "empty", textContent: text }));
    if (!D.ready()) return empty(t("Polls run on the test network. Connect in Settings."));
    let list = [];
    try {
      const below = older ?? (await nextPoll());
      list = await polls(below, 20);
      older = Math.max(0, below - 20);
    } catch { /* shown as empty */ }
    for (const p of list.filter((x) => now() >= x.closes)) {
      const li = document.createElement("li");
      const left = document.createElement("span");
      left.textContent = p.question;
      left.append(Object.assign(document.createElement("span"), { className: "when", textContent: historyLine(p) }));
      li.append(left);
      li.tabIndex = 0;
      const open = () => { chosenPoll = p.n; go("poll"); };
      li.addEventListener("click", open);
      li.addEventListener("keydown", (e) => { if (e.key === "Enter") open(); });
      ul.append(li);
    }
    if (!ul.children.length && older === 0) empty(t("No closed polls yet."));
    btn.hidden = older === 0;
  }
  function historyLine(p) {
    const o = V.outcome(p);
    if (!o) return when(p);
    const most = o.leader === null ? t("no single option ahead") : t("most votes: {option}", { option: p.options[o.leader] });
    return t("Closed {day} · {voters} of {census} took part · {most}", { day: date(p.closes), voters: o.voters, census: o.census, most });
  }

  function paintResult(p, box) {
    if (!p.result) return;
    const total = p.result.reduce((a, b) => a + b, 0);
    p.options.forEach((text, i) => {
      const row = Object.assign(document.createElement("div"), { className: "vote-row" });
      const c = Object.assign(document.createElement("span"), { className: "c", textContent: String(p.result[i]) });
      const bar = Object.assign(document.createElement("div"), { className: "vote-bar" });
      bar.style.width = `${total ? Math.round((100 * p.result[i]) / total) : 0}%`;
      row.append(c, document.createTextNode(text), bar);
      box.append(row);
    });
    box.append(Object.assign(document.createElement("p"), { className: "fine", textContent: t("{voters} of {census} took part.", { voters: p.voters, census: p.censusSize }) }));
  }

  // ------------------------------------------------------------ the look into the camera
  // Whether a full check of passport and face on this phone just now opens
  // one vote by itself.
  const fresh = (kept) => {
    const age = Date.now() - kept.at;
    return age >= 0 && age < RULES.faceFresh * 1000 && store.get("fresh") !== String(kept.at);
  };
  /** Whether the voter may vote now; says what to do if not. */
  async function opened(say) {
    // A network without document checks (test check only) has no faces.
    if (!RULES.faceCheck || !(D.current().checks ?? []).includes("document")) return true;
    if (!phoneCheckPossible()) {
      say(t("Vote on the phone you were verified with: it asks for a look into its camera, so that nobody votes with accounts they collected."));
      return false;
    }
    const kept = D.face();
    if (kept && fresh(kept)) return true;
    const passport = (text) => {
      say(text);
      $("#poll-passport").hidden = false;
      return false;
    };
    if (!kept) return passport(t("To vote, this phone has to know your face. Check your passport once on this phone, then vote."));
    const video = $("#poll-video");
    let stream = null;
    const signal = task.run("poll", () => closeCamera(stream));
    try {
      const passed = await lookIntoCamera({
        kept, service: D.current().service, video, say, signal,
        camera: async () => {
          stream = await openCamera(video);
          if (signal.aborted) closeCamera(stream);
          $("#poll-cam").hidden = false;
        },
      });
      return passed || passport(t("Your face was not recognised this time. Your passport opens your vote as well: check it on this phone, then vote."));
    } finally {
      closeCamera(stream);
      $("#poll-cam").hidden = true;
      if (!signal.aborted) task.stop();
    }
  }
  $("#poll-passport").addEventListener("click", () => bus.emit("verify.for", { account: D.account(), name: null, box: null }));

  // ------------------------------------------------------------ the hint to vote again
  const started = now();
  let hinted = null; // the poll whose hint this start of the app shows
  const hints = () => { try { return JSON.parse(store.get("hints")) ?? {}; } catch { return {}; } };
  bus.on("core.screen.home", () => {
    if (hinted === null && D.ready()) {
      hinted = H.due(hints(), now(), started);
      if (hinted !== null) store.set("hints", JSON.stringify(H.without(hints(), hinted, now())));
    }
    $("#vote-hint").hidden = hinted === null;
  });
  const hintDone = () => { hinted = null; $("#vote-hint").hidden = true; };
  $("#vote-hint-ok").addEventListener("click", hintDone);
  $("#vote-hint-go").addEventListener("click", () => { chosenPoll = hinted; hintDone(); go("poll"); });

  async function vote(p, round) {
    const chosen = Array.from(document.querySelectorAll('input[name="poll-choice"]'), (i) => i.checked);
    const count = chosen.filter(Boolean).length;
    if (count < p.min || count > p.max) return toast(p.max === 1 ? t("Choose one.") : t("Choose {min} to {max}.", { min: p.min, max: p.max }));
    const btn = $("#poll-vote");
    const status = $("#poll-status");
    btn.disabled = true;
    $("#poll-passport").hidden = true;
    try {
      if (!(await opened((text) => { status.textContent = text; }))) return;
      status.textContent = t("Sealing your vote…");
      const m = await withKey();
      const leaves = await census(p);
      const made = m.run("ballot", {
        poll: p.n, context: V.contextOf(p), leaves, secret: secret(), chosen, round: round + 1, random: randomHex(32),
      });
      // A random wait, so that the moment does not point to this phone.
      // Leaving the app sends at once: a vote never stays behind.
      status.textContent = t("Your vote is sealed. It goes out within minutes – keep this screen open.");
      $("#poll-now").hidden = false;
      await new Promise((resolve) => {
        const timer = setTimeout(resolve, Math.random() * RULES.sendDelay * 1000);
        const sendNow = () => { clearTimeout(timer); document.removeEventListener("visibilitychange", hidden); resolve(); };
        const hidden = () => { if (document.hidden) sendNow(); };
        document.addEventListener("visibilitychange", hidden);
        $("#poll-now").onclick = sendNow;
      });
      $("#poll-now").hidden = true;
      status.textContent = t("Sending…");
      await D.submitBare(Uint8Array.from(made.call.match(/../g), (h) => parseInt(h, 16)));
      const face = D.face();
      if (face) store.set("fresh", String(face.at));
      store.set("hints", JSON.stringify(H.planned(hints(), p.n, now(), p.closes, RULES.revoteHintWithin, Math.random())));
      const inBlock = await D.waitFor(async () => (await myRound(p)) > round, 60);
      status.textContent = inBlock
        ? t("Your vote is in. You can change it until {day}.", { day: date(p.closes) })
        : t("Sent. The network has not shown it yet – look again in a minute.");
      btn.textContent = t("Change my vote");
    } catch (e) {
      if (e?.name === "AbortError") return;
      status.textContent = e?.name === "NotAllowedError" ? t("The camera is needed for a look at you.") : words(e);
    } finally {
      btn.disabled = false;
    }
  }

  const paintTrustee = installTrustee(core, wasm);

  return {
    render: { polls: paintPolls, poll: paintPoll, votes: () => paintVotes(), trustee: paintTrustee },
    entries: manifest.entries.map((e) => ({ ...e, visible: () => D.ready() })),
  };
}
