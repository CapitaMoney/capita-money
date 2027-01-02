// SPDX-License-Identifier: AGPL-3.0-only
// The trustee's screen of the voting feature (ADR 0035): a trustee's steps
// in its councils – join, deal, check the shares (and complain), answer the
// complaints against its own deal, end a step whose time is over, count a
// closed poll or the answers of a jury (ADR 0196). Replaces the command line tool and polkadot.js for trustees;
// the tool stays (tools/ballot-trustee).
//
// Every step is the tool's own code: the screen reads what the step needs
// from the chain and hands it to the WebAssembly module ("trustee"
// operation, crates/capita-ballot-wasm), which answers the secrets to keep
// and the call to send. The call goes out for this device's account
// (device.act): the trustee is the account the council names.
//
// The trustee's secrets – the box secret, the shares it dealt until the key
// stands, its share of the election key – stay on this device, under the
// feature's own prefix ("voting.trustee.<network>.<council>"). Test
// networks only (stage 2): no backup, no second device.
import * as V from "./chain.js";
import * as Q from "../../chain/deciders.js";
import { hex } from "../../chain/keys.js";
import { randomHex } from "./wasm.js";
import { RULES } from "./rules.js";

export const html = `
  <section class="screen" data-screen="trustee">
    <button class="back" data-back aria-label="Back">‹</button>
    <h2>Trustee</h2>
    <p class="fine">Trustees make the key that seals the votes, and count the closed polls together. No trustee alone can open a vote; the network checks every step, and whoever cheats or stays away is left out.</p>
    <div id="trustee-councils"></div>
    <p class="sub" id="trustee-status" role="status"></p>
    <p class="fine">Test network. Your trustee secrets stay on this device.</p>
  </section>`;

/** Juries a trustee's phone looks through. */
const MOST_JURIES = 200;

/** The council's state in words (the screen puts them into the language). */
export const STEP = Object.freeze({
  joining: "Making the key · step 1 of 4: joining",
  dealing: "Making the key · step 2 of 4: dealing",
  checking: "Making the key · step 3 of 4: checking",
  answering: "Making the key · step 4 of 4: answering complaints",
  ready: "The key stands",
  failed: "Failed: too few trustees left",
});

/** A trustee's fault in words (the screen puts them into the language). */
export const FAULT = Object.freeze({
  noBoxKey: "did not join in time",
  noDeal: "did not deal in time",
  noAnswer: "left a complaint unanswered",
  wrongAnswer: "answered a complaint with a wrong share",
  wrongDecryption: "sent a false count",
});

/** The texts as written, with `vars` put in (the screen passes core.words.t). */
const english = (text, vars) => text.replace(/\{(\w+)\}/g, (all, k) => (vars && Object.hasOwn(vars, k) ? String(vars[k]) : all));

/** Words for a trustee's fault; `t` the app's language. */
export const faultWords = (f, t = english) => t(FAULT[f.kind]) + (f.kind === "wrongDecryption" ? " " + t("(poll {poll})", { poll: f.poll }) : "");

/**
 * What a trustee can do now, in one council: the step's action (or none)
 * and whether anyone may end the step. `c` the council, `j` the trustee's
 * number, `mine` its kept secrets (or null), `against` the complaints
 * against its deal, `now` the chain's clock; `t` the app's language.
 */
export function nextStep(c, j, mine, against, now, t = english) {
  const slot = j - 1;
  const closable = !["ready", "failed"].includes(c.state) && now >= c.stepEnds;
  if (c.out[slot]) return { action: null, closable, why: t("You were left out: you {fault}.", { fault: faultWords(c.out[slot], t) }) };
  const step = (action, label) => ({ action, label, closable });
  switch (c.state) {
    case "joining":
      if (c.boxKeys[slot]) return { action: null, closable, why: t("You joined. Waiting for the others.") };
      return step("join", mine?.joinCall ? t("Send my joining again") : t("Join"));
    case "dealing":
      if (!mine) return { action: null, closable, why: t("This device does not hold your trustee secrets.") };
      if (c.dealt[slot]) return { action: null, closable, why: t("You dealt. Waiting for the others.") };
      return step("deal", t("Deal my shares"));
    case "checking":
      if (!mine) return { action: null, closable, why: t("This device does not hold your trustee secrets.") };
      if (c.checked[slot]) return { action: null, closable, why: t("You checked. Waiting for the others.") };
      return step("check", t("Check my shares"));
    case "answering": {
      const open = against.filter((k) => !k.answered).length;
      if (!open) return { action: null, closable, why: t("Nothing to answer. Waiting for the others.") };
      if (!mine) {
        return { action: null, closable, why: open > 1
          ? t("{n} complaints against your deal – this device does not hold your trustee secrets.", { n: open })
          : t("1 complaint against your deal – this device does not hold your trustee secrets.") };
      }
      return step("answer", open > 1 ? t("Answer {n} complaints", { n: open }) : t("Answer 1 complaint"));
    }
    case "ready":
      return { action: null, closable: false, why: mine ? "" : t("This device does not hold your trustee secrets.") };
    default:
      return { action: null, closable: false, why: "" };
  }
}

/** Installs the screen; `wasm` opens the module. Answers { paint (its render function), tell (says in News what there is to count) }. */
export function installTrustee(core, wasm) {
  const { toast, store, news, words: W, device: D } = core;
  const t = W.t;
  const $ = (sel) => document.querySelector(sel);
  const net = () => (D.current()?.audience ?? "").replace(/^0x/, "").slice(0, 16);
  const keyOf = (n) => `trustee.${net()}.${n}`;
  const load = (n) => { try { return JSON.parse(store.get(keyOf(n)) ?? "null"); } catch { return null; } };
  const keep = (n, value) => store.set(keyOf(n), JSON.stringify(value));
  const bytes = (h) => Uint8Array.from(h.match(/../g), (x) => parseInt(x, 16));
  const u32 = (raw) => (raw ? new DataView(raw.buffer, raw.byteOffset).getUint32(0, true) : 0);
  const when = (secs) => new Date(secs * 1000).toLocaleString(W.locale, { day: "numeric", month: "long", hour: "2-digit", minute: "2-digit" });

  // ------------------------------------------------------------ reading
  async function now() {
    const raw = await D.read(V.at.now());
    return raw ? V.decodeNow(raw) : Math.floor(Date.now() / 1000);
  }
  /** The numbers of the last councils, newest first. */
  async function numbers() {
    const next = u32(await D.read(V.at.nextCouncil()));
    return Array.from({ length: Math.min(next, 10) }, (_, i) => next - 1 - i);
  }
  /** The councils that name this device's account, newest first. */
  async function councils() {
    const me = hex(D.account());
    const out = [];
    for (const n of await numbers()) {
      const raw = await D.read(V.at.council(n));
      if (!raw) continue;
      const c = V.decodeCouncil(raw);
      const at = c.trustees.indexOf(me);
      if (at >= 0) out.push({ n, c, j: at + 1 });
    }
    return out;
  }
  async function against(n, j) {
    const raw = await D.read(V.at.complaints(n, j));
    return raw ? V.decodeComplaints(raw) : [];
  }
  /** Polls of council `n` this trustee may count now. */
  async function countable(n, j, clock) {
    const raw = await D.read(V.at.nextPoll());
    const next = u32(raw);
    const out = [];
    for (let p = next - 1; p >= 0 && p >= next - 20; p--) {
      const pr = await D.read(V.at.poll(p));
      if (!pr) continue;
      const poll = { n: p, ...V.decodePoll(pr) };
      if (poll.council !== n || poll.result || clock < poll.closes || clock >= poll.closes + RULES.countWindow) continue;
      if (await D.read(V.at.partials(p, j))) continue;
      out.push(poll);
    }
    return out;
  }
  /** Juries of council `n` that have answered, and whose sum this trustee has not opened yet: subjects. */
  async function juries(n, j) {
    const under = Q.at.ballots();
    const all = await Promise.all((await D.under(under, MOST_JURIES)).map(async (address) => {
      const subject = Q.subjectAt(address, under);
      const [ballot, c] = await Promise.all([D.read(address).then(Q.decodeBallot), D.read(Q.at.case(subject)).then(Q.decodeCase)]);
      return ballot?.council === n && c?.all && !await D.read(Q.at.opened(subject, j)) ? subject : null;
    }));
    return all.filter(Boolean);
  }
  /** What a step reads: storage values by address, for the module. `poll`: a number, or the subject of a jury's case. */
  async function snapshot(n, c, poll = null) {
    const reads = [V.at.now(), V.at.council(n)];
    for (let i = 1; i <= c.trustees.length; i++) reads.push(V.at.deal(n, i), V.at.complaints(n, i), V.at.shareKey(n, i));
    if (poll?.kind) reads.push(Q.at.case(poll), Q.at.ballot(poll));
    else if (poll !== null) {
      reads.push(V.at.poll(poll), V.at.tally(poll));
      for (let i = 1; i <= c.trustees.length; i++) reads.push(V.at.partials(poll, i));
    }
    const store = {};
    await Promise.all(reads.map(async (address) => {
      const v = await D.read(address);
      if (v) store[hex(address)] = hex(v);
    }));
    return store;
  }

  // ------------------------------------------------------------ acting
  /** Runs `step` in the module for council `n`, keeps what it answers, sends its call. */
  async function run(step, { n, c, j }, title, poll = null) {
    const m = await wasm();
    const kept = load(n);
    const request = {
      step, genesis: D.current().audience, store: await snapshot(n, c, poll),
      secrets: kept?.secrets ?? null, council: n, index: j, ...(poll?.kind ? { subject: Q.nameOf(poll) } : { poll: poll ?? 0 }), random: randomHex(32),
    };
    let answer;
    if (step === "join" && kept?.joinCall) answer = { secrets: kept.secrets, call: kept.joinCall };
    else answer = m.run("trustee", request);
    // the secrets first: a call sent without them would be lost
    if (answer.secrets) keep(n, { ...kept, secrets: answer.secrets, ...(step === "join" ? { joinCall: answer.call } : {}) });
    if (answer.call) await D.act(bytes(answer.call), title);
    // Sent is not yet taken: in it, or the case decided with it.
    if (poll?.kind && !await D.waitFor(async () => !!await D.read(Q.at.opened(poll, j)) || !await D.read(Q.at.case(poll)), 30)) throw new Error("the part was refused");
    return answer;
  }

  async function act(step, council, title, poll = null) {
    const status = $("#trustee-status");
    status.textContent = t("Working…");
    try {
      const answer = await run(step, council, title, poll);
      status.textContent = {
        join: t("You joined."),
        deal: t("Your shares are dealt."),
        check: !answer.complaints?.length ? t("All your shares are good.")
          : answer.complaints.length === 1
            ? t("You complained about one trustee: their shares did not match. They must answer in public.")
            : t("You complained about {n} trustees: their shares did not match. They must answer in public.", { n: answer.complaints.length }),
        answer: answer.call ? t("Your answers are in. The network checked them.") : t("Nothing to answer."),
        close: t("The step is closed."),
        count: answer.counts ? t("The count is published.") : t("Your part of the count is in."),
        jury: t("Your part of the count is in."),
      }[step];
    } catch (e) {
      status.textContent = words(e);
    }
    paint();
  }

  function words(e) {
    const m = String(e?.message ?? e);
    if (/left out/i.test(m)) return t("You are left out of this council.");
    if (/not those of the deal|cheater/i.test(m)) return t("The shares on this device are not those of your deal on the network. Nothing was sent.");
    if (/ends at|closes at/i.test(m)) return t("Not yet: the time of this step is not over.");
    if (/public share/i.test(m)) return t("Your share does not match the network's. Nothing was sent.");
    return t("That did not work. Try again.");
  }

  // ------------------------------------------------------------ painting
  async function paint() {
    const box = $("#trustee-councils");
    box.replaceChildren();
    if (!D.ready()) {
      box.append(Object.assign(document.createElement("p"), { className: "fine", textContent: t("Trustees act on the test network. Connect in Settings.") }));
      return;
    }
    let list = [];
    let clock = 0;
    try { [list, clock] = await Promise.all([councils(), now()]); } catch { /* shown as empty */ }
    if (!list.length) {
      box.append(Object.assign(document.createElement("p"), { className: "fine", textContent: t("Your account is no trustee of a council.") }));
      return;
    }
    for (const council of list) box.append(await card(council, clock));
  }

  async function card(council, clock) {
    const { n, c, j } = council;
    let kept = load(n);
    const el = Object.assign(document.createElement("div"), { className: "card trustee-card" });
    const line = (text, className = "") => el.append(Object.assign(document.createElement("p"), { className, textContent: text }));
    const button = (label, primary, onclick) => {
      const b = Object.assign(document.createElement("button"), { className: primary ? "btn primary" : "btn small", textContent: label });
      b.onclick = async () => { b.disabled = true; await onclick(); };
      el.append(b);
    };
    line(t("Council {n}", { n }), "label");
    line(t(STEP[c.state]), "trustee-step");
    line(t("You are trustee {j} of {all}; {needed} are needed to count.", { j, all: c.trustees.length, needed: c.threshold }), "fine");
    const out = c.out.map((f, i) => (f ? t("trustee {i} {fault}", { i: i + 1, fault: faultWords(f, t) }) : null)).filter(Boolean);
    if (out.length) line(t("Left out: {who}.", { who: out.join("; ") }), "fine trustee-out");
    if (!["ready", "failed"].includes(c.state)) line(t("This step ends {when}.", { when: when(c.stepEnds) }), "fine");
    const next = nextStep(c, j, kept, await against(n, j).catch(() => []), clock, t);
    if (next.why) line(next.why, "sub");
    if (next.action) button(next.label, true, () => act(next.action, council, next.label));
    if (next.closable) button(t("End this step"), false, () => act("close", council, t("End the step")));
    if (c.state === "ready" && kept?.secrets) {
      if (!kept.secrets.share) {
        // the share of the key, from the deals left in, checked against the network
        try {
          const m = await wasm();
          const { secrets } = m.run("trustee", { step: "share", genesis: D.current().audience, store: await snapshot(n, c), secrets: kept.secrets });
          kept = { secrets };
          keep(n, kept);
        } catch (e) {
          line(words(e), "sub");
          return el;
        }
      }
      line(t("Your part of the key is ready."), "sub");
      for (const poll of await countable(n, j, clock).catch(() => [])) {
        button(t("Count “{question}”", { question: poll.question }), true, () => act("count", council, t("Count the poll"), poll.n));
      }
      for (const subject of await juries(n, j).catch(() => [])) {
        button(t("Count the answers of those drawn"), true, () => act("jury", council, t("Count the answers of those drawn"), subject));
      }
    }
    return el;
  }

  // ------------------------------------------------------------ news
  let told = 0;
  /** A jury's answers wait only for a few days: whoever holds a part of the key hears of it. */
  async function tell() {
    if (!D.ready()) return news("count", null);
    if (Date.now() - told < 600000) return;
    told = Date.now();
    // Most phones hold no part of a key: one read, and no more.
    if (!(await numbers()).some((n) => load(n)?.secrets)) return news("count", null);
    let some = 0;
    for (const { n, c, j } of await councils()) if (c.state === "ready" && !c.out[j - 1] && load(n)) some += (await juries(n, j)).length;
    news("count", some ? {
      kind: "vote", tag: some, title: some === 1 ? t("Members drawn by chance have answered") : t("In {n} cases members drawn by chance have answered", { n: some }),
      text: t("You are a trustee: only together can you count what was said."), do: [{ label: t("Count them"), go: "trustee" }],
    } : null);
  }

  return { paint, tell };
}
