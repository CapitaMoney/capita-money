// SPDX-License-Identifier: AGPL-3.0-only
// The petition door (rule 22, ADR 0131): a member opens a petition, members
// sign it, and with enough signatures it is discussed, checked against law
// and research, written as a proposal and put to a secret vote.
//
// Who opened or signed is never public. The phone proves "a verified member
// on this list, once" with the secret of the ballot, and sends without
// signer after a random wait, as with a vote. Needs a look into the camera
// like a vote (ADR 0053).
//
// The door shows only on the list of polls, and only where the network has
// it open (`petition.on`): never on the home screen.
import * as V from "./chain.js";
import { RULES } from "./rules.js";
import { TOPICS } from "./topics.js";
import { randomHex } from "./wasm.js";
import { Left } from "../../native/unlock.js";

export const html = `
  <section class="screen" data-screen="petitions">
    <button class="back" data-back aria-label="Back">‹</button>
    <h2>Petitions</h2>
    <p class="fine">With enough signatures a petition is discussed, checked against law and research, and put to a secret vote. Nobody sees who opened or signed it.</p>
    <ul class="list pick" id="petitions-list"></ul>
    <button class="link" id="petitions-more" hidden>Older petitions</button>
    <button class="btn" id="petitions-new" data-go="petition-new" data-lock="petition" hidden>Start a petition</button>
  </section>
  <section class="screen" data-screen="petition">
    <button class="back" data-back aria-label="Back">‹</button>
    <h2 id="petition-title"></h2>
    <p class="fine" id="petition-topic"></p>
    <p id="petition-text"></p>
    <p class="card" id="petition-stage"></p>
    <div class="cam" id="petition-cam" hidden><video id="petition-video" playsinline muted></video></div>
    <button class="btn primary" id="petition-sign" data-lock="petition" hidden>Sign</button>
    <p class="sub" id="petition-status" role="status"></p>
    <button class="btn" id="petition-passport" hidden>Check my passport</button>
    <button class="link fine" id="petition-now" hidden>Send now</button>
    <div class="vote-proposal" id="petition-report" hidden>
      <p class="label">Law and research</p>
      <p id="petition-findings"></p>
      <p id="petition-report-text"></p>
      <p class="fine" id="petition-basis"></p>
    </div>
    <div class="vote-proposal" id="petition-proposal" hidden>
      <p class="label">Proposal</p>
      <p id="petition-proposal-text"></p>
    </div>
    <button class="btn" id="petition-poll" hidden>See the poll</button>
    <p class="label">So far</p>
    <ul class="list" id="petition-steps"></ul>
    <p class="fine">Test network: no rule changes by itself.</p>
  </section>
  <section class="screen" data-screen="petition-new">
    <button class="back" data-back aria-label="Back">‹</button>
    <h2>Start a petition</h2>
    <p class="fine">Your name stays out of it. The words are public and stay: write nothing about private persons, and nothing that shows who you are. You can start one petition a month.</p>
    <form id="petition-form" autocomplete="off">
      <div class="fields"><label class="label" for="petition-new-topic">What it is about</label>
      <select id="petition-new-topic" class="field small"></select></div>
      <p class="fine" id="petition-new-hint"></p>
      <div class="fields"><label class="label" for="petition-new-title">What should change, in one sentence</label>
      <input id="petition-new-title" class="field small" required></div>
      <div class="fields"><label class="label" for="petition-new-text">Why</label>
      <textarea id="petition-new-text" class="field small" rows="6" required></textarea></div>
      <div class="cam" id="petition-new-cam" hidden><video id="petition-new-video" playsinline muted></video></div>
      <button class="btn primary" id="petition-new-send">Start the petition</button>
    </form>
    <p class="sub" id="petition-new-status" role="status"></p>
    <button class="btn" id="petition-new-passport" hidden>Check my passport</button>
    <button class="link fine" id="petition-new-now" hidden>Send now</button>
  </section>`;

/** The title of a topic, translated; one this version of the app does not know shows its id. */
export const topicTitle = (id, t) => (Object.hasOwn(TOPICS, id) ? t(TOPICS[id]) : id);

/** Length as the chain counts it: bytes, not letters. */
export const bytesOf = (text) => new TextEncoder().encode(text).length;

/** Whether a petition can still be signed. */
export const signable = (p, now) => p.stage.name === "collecting" && now < p.until;

/**
 * Where a petition stands, in one or two sentences. `day(secs)`: a date in
 * the reader's language. Past times say what the chain does next, or did.
 */
export function stageWords(p, now, t, day) {
  const until = { day: day(p.until) };
  const votes = p.counts ? { yes: p.counts[0], no: p.counts[1] } : null;
  switch (p.stage.name) {
    case "collecting": {
      const n = { n: p.signatures, needed: p.needed };
      if (now < p.until) return t("{n} of {needed} signatures. Open until {day}.", { ...n, ...until });
      if (p.signatures < p.needed) return t("Closed {day}: {n} of {needed} signatures. Not enough to go on.", { ...n, ...until });
      return t("Closed {day} with {n} signatures. Of several petitions on a topic, the one with the most goes on.", { ...n, ...until });
    }
    case "discussion": return t("Enough signatures. Members discuss it until at least {day}.", until);
    case "research": return t("Law and research are being checked, until {day} at the latest.", until);
    case "report": return t("The report is public until at least {day}. Then the proposal is written.", until);
    case "writing": return t("The proposal is being written, until {day} at the latest.", until);
    case "proposal": return t("The proposal is public. The vote opens after {day}.", until);
    case "vote": return t("The secret vote is open or being counted.");
    case "accepted": return t("Accepted: {yes} yes, {no} no. The rule changes only when its keeper changes it, in public.", votes);
    case "rejected": return t("Not accepted: {yes} yes, {no} no. Nothing changes.", votes);
    case "noQuorum": return t("Too few people voted: {yes} yes, {no} no. Nothing changes.", votes);
    case "uncounted": return t("The votes were not counted in time. Nothing changes, and a new petition may start.");
    case "notSupported": return t("It ended after the check of law and research.");
    case "unanswered": return t("It got no answer in time. A new petition may start.");
    case "takenDown": return t("It was taken down.");
    default: return "";
  }
}

/** A step of the public record, in two or three words. */
export function stepWords(stage, t) {
  switch (stage.name) {
    case "collecting": return t("Opened");
    case "discussion": return t("Discussion");
    case "research": return t("Check of law and research");
    case "report": return t("Report");
    case "writing": return t("Proposal being written");
    case "proposal": return t("Proposal");
    case "vote": return t("Secret vote");
    case "accepted": return t("Accepted");
    case "rejected": return t("Not accepted");
    case "noQuorum": return t("Too few votes");
    case "uncounted": return t("Not counted");
    case "notSupported": return t("Ended by the check");
    case "unanswered": return t("No answer in time");
    case "takenDown": return t("Taken down");
    default: return "";
  }
}

/** Why no petition can start on a topic now; "" if one can. */
export function topicHint(state, now, t, day) {
  if (!state) return "";
  if (state.running !== null) return t("A petition on this topic is on its way already.");
  if (now < state.restsUntil) return t("There was a petition on this topic. The next one can start on {day}.", { day: day(state.restsUntil) });
  if (!state.round) return "";
  if (now >= state.round.until || now >= state.round.from + RULES.petition.companions) return t("Petitions on this topic are collecting signatures. The next one can start after {day}.", { day: day(state.round.until) });
  return t("Another petition on this topic is collecting signatures. The one with the most goes on.");
}

/** What the report found, in one sentence. */
export function findings(r, t) {
  if (!r.lawful) return t("Not lawful.");
  return r.supported ? t("Lawful. Research supports it.") : t("Lawful. Research does not support it.");
}

/**
 * The screens. `help` is what the feature's polls already have: { withKey,
 * keys, pages, opened, passport, wait, paintBasis, showPoll }.
 */
export function installPetition(core, help) {
  const { go, store, ui, words: W, device: D } = core;
  const t = W.t;
  const $ = (sel) => document.querySelector(sel);
  const now = () => Math.floor(Date.now() / 1000);
  const day = (secs) => new Date(secs * 1000).toLocaleDateString(W.locale, { day: "numeric", month: "long", year: "numeric" });
  const u32 = (raw) => (raw ? new DataView(raw.buffer, raw.byteOffset).getUint32(0, true) : 0);
  const bytes = (h) => Uint8Array.from(h.match(/../g), (x) => parseInt(x, 16));
  const read = async (key, decode) => { const raw = await D.read(key); return raw ? decode(raw) : null; };
  let chosen = null; // the petition the screen shows

  // ------------------------------------------------------------ reading
  const next = async () => u32(await D.read(V.petitionAt.next()));
  const petition = (n) => read(V.petitionAt.petition(n), V.decodePetition);
  const wordsOf = (n) => read(V.petitionAt.words(n), V.decodeWords);
  /** The roll of now with its number, or null: then nobody can start one. */
  async function rollNow() {
    const n = u32(await D.read(V.petitionAt.nextRoll()));
    if (!n) return null;
    const roll = await read(V.petitionAt.roll(n - 1), V.decodeRoll);
    return roll && now() < roll.until ? { n: n - 1, ...roll } : null;
  }
  /** Whether this network has the door: a list to sign with, or petitions of before. */
  const there = async () => D.ready() && ((await rollNow()) !== null || (await next()) > 0);
  const titleOf = (w) => w?.title ?? t("The words of this petition were taken down");

  /** The leaves of a roll, and the key of this phone on it (null: on none). */
  async function mine(roll) {
    const leaves = V.censusOf(roll, await help.pages(roll.censusSize));
    return { leaves, key: (await help.keys()).find((k) => leaves.includes(k.commitment)) ?? null };
  }
  const genesis = () => String(D.current()?.audience ?? "").replace(/^0x/, "");
  /**
   * What this phone signed and started on this network. Kept here: to ask the
   * node for the own mark would tell it whose mark that is, before and
   * without a signature.
   */
  function mineDone() {
    let kept = null;
    try { kept = JSON.parse(store.get("petitions")); } catch { /* none */ }
    return kept?.network === genesis() ? kept : { network: genesis(), signed: [], started: [] };
  }
  function keepDone(what, number) {
    const done = mineDone();
    if (!done[what].includes(number)) done[what].push(number);
    store.set("petitions", JSON.stringify(done));
  }

  // ------------------------------------------------------------ words
  /** The chain's number for why it did not take something. */
  const refused = (e) => /Custom error: (\d+)/.exec(`${e?.data ?? ""} ${e?.message ?? e}`)?.[1];
  function wordsFor(e) {
    const code = refused(e);
    if (code === "50") return t("That is not possible any more. Look at the list again.");
    if (code === "51") return t("You did that already.");
    if (code === "53") return t("The network did not take these words. Make them shorter.");
    return t("That did not work. Try again.");
  }
  const outside = () => t("This phone is not on the list of members who can sign here. A new list is made every month; whoever takes part in polls by then is on it.");

  // ------------------------------------------------------------ the list
  let older = null;
  async function paintList(more = false) {
    const ul = $("#petitions-list"), btn = $("#petitions-more");
    btn.onclick = () => paintList(true);
    if (!more) { ul.replaceChildren(); older = null; }
    btn.hidden = true;
    const empty = (text) => ul.append(Object.assign(document.createElement("li"), { className: "empty", textContent: text }));
    if (!D.ready()) { $("#petitions-new").hidden = true; return empty(t("Polls run on the test network. Connect in Settings.")); }
    if (!more) rollNow().then((r) => { $("#petitions-new").hidden = !r || !store.get("secret"); }, () => {});
    try {
      const below = older ?? (await next());
      for (let n = below - 1; n >= 0 && n >= below - 20; n--) {
        const [p, w] = await Promise.all([petition(n), wordsOf(n)]);
        if (!p) continue;
        const left = Object.assign(document.createElement("span"), { textContent: titleOf(w) });
        left.append(Object.assign(document.createElement("span"), { className: "when", textContent: stageWords(p, now(), t, day) }));
        ul.append(ui.row(() => { chosen = n; go("petition"); }, left));
      }
      older = Math.max(0, below - 20);
    } catch {
      if (!ul.children.length) return empty(t("That did not work. Try again."));
    }
    if (!ul.children.length) empty(t("No petitions yet."));
    btn.hidden = !older;
  }

  // ------------------------------------------------------------ one petition
  async function paintOne() {
    const n = chosen;
    const got = n === null ? null : await Promise.all([
      petition(n), wordsOf(n), read(V.petitionAt.report(n), V.decodeReport), read(V.petitionAt.proposal(n), V.decodeText),
      read(V.petitionAt.removed(n), V.decodeRemoved),
    ]).catch(() => null);
    if (n !== chosen) return;
    if (!got?.[0]) return go("petitions", true);
    const [p, w, report, proposal, removed] = got;
    $("#petition-title").textContent = titleOf(w);
    $("#petition-topic").textContent = topicTitle(p.topic, t) + " · " + (p.core ? t("core rule: higher hurdles") : t("ordinary rule"));
    $("#petition-text").textContent = w ? w.text
      : removed?.reason === "privatePerson" ? t("They showed a private person.") : t("They broke the law.");
    $("#petition-stage").textContent = stageWords(p, now(), t, day);
    for (const id of ["cam", "passport", "now", "sign"]) $(`#petition-${id}`).hidden = true;
    $("#petition-status").textContent = "";
    $("#petition-report").hidden = !report;
    if (report) {
      $("#petition-findings").textContent = findings(report, t);
      $("#petition-report-text").textContent = report.text;
      help.paintBasis($("#petition-basis"), report.basis);
    }
    $("#petition-proposal").hidden = proposal === null;
    $("#petition-proposal-text").textContent = proposal ?? "";
    const vote = p.steps.map((s) => s.stage).find((s) => s.name === "vote");
    $("#petition-poll").hidden = !vote;
    $("#petition-poll").onclick = () => help.showPoll(vote.poll);
    $("#petition-steps").replaceChildren(...p.steps.map(({ stage, at }) => {
      const li = Object.assign(document.createElement("li"), { textContent: stepWords(stage, t) });
      li.append(Object.assign(document.createElement("span"), { className: "when", textContent: day(at) }));
      return li;
    }));
    if (!w || !signable(p, now())) return;
    const say = (text) => { if (chosen === n) $("#petition-status").textContent = text; };
    if (!store.get("secret")) return say(t("Take part in polls first (on the list of polls)."));
    if (mineDone().signed.includes(n)) return say(t("You signed. Only you can see that."));
    $("#petition-sign").hidden = false;
    $("#petition-sign").onclick = () => sign(n, p, say);
  }

  /** Proves, waits, sends; answers whether the network showed it. */
  async function send(request, number, what, { say, now: nowBtn }) {
    const m = await help.withKey();
    const made = m.run("petition", { genesis: genesis(), number, random: randomHex(32), ...request });
    say(t("Ready. It goes out within minutes, so that the moment does not point to you – keep this screen open."));
    await help.wait(nowBtn);
    say(t("Sending…"));
    // The node this goes through sees the mark now anyway: it may be asked for it.
    const at = V.petitionAt[what === "signed" ? "signer" : "opener"](number, made.nullifier);
    try {
      await D.submitBare(bytes(made.call));
    } catch (e) {
      if (refused(e) === "51") keepDone(what, number); // done before this phone kept it
      throw e;
    }
    const shown = await D.waitFor(async () => !!(await D.read(at)), 60);
    if (shown) keepDone(what, number);
    return shown;
  }

  async function sign(n, p, say) {
    const btn = $("#petition-sign");
    btn.disabled = true;
    try {
      const roll = await read(V.petitionAt.roll(p.roll), V.decodeRoll);
      const { leaves, key } = await mine(roll);
      if (!key) return say(outside());
      if (!(await help.opened(say, "petition"))) return;
      D.useCheck(); // as with a vote: a passport check opens one thing
      const shown = await send(
        { kind: "sign", root: roll.root, leaves, secret: key.secret }, n,
        "signed", { say, now: $("#petition-now") },
      );
      if (chosen !== n) return;
      if (!shown) return say(t("Sent. The network has not shown it yet – look again in a minute."));
      await paintOne();
    } catch (e) {
      if (!(e instanceof Left)) say(wordsFor(e));
    } finally {
      btn.disabled = false;
    }
  }

  // ------------------------------------------------------------ a new one
  const topicOf = () => $("#petition-new-topic").value;
  async function paintHint() {
    const topic = topicOf();
    const state = topic && D.ready() ? await read(V.petitionAt.topic(topic), V.decodeTopicState).catch(() => null) : null;
    if (topicOf() === topic) $("#petition-new-hint").textContent = topicHint(state, now(), t, day);
  }
  function paintNew() {
    const select = $("#petition-new-topic");
    if (!select.options.length) {
      const ids = Object.keys(TOPICS).filter((id) => id !== "new")
        .sort((a, b) => topicTitle(a, t).localeCompare(topicTitle(b, t), W.locale));
      select.append(new Option(t("Choose"), ""), ...[...ids, "new"].map((id) => new Option(topicTitle(id, t), id)));
      select.onchange = paintHint;
    }
    for (const id of ["cam", "passport", "now"]) $(`#petition-new-${id}`).hidden = true;
    $("#petition-new-status").textContent = "";
    paintHint();
  }
  $("#petition-new-passport").addEventListener("click", help.passport);
  $("#petition-passport").addEventListener("click", help.passport);
  $("#petition-form").addEventListener("submit", async (e) => {
    e.preventDefault();
    const say = (text) => { $("#petition-new-status").textContent = text; };
    const topic = topicOf(), title = $("#petition-new-title").value.trim(), text = $("#petition-new-text").value.trim();
    if (!topic) return say(t("Choose what it is about."));
    if (!title || !text) return say(t("Write what should change, and why."));
    if (bytesOf(title) > RULES.petition.maxTitle) return say(t("The sentence is too long: shorten it by about {n} letters.", { n: bytesOf(title) - RULES.petition.maxTitle }));
    if (bytesOf(text) > RULES.petition.maxText) return say(t("The reasons are too long: shorten them by about {n} letters.", { n: bytesOf(text) - RULES.petition.maxText }));
    const fields = $("#petition-form").elements;
    const frozen = (on) => { for (const f of fields) f.disabled = on; };
    frozen(true);
    try {
      const roll = await rollNow();
      if (!roll) return say(t("That is not possible any more. Look at the list again."));
      const { leaves, key } = await mine(roll);
      if (!key) return say(outside());
      if (mineDone().started.includes(roll.n)) return say(t("You started a petition this month. The next one can start after {day}.", { day: day(roll.until) }));
      if (!(await help.opened(say, "petition-new"))) return;
      D.useCheck();
      const before = await next();
      const shown = await send(
        { kind: "open", root: roll.root, leaves, secret: key.secret, topic, title, text }, roll.n,
        "started", { say, now: $("#petition-new-now") },
      );
      if (!shown) return say(t("Sent. The network has not shown it yet – look again in a minute."));
      $("#petition-form").reset();
      say(t("Your petition is open. Sign it like everybody else."));
      if (location.hash !== "#petition-new") return;
      const after = await next();
      for (let n = before; n < after; n++) {
        const w = await wordsOf(n);
        if (w?.title === title && w.text === text) { chosen = n; return go("petition", true); }
      }
      go("petitions", true);
    } catch (err) {
      if (!(err instanceof Left)) say(wordsFor(err));
    } finally {
      frozen(false);
    }
  });

  return { there, screens: { petitions: () => paintList(), petition: paintOne, "petition-new": paintNew } };
}
