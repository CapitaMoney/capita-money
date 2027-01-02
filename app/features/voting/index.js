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
// The voter types one of two PINs for every ballot (ADR 0054, pin.js): under
// the safe one the ballot leaves the vote as it was. Nothing on the screens
// differs between the two – no text, no order, no waiting time.
//
// Petitions have screens of their own (petition.js, ADR 0131), reached from
// the list of polls where the network has that door open.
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
import * as P from "./pin.js";
import { gate } from "./gate.js";
import { Left, lookIntoCamera } from "../../native/unlock.js";
import { phoneCheckPossible } from "../../native/phone.js";
import { openCamera, close as closeCamera } from "../../native/film.js";
import { html as trusteeHtml, installTrustee } from "./trustee.js";
import { html as petitionHtml, installPetition } from "./petition.js";
import { html as ratingsHtml, installRatings } from "./ratings.js";

export const manifest = Object.freeze({
  id: "voting",
  title: "Polls",
  room: "vote",
  // what is public, everybody may read
  screens: [{ id: "polls", front: true, account: "any" }, { id: "poll", account: "any" }, { id: "votes", account: "any" }, { id: "petitions", account: "any" }, { id: "petition", account: "any" }, "petition-new", { id: "ratings", account: "need", room: "*" }, { id: "pins", room: "you" }, { id: "trustee", room: "you" }],
  entries: [
    { room: "vote", label: "Vote history", go: "votes" },
    { room: "you", label: "Voting PINs", go: "pins" }, { room: "you", label: "Trustee of polls", go: "trustee" },
  ],
  parts: [],
  rules: ["voting"],
  uses: ["go", "toast", "store", "words", "bus", "news", "task", "ui.row", "device.face", "device.checkedWithin", "device.useCheck", "device.ready", "device.on", "device.read", "device.under", "device.act", "device.submitBare", "device.waitFor", "device.account", "device.current"],
  events: { on: ["voting.seal", "core.look", "core.network.left"], emit: ["verify.for", "chat.ratings-due", "chat.ratings-handed"] },
  styles: ["voting.css"],
});

export const html = `
  <!-- the room Vote -->
  <section class="screen" data-screen="polls">
    <h2>Polls</h2>
    <p class="fine">Your vote is secret. Nobody – not {app}, not the people who count – sees what you chose, or whether you voted.</p>
    <div class="card" id="polls-join" hidden>
      <p>To vote, this phone makes a secret of its own. It never leaves the phone.</p>
      <button class="btn primary" id="polls-join-btn" data-lock="vote">Take part in polls</button>
    </div>
    <!-- asked for here, not on the day of a vote: a check is seen, a look is not (ADR 0053) -->
    <div class="card" id="polls-face" hidden>
      <p>To vote, this phone has to know your face. Check your passport once, now rather than on the day you vote.</p>
      <button class="btn primary" id="polls-face-btn">Check my passport</button>
    </div>
    <div class="card" id="polls-pins" hidden>
      <p>To vote you need two PINs. Choose them now, while you are alone.</p>
      <button class="btn primary" id="polls-pins-btn">Choose my PINs</button>
    </div>
    <ul class="list pick" id="polls-list"></ul>
    <button class="btn" id="polls-petitions" data-go="petitions" hidden>Petitions</button>
    <ul class="list pick" data-rows="vote" hidden></ul>
  </section>
  <!-- task 2.42 (O102): every poll, its proposal, research basis and count; never who voted -->
  <section class="screen" data-screen="votes">
    <button class="back" data-back aria-label="Back">‹</button>
    <h2>Vote history</h2>
    <p class="fine">Every closed poll with its proposal, the research it rests on and the count – kept for good. Never who voted.</p>
    <ul class="list pick" id="votes-list"></ul>
    <button class="link" id="votes-more" hidden>Older polls</button>
    <button class="link" id="votes-petitions" data-go="petitions" hidden>Petitions</button>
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
    <form class="card" id="poll-pin" autocomplete="off" hidden>
      <div class="fields"><label class="label" for="poll-pin-in">Your PIN</label>
      <input id="poll-pin-in" class="field small" type="password" inputmode="numeric" autocomplete="off" required></div>
      <button class="btn primary">Vote with this PIN</button>
    </form>
    <button class="btn primary" id="poll-vote" data-lock="vote" hidden>Vote</button>
    <p class="sub" id="poll-status" role="status"></p>
    <button class="btn" id="poll-passport" hidden>Check my passport</button>
    <button class="btn" id="poll-pins" data-go="pins" hidden>Choose my PINs</button>
    <button class="link fine" id="poll-now" hidden>Send now</button>
    <div id="poll-result"></div>
    <p class="fine">Test network: polls without legal force.</p>
  </section>
  <section class="screen" data-screen="pins">
    <button class="back" data-back aria-label="Back">‹</button>
    <h2>Voting PINs</h2>
    <p>You have two PINs. With your voting PIN, your vote counts. Your safe PIN is for a moment when somebody forces you to vote: everything looks the same, but your vote stays as it was.</p>
    <p>If you ever change your PINs with your safe PIN, neither of the new ones counts. When you are alone again, tap “I forgot my PINs” and choose new ones.</p>
    <p class="fine">Nobody can see which of the two you typed – not the person beside you, and not {app}. Choose them when you are alone.</p>
    <p class="card" id="pins-later" hidden>You choose your PINs when you take part in polls.</p>
    <form id="pins-form" autocomplete="off">
      <div class="fields" id="pins-now"><label class="label" for="pins-now-in">Your voting PIN now</label>
      <input id="pins-now-in" class="field small" type="password" inputmode="numeric" autocomplete="off"></div>
      <div class="fields"><label class="label" for="pins-voting">New voting PIN</label>
      <input id="pins-voting" class="field small" type="password" inputmode="numeric" autocomplete="off" required></div>
      <div class="fields"><label class="label" for="pins-voting-2">The voting PIN again</label>
      <input id="pins-voting-2" class="field small" type="password" inputmode="numeric" autocomplete="off" required></div>
      <div class="fields"><label class="label" for="pins-safe">New safe PIN</label>
      <input id="pins-safe" class="field small" type="password" inputmode="numeric" autocomplete="off" required></div>
      <div class="fields"><label class="label" for="pins-safe-2">The safe PIN again</label>
      <input id="pins-safe-2" class="field small" type="password" inputmode="numeric" autocomplete="off" required></div>
      <p class="sub" id="pins-status" role="status"></p>
      <button class="btn primary">Set my PINs</button>
    </form>
    <button class="link" id="pins-forgot">I forgot my PINs</button>
  </section>` + trusteeHtml + petitionHtml + ratingsHtml;

export const parts = {};

/** Installs the feature into the core (its html is in place). Answers its screens and entries. */
export function install(core) {
  const { go, toast, store, bus, task, ui, words: W, device: D } = core;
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
  // The answer of somebody drawn to decide a quarrel (ADR 0196), sealed like a
  // vote: the bytes of the call, hex.
  bus.on("voting.seal", async (answer) => (await wasm()).run("jury", { ...answer, random: randomHex(32) }).call);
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
  /** The census' pages up to leaf `size`. */
  async function pages(size) {
    const out = [];
    for (let page = 0; page * V.PAGE < size; page++) {
      const raw = await D.read(V.at.leaves(page));
      out.push(raw ? V.decodeLeaves(raw) : []);
    }
    return out;
  }
  const census = async (p) => V.censusOf(p, await pages(p.censusSize));
  const secret = () => store.get("secret");
  const anyKey = () => secret() || store.get("secrets.before");
  /**
   * The keys of this phone to polls, the one of now first: { secret,
   * commitment }. Earlier ones still open the polls that were open when they
   * ended. The fingerprint is worked out from the secret: 64 bytes with the
   * secret in the lower half give that very secret again.
   */
  async function keys() {
    const m = await wasm();
    return [secret(), ...JSON.parse(store.get("secrets.before") ?? "[]")].filter(Boolean)
      .map((s) => ({ secret: s, commitment: m.run("secret", { random: s + "0".repeat(64) }).commitment }));
  }
  /** The key goes to the earlier ones: the list of polls offers to join again. */
  function retire() {
    if (!secret()) return; // left the network meanwhile
    store.set("secrets.before", JSON.stringify([secret(), ...JSON.parse(store.get("secrets.before") ?? "[]")].slice(0, 3)));
    store.del("secret");
  }
  /** The leaf with this fingerprint in the census of now, or null. */
  async function leafOf(commitment) {
    for (let page = 0; ; page++) {
      const raw = await D.read(V.at.leaves(page));
      const leaves = raw ? V.decodeLeaves(raw) : [];
      const leaf = leaves.find((l) => l.commitment === commitment);
      if (leaf || leaves.length < V.PAGE) return leaf ?? null;
    }
  }
  /**
   * Whether the chain took this phone out of the census: the verification
   * ended, or the account moved. Then only joining again helps.
   */
  async function left() {
    if (!secret()) return false;
    const leaf = await leafOf((await keys())[0].commitment);
    return leaf === null || leaf.removed !== null;
  }
  const placeEnded = () => t("Your place in the polls ended when your verification did, or with a new phone. Take part again on the list of polls: you can vote in the next one.");
  /** Whether the node has seen the census this phone joined. */
  async function knowsMyPlace() {
    const placed = store.get("placed");
    if (placed === null) return false; // joined before this was kept
    const raw = await D.read(V.at.censusVersion());
    return !!raw && new DataView(raw.buffer, raw.byteOffset).getUint32(0, true) >= Number(placed);
  }
  /** Once each time the app runs: better learnt here than in a poll that opened meanwhile. */
  let placeSeen = false;
  async function lookForPlace() {
    if (placeSeen || !secret() || !D.ready()) return;
    placeSeen = true;
    const mine = secret();
    const leaf = await leafOf((await keys())[0].commitment);
    // No leaf at all: emptied and filled by somebody else since – or the node
    // is behind, and does not know of this phone yet.
    if (!leaf && !(await knowsMyPlace())) return;
    if ((leaf && leaf.removed === null) || secret() !== mine) return;
    retire();
    toast(placeEnded());
    $("#polls-join").hidden = false;
  }
  /** This voter's last ballot in the poll: { round, previous, secret } – `previous` its choices as cast. */
  async function myLast(p) {
    const m = await wasm();
    for (const { secret } of await keys()) {
      const { nullifier } = m.run("nullifier", { scope: p.scope, secret });
      const [raw, cast] = await Promise.all([D.read(V.at.ballot(p.n, nullifier)), D.read(V.at.lastCast(p.n, nullifier))]);
      if (!raw) continue;
      const { round, choices } = V.decodeStoredBallot(raw);
      return { round, previous: cast ? V.decodeChoices(cast) : choices, secret };
    }
    return { round: 0, previous: null, secret: null };
  }
  const myRound = async (p) => (await myLast(p)).round;

  // ------------------------------------------------------------ words
  /** The question of a poll; it is gone when the words of its petition were taken down. */
  const questionOf = (p) => p.question || t("The words of this petition were taken down");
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
    if (/not taken in/i.test(m)) return t("The network did not take this phone in. Only verified persons take part, and with a new phone you can join a day after the last time.");
    if (/not in the census/i.test(m)) return t("This poll opened before this phone took part. You can vote in the next one.");
    return t("That did not work. Try again.");
  }

  // ------------------------------------------------------------ polls
  /** The way to the petitions, where there is one. */
  const showDoor = (id) => { $(id).hidden = true; door.there().then((yes) => { $(id).hidden = !yes; }, () => {}); };
  async function paintPolls() {
    showDoor("#polls-petitions");
    const ul = $("#polls-list");
    $("#polls-join").hidden = !!secret() || !D.on();
    $("#polls-join-btn").onclick = join;
    lookForPlace().catch(() => { placeSeen = false; });
    $("#polls-pins").hidden = !(D.ready() && secret() && RULES.safePin && !stored("pins"));
    $("#polls-face").hidden = !(D.ready() && secret() && lookNeeded() && phoneCheckPossible() && !D.face());
    ul.replaceChildren();
    if (!D.on()) {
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
      const left = document.createElement("span");
      left.textContent = questionOf(p);
      const sub = Object.assign(document.createElement("span"), { className: "when", textContent: when(p) });
      left.append(sub);
      const right = Object.assign(document.createElement("span"), { className: "c" });
      ul.append(ui.row(() => { chosenPoll = p.n; go("poll"); }, left, right));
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
      // The chain counts the call even when it refuses to do it.
      if (!await D.waitFor(async () => !!(await leafOf(made.commitment)), 20)) throw new Error("not taken in");
      store.set("secret", made.secret);
      store.set("placed", String((await leafOf(made.commitment)).placed));
      toast(t("You take part in polls from now on."));
      // now, not at the first vote: then somebody may stand beside the voter
      if (RULES.safePin && !stored("pins")) { backTo = "polls"; return go("pins"); }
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
    $("#poll-question").textContent = questionOf(p);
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
    $("#poll-pin").hidden = true;
    $("#poll-pins").hidden = true;
    const open = now() < p.closes;
    $("#poll-vote").hidden = !open || !anyKey();
    if (!open) return paintResult(p, result);
    const type = p.max === 1 ? "radio" : "checkbox";
    p.options.forEach((text, i) => {
      const label = Object.assign(document.createElement("label"), { className: "choice" });
      const input = Object.assign(document.createElement("input"), { type, name: "poll-choice", value: String(i) });
      label.append(input, document.createTextNode(optionWords(text)));
      box.append(label);
    });
    if (p.max > 1) $("#poll-when").textContent += " · " + (p.min === p.max ? t("choose {n}", { n: p.max }) : t("choose {min} to {max}", { min: p.min, max: p.max }));
    if (!anyKey()) $("#poll-status").textContent = t("Take part in polls first (on the list of polls).");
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

  /** The answers of a petition's vote are the chain's own words: they follow the language. */
  const optionWords = (text) => (text === "Yes" ? t("Yes") : text === "No" ? t("No") : text);

  // The proposal and its research basis, if the poll has them. Text nodes
  // only; a web address becomes a link that opens outside the app.
  function paintText(text) {
    $("#poll-proposal").hidden = !text;
    if (!text) return;
    $("#poll-proposal-text").textContent = text.proposal || t("No proposal text: a plain question.");
    paintBasis($("#poll-basis"), text.basis);
  }
  function paintBasis(el, basis) {
    el.replaceChildren();
    if (!basis) return;
    const href = V.basisLink(basis);
    el.append(t("Research:") + " ");
    if (!href) return el.append(basis);
    el.append(Object.assign(document.createElement("a"), { href, textContent: basis, target: "_blank", rel: "noopener noreferrer" }));
  }

  // ------------------------------------------------------------ vote history
  let older = null; // the number below which the next page of history starts
  async function paintVotes(more = false) {
    const ul = $("#votes-list");
    const btn = $("#votes-more");
    if (!more) showDoor("#votes-petitions");
    btn.onclick = () => paintVotes(true);
    if (!more) { ul.replaceChildren(); older = null; }
    btn.hidden = true;
    const empty = (text) => ul.append(Object.assign(document.createElement("li"), { className: "empty", textContent: text }));
    if (!D.on()) return empty(t("Polls run on the test network. Connect in Settings."));
    let list = [];
    try {
      const below = older ?? (await nextPoll());
      list = await polls(below, 20);
      older = Math.max(0, below - 20);
    } catch { /* shown as empty */ }
    for (const p of list.filter((x) => now() >= x.closes)) {
      const left = document.createElement("span");
      left.textContent = questionOf(p);
      left.append(Object.assign(document.createElement("span"), { className: "when", textContent: historyLine(p) }));
      ul.append(ui.row(() => { chosenPoll = p.n; go("poll"); }, left));
    }
    if (!ul.children.length && older === 0) empty(t("No closed polls yet."));
    btn.hidden = older === 0;
  }
  function historyLine(p) {
    const o = V.outcome(p);
    if (!o) return when(p);
    const most = o.leader === null ? t("no single option ahead") : t("most votes: {option}", { option: optionWords(p.options[o.leader]) });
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
      row.append(c, document.createTextNode(optionWords(text)), bar);
      box.append(row);
    });
    box.append(Object.assign(document.createElement("p"), { className: "fine", textContent: t("{voters} of {census} took part.", { voters: p.voters, census: p.eligible }) }));
  }

  // ------------------------------------------------------------ the look into the camera
  // Asked for where the network checks documents, and wherever this phone
  // holds a face print; a network with the test check only has no faces.
  const lookNeeded = () => RULES.faceCheck && (!!D.current().documents || (D.current().checks ?? []).includes("document") || !!D.face());
  // `at`: the screen it happens on; its picture is #<at>-cam, its way to the
  // check of the passport #<at>-passport.
  async function look(say, at) {
    const video = $(`#${at}-video`);
    let stream = null;
    const signal = task.run(at, () => closeCamera(stream));
    try {
      return await lookIntoCamera({
        kept: D.face(), rules: RULES.look, service: D.current().service, video, say, signal,
        camera: async () => {
          stream = await openCamera(video);
          if (signal.aborted) return closeCamera(stream);
          $(`#${at}-cam`).hidden = false;
        },
      });
    } catch (e) {
      throw signal.aborted ? new Left() : e;
    } finally {
      closeCamera(stream);
      $(`#${at}-cam`).hidden = true;
      if (!signal.aborted) task.stop();
    }
  }
  /** Whether the voter may vote now; says what to do if not. */
  async function opened(say, at = "poll") {
    const { open, why, passport } = await gate({
      t, needed: lookNeeded(), onPhone: phoneCheckPossible(), checked: D.checkedWithin(RULES.faceFresh), kept: D.face(), look: () => look(say, at),
    });
    if (!open) say(why);
    $(`#${at}-passport`).hidden = !passport;
    return open;
  }
  const passport = () => bus.emit("verify.for", { account: D.account(), name: null, box: null });
  $("#poll-passport").addEventListener("click", passport);
  $("#polls-face-btn").addEventListener("click", passport);

  // ------------------------------------------------------------ the two PINs
  const stored = (name) => { try { return JSON.parse(store.get(name)); } catch { return null; } };
  const pinShape = (pin) => new RegExp(`^\\d{${RULES.pinDigits}}$`).test(pin);
  const kept = { get: stored, set: (name, value) => store.set(name, JSON.stringify(value)) };
  /** What `pin` opens, or null after saying why not. Both PINs say nothing. */
  async function tryPin(pin, say) {
    const { opened, until } = await P.tryPin(kept, pin, now, RULES);
    if (until) say(t("Too many wrong PINs. Try again at {time}.", { time: new Date(until * 1000).toLocaleTimeString(W.locale, { hour: "2-digit", minute: "2-digit" }) }));
    else if (!opened) say(t("That is neither of your two PINs."));
    return opened ?? null;
  }
  /** Asks for a PIN until one of the two is typed; ends with the screen. */
  function askPin(say) {
    const form = $("#poll-pin"), input = $("#poll-pin-in");
    input.maxLength = RULES.pinDigits;
    input.value = "";
    form.hidden = false;
    say("");
    input.focus();
    return new Promise((resolve, reject) => {
      const signal = task.run("poll");
      signal.addEventListener("abort", () => reject(new Left()), { once: true });
      let looking = false;
      form.onsubmit = async (e) => {
        e.preventDefault();
        if (looking) return;
        looking = true;
        const pin = input.value;
        input.value = "";
        const opened = await tryPin(pin, say).catch(reject);
        looking = false;
        if (opened) resolve(opened);
      };
    }).finally(() => {
      form.onsubmit = null;
      form.hidden = true;
      input.value = "";
    });
  }

  let forgotten = false; // both: a full check of the passport lets the person choose anew
  let backTo = null;
  const canReset = () => !D.on() ? false : !lookNeeded() || D.checkedWithin(RULES.faceFresh);
  function paintPins() {
    $("#pins-form").reset();
    for (const id of ["#pins-now-in", "#pins-voting", "#pins-voting-2", "#pins-safe", "#pins-safe-2"]) $(id).maxLength = RULES.pinDigits;
    const first = !stored("pins");
    // before joining there is no vote to guard, and nobody else shall choose
    $("#pins-form").hidden = !secret();
    $("#pins-later").hidden = !!secret();
    if (forgotten && !canReset()) forgotten = false;
    $("#pins-now").hidden = first || forgotten;
    $("#pins-forgot").hidden = first || forgotten || !secret();
    $("#pins-status").textContent = t("Each PIN has {n} digits.", { n: RULES.pinDigits });
  }
  $("#pins-forgot").addEventListener("click", () => {
    forgotten = true;
    if (canReset()) return paintPins();
    toast(t("Check your passport on this phone, then come back here and choose new PINs."));
    passport();
  });
  $("#pins-form").addEventListener("submit", async (e) => {
    e.preventDefault();
    const say = (text) => { $("#pins-status").textContent = text; };
    say("");
    const value = (id) => $(id).value;
    const [voting, safe] = [value("#pins-voting"), value("#pins-safe")];
    if (!pinShape(voting) || !pinShape(safe)) return say(t("Each PIN has {n} digits.", { n: RULES.pinDigits }));
    if (voting !== value("#pins-voting-2") || safe !== value("#pins-safe-2")) return say(t("A PIN and its repetition differ. Type them again."));
    if (voting === safe) return say(t("The two PINs must differ."));
    if (forgotten && !canReset()) { paintPins(); return say(t("Your passport check was too long ago. Check it once more.")); }
    const button = $("#pins-form button");
    button.disabled = true;
    try {
      let opened = null;
      if (stored("pins") && !forgotten) {
        opened = await tryPin(value("#pins-now-in"), say);
        if (!opened) return;
        // The same digits again would leave old PINs open, one of them
        // perhaps no longer counting, and nothing would tell the voter.
        const now = stored("pins");
        if ((await P.openPin(now, voting)) || (await P.openPin(now, safe))) return say(t("Choose PINs you do not have now."));
      }
      store.set("pins", JSON.stringify(await P.newPins(opened, voting, safe)));
      if (forgotten) { D.useCheck(); store.del("wrong"); }
      forgotten = false;
      toast(t("Your PINs are set."));
      const to = backTo ?? "you";
      backTo = null;
      go(to, true);
    } finally {
      button.disabled = false;
    }
  });
  $("#poll-pins").addEventListener("click", () => { backTo = "poll"; });
  $("#polls-pins-btn").addEventListener("click", () => { backTo = "polls"; go("pins"); });
  // Whoever leaves the network leaves the right to vote behind: a new account
  // on this phone must not find the voter's secret, nor choose its PINs.
  bus.on("core.network.left", () => {
    for (const name of ["secret", "pins", "wrong", "hints", "secrets.before", "placed", "petitions", "ending"]) store.del(name);
    asked = 0;
    forgotten = false;
  });

  // ------------------------------------------------------------ the hint to vote again
  let asked = 0; // when the polls were last read for the news
  let started = now();
  let away = null; // since when the app is in the background
  let hinted = null; // the poll whose hint this start of the app shows, and until when
  const network = () => D.current()?.audience ?? null;
  const hints = () => H.listOf(store.get("hints"), network());
  const keepHints = (list) => store.set("hints", H.textOf(list, network()));
  function paintHint() {
    if (hinted && (now() >= hinted.closes || hinted.network !== network())) hinted = null;
    if (!hinted && D.ready()) {
      const list = hints();
      const poll = H.due(list, now(), started);
      if (poll !== null) {
        hinted = { poll, closes: list[poll].closes, network: network() };
        keepHints(H.without(list, poll, now()));
      }
    }
    core.news("hint", hinted ? {
      // Safety: seen at once, on the card; the hint comes only once.
      kind: "safety", tag: hinted.poll, quiet: true, until: hinted.closes * 1000, title: t("Only you see this"),
      text: t("If anyone watched you vote, you can vote again now – nobody can see whether you did."),
      do: [{ label: t("See the poll"), run: () => { chosenPoll = hinted.poll; hintDone(); go("poll"); } }, { label: t("All is well"), run: hintDone }],
    } : null);
  }
  const hintDone = () => { hinted = null; paintHint(); };
  bus.on("core.look", paintHint);

  // ------------------------------------------------------------ a poll that ends soon
  // Said to everybody who may vote, whether they voted or not: the news never
  // shows what this phone knows about a vote. "Not now" lasts for this poll.
  async function paintEnding() {
    if (!D.ready() || !secret()) return core.news("ending", null);
    if (Date.now() - asked < 600000) return;
    asked = Date.now();
    const seen = store.get("ending");
    const p = (await polls()).filter((p) => now() < p.closes && String(p.n) !== seen).sort((a, b) => a.closes - b.closes)[0];
    const done = () => { store.set("ending", String(p.n)); core.news("ending", null); };
    core.news("ending", p ? {
      kind: "vote", tag: p.n, ends: p.closes * 1000, title: questionOf(p), text: when(p),
      do: [{ label: t("See the poll"), run: () => { chosenPoll = p.n; go("poll"); } }, { label: t("Not now"), run: done }],
    } : null);
  }
  bus.on("core.look", () => paintEnding().catch(() => { asked = 0; }));
  bus.on("core.look", () => tellTrustee().catch((e) => console.warn("trustee", e)));
  document.addEventListener("visibilitychange", () => {
    if (document.hidden) { away = now(); return; }
    // Phones keep the app in memory for days: coming back counts as a start.
    if (away !== null && now() - away >= H.AWAY) { started = now(); paintHint(); }
    away = null;
  });

  /** The random wait before something goes out; `btn`, or leaving the app, ends it. */
  async function wait(btn) {
    btn.hidden = false;
    await new Promise((resolve) => {
      const timer = setTimeout(resolve, Math.random() * RULES.sendDelay * 1000);
      const sendNow = () => { clearTimeout(timer); document.removeEventListener("visibilitychange", hidden); resolve(); };
      const hidden = () => { if (document.hidden) sendNow(); };
      document.addEventListener("visibilitychange", hidden);
      btn.onclick = sendNow;
    });
    btn.hidden = true;
  }

  async function vote(p, round) {
    const chosen = Array.from(document.querySelectorAll('input[name="poll-choice"]'), (i) => i.checked);
    const count = chosen.filter(Boolean).length;
    if (count < p.min || count > p.max) return toast(p.max === 1 ? t("Choose one.") : t("Choose {min} to {max}.", { min: p.min, max: p.max }));
    const btn = $("#poll-vote");
    const status = $("#poll-status");
    // What is sealed is what the screen shows: no change until it is out.
    const inputs = document.querySelectorAll('input[name="poll-choice"]');
    const frozen = (on) => { btn.disabled = on; for (const i of inputs) i.disabled = on; };
    frozen(true);
    $("#poll-passport").hidden = true;
    $("#poll-pins").hidden = true;
    const say = (text) => { status.textContent = text; };
    try {
      if (RULES.safePin && !stored("pins")) {
        $("#poll-pins").hidden = false;
        return say(t("Choose your two voting PINs first: one that counts, and a safe one."));
      }
      if (!(await opened(say))) return;
      const pin = RULES.safePin ? await askPin(say) : { counts: true };
      D.useCheck(); // a passport check opens this vote, not a choice of new PINs besides
      status.textContent = t("Sealing your vote…");
      const m = await withKey();
      const leaves = await census(p);
      const last = await myLast(p);
      round = last.round;
      // the key this poll knows: an earlier one, if it opened before this phone joined anew
      const mine = last.secret ?? (await keys()).find((k) => leaves.includes(k.commitment))?.secret ?? (await keys())[0].secret;
      const made = m.run("ballot", {
        poll: p.n, context: V.contextOf(p), leaves, secret: mine, chosen, keep: !pin.counts, round: round + 1, previous: last.previous, random: randomHex(32),
      });
      // A random wait, so that the moment does not point to this phone.
      // Leaving the app sends at once: a vote never stays behind.
      status.textContent = t("Your vote is sealed. It goes out within minutes – keep this screen open.");
      await wait($("#poll-now"));
      status.textContent = t("Sending…");
      await D.submitBare(Uint8Array.from(made.call.match(/../g), (h) => parseInt(h, 16)));
      // Only while the vote can still be changed.
      if (round < RULES.maxRevotes) keepHints(H.planned(hints(), p.n, now(), p.closes, RULES.revoteHintWithin, Math.random()));
      const inBlock = await D.waitFor(async () => (await myRound(p)) > round, 60);
      status.textContent = inBlock
        ? t("Your vote is in. You can change it until {day}.", { day: date(p.closes) })
        : t("Sent. The network has not shown it yet – look again in a minute.");
      btn.textContent = t("Change my vote");
    } catch (e) {
      if (e instanceof Left) return;
      if (/not in the census/i.test(String(e?.message ?? e)) && await left().catch(() => false)) {
        retire();
        return say(placeEnded());
      }
      status.textContent = words(e);
    } finally {
      frozen(false);
    }
  }

  const { paint: paintTrustee, tell: tellTrustee } = installTrustee(core, wasm);
  const door = installPetition(core, {
    withKey, keys, pages, opened, passport, wait, paintBasis,
    showPoll: (n) => { chosenPoll = n; go("poll"); },
  });

  const paintRatings = installRatings(core, { withKey, keys, pages, opened, passport, wait, words });

  return {
    render: { ratings: paintRatings, polls: paintPolls, poll: paintPoll, votes: () => paintVotes(), pins: paintPins, trustee: paintTrustee, ...door.screens },
    filled: { vote: () => D.on() },
  };
}
