// SPDX-License-Identifier: AGPL-3.0-only
// The voting feature (ADR 0035) against what the runtime wrote
// (features/voting/vectors.json, runtime/src/tests.rs a_secret_poll_on_the_test_chain):
// storage addresses, values, the bytes of the calls – and a real ballot made
// by the WebAssembly module that its own verifier accepts.
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import * as V from "../features/voting/chain.js";
import { open } from "../features/voting/wasm.js";
import { RULES } from "../features/voting/rules.js";
import { FRAMES } from "../native/film.js";
import { FEATURES } from "../features/list.js";
import { manifest } from "../features/voting/index.js";
import { hex, fromHex } from "../chain/keys.js";

const here = (p) => new URL(p, import.meta.url);
const vectors = JSON.parse(readFileSync(here("../features/voting/vectors.json"), "utf8"));
const strip = (h) => h.replace(/^0x/, "");
const wasm = await open(readFileSync(here("../features/voting/ballot.wasm")));

test("the feature is on the list and declares itself", () => {
  assert.ok(FEATURES.includes("voting"));
  assert.equal(manifest.id, "voting");
  assert.deepEqual(manifest.rules, ["voting"]);
});

test("the rules the app reads are those of rules/alpha.toml", () => {
  const toml = readFileSync(here("../../rules/alpha.toml"), "utf8");
  const value = (name) => toml.match(new RegExp(`\\[voting\\.${name}\\]\\nvalue = "?([^"\\n]*)"?`))[1];
  const secs = (t) => { const [n, u] = t.split(" "); return Number(n) * { minutes: 60, minute: 60, hour: 3600, hours: 3600, days: 86400, day: 86400 }[u]; };
  assert.equal(RULES.sendDelay, secs(value("send_delay")));
  assert.equal(RULES.countWindow, secs(value("count_window")));
  assert.equal(RULES.maxRevotes, Number(value("max_revotes")));
  assert.equal(String(RULES.faceCheck), value("face_check"));
  assert.equal(RULES.faceFresh, secs(value("face_fresh")));
  assert.equal(String(RULES.safePin), value("safe_pin"));
  assert.equal(RULES.pinDigits, Number(value("pin_digits")));
  assert.equal(RULES.pinTries, Number(value("pin_tries")));
  assert.equal(RULES.pinWait, secs(value("pin_wait")));
  const look = (name) => toml.match(new RegExp(`\\[ondevice\\.${name}\\]\\nvalue = "?([^"\\n]*)"?`))[1];
  const share = (name) => Number((parseFloat(look(name)) / 100).toFixed(6));
  assert.deepEqual(RULES.look, {
    samePerson: share("same_person"), moves: Number(look("moves")), blink: look("blink") === "true",
    blinkShare: share("blink_share"), depthMin: share("depth_min"), frames: [FRAMES.min, FRAMES.max], tries: Number(look("tries")),
  });
  assert.equal(RULES.revoteHintWithin, parseFloat(value("revote_hint_within")) / 100);
});

test("storage addresses are the runtime's", () => {
  assert.equal(hex(V.at.nextPoll()), strip(vectors.nextPoll.at));
  assert.equal(hex(V.at.poll(0)), strip(vectors.poll.at));
  assert.equal(hex(V.at.leaves(0)), strip(vectors.leaves.at));
  assert.equal(hex(V.at.ballot(0, vectors.ballot.nullifier)), strip(vectors.storedBallot.at));
  assert.equal(hex(V.at.lastCast(0, vectors.ballot.nullifier)), strip(vectors.lastCast.at));
});

test("stored values decode to what the runtime says they mean", () => {
  const p = V.decodePoll(fromHex(vectors.poll.value));
  assert.equal(p.question, vectors.poll.question);
  assert.deepEqual(p.options, vectors.poll.options);
  for (const k of ["min", "max", "opens", "closes", "censusSize", "censusVersion", "voters", "eligible"]) assert.equal(p[k], vectors.poll[k], k);
  for (const k of ["root", "scope", "key"]) assert.equal(p[k], vectors.poll[k], k);
  assert.deepEqual(p.result, vectors.poll.result);
  assert.equal(V.decodeStoredBallot(fromHex(vectors.storedBallot.value)).round, vectors.storedBallot.round);
  assert.deepEqual(V.decodeChoices(fromHex(vectors.lastCast.value)), vectors.ballot.choices);
  const leaves = V.decodeLeaves(fromHex(vectors.leaves.value));
  assert.equal(leaves[0].commitment, vectors.commitment);
  assert.deepEqual(V.censusOf(p, [leaves]), [vectors.commitment]);
});

test("the module writes the runtime's calls", () => {
  // the runtime's voter: secret from 64 bytes of 7
  const made = wasm.run("secret", { random: "07".repeat(64) });
  assert.equal(made.commitment, vectors.commitment);
  assert.equal(wasm.run("register", { commitment: made.commitment }).call, strip(vectors.registerCall));
  assert.equal(wasm.run("cast", { poll: 0, ballot: vectors.ballot }).call, strip(vectors.castCall));
  assert.equal(wasm.run("nullifier", { scope: vectors.poll.scope, secret: made.secret }).nullifier, vectors.ballot.nullifier);
});

test("a ballot made on the phone passes the chain's check, and only for its poll", () => {
  const p = V.decodePoll(fromHex(vectors.poll.value));
  const leaves = V.censusOf(p, [V.decodeLeaves(fromHex(vectors.leaves.value))]);
  const { secret } = wasm.run("secret", { random: "07".repeat(64) });
  wasm.loadKey(new Uint8Array(readFileSync(here("../features/voting/keys/census-20.pk"))));
  const context = V.contextOf(p);
  const previous = V.decodeChoices(fromHex(vectors.lastCast.value));
  const key = hex(readFileSync(here("../../crates/capita-ballot/keys/census-20.vk")));
  const ask = { poll: 0, context, leaves, secret, chosen: [false, true], keep: false, round: 2, previous, random: "05".repeat(32) };
  const made = wasm.run("ballot", ask);
  assert.equal(made.ballot.nullifier, vectors.ballot.nullifier, "the same voter, the same tag");
  assert.equal(wasm.run("verify", { context, ballot: made.ballot, previous, key }), true);
  assert.throws(() => wasm.run("verify", { context: { ...context, scope: context.root }, ballot: made.ballot, previous, key }));
  // under the safe PIN (ADR 0054): passes as well, and is as long to the byte
  const safe = wasm.run("ballot", { ...ask, keep: true });
  assert.equal(wasm.run("verify", { context, ballot: safe.ballot, previous, key }), true);
  assert.equal(safe.call.length, made.call.length);
  // a ballot holds only after the one it was made after
  assert.throws(() => wasm.run("verify", { context, ballot: safe.ballot, key }));
  assert.throws(() => wasm.run("ballot", { ...ask, previous: null }));
  // which of the two it is has to be said
  assert.throws(() => wasm.run("ballot", { ...ask, keep: undefined }), /keep/);
  // someone outside the census
  const outsider = wasm.run("secret", { random: "09".repeat(64) }).secret;
  const first = { ...ask, chosen: [true, false], round: 1, previous: null, random: "01".repeat(32) };
  assert.throws(() => wasm.run("ballot", { ...first, secret: outsider }), /census/);
  // two options where one is allowed
  assert.throws(() => wasm.run("ballot", { ...first, chosen: [true, true] }));
});

// ------------------------------------------------------------ the trustee
import { nextStep, faultWords } from "../features/voting/trustee.js";

const T = vectors.trustee;

test("the trustee's storage addresses are the runtime's", () => {
  assert.equal(hex(V.at.council(0)), strip(T.council.at));
  assert.equal(hex(V.at.deal(0, 4)), strip(T.deal4.at));
  assert.equal(hex(V.at.complaints(0, 4)), strip(T.complaints4.at));
  assert.equal(hex(V.at.shareKey(0, 2)), strip(T.shareKey2.at));
  assert.equal(hex(V.at.tally(0)), strip(T.tally.at));
  assert.equal(hex(V.at.partials(0, 1)), strip(T.partials1.at));
  assert.equal(hex(V.at.now()), strip(vectors.now.at));
});

test("the runtime's council, complaints and clock decode", () => {
  const c = V.decodeCouncil(fromHex(T.council.value));
  assert.equal(c.state, "ready");
  assert.deepEqual(c.trustees, T.trustees.map(strip));
  assert.equal(c.threshold, 3);
  assert.ok(c.boxKeys.every(Boolean) && c.dealt.every(Boolean) && c.checked.every(Boolean));
  assert.ok(c.out.every((f) => f === null));
  assert.ok(c.stepEnds > 0);
  assert.equal(c.key, vectors.poll.key);
  assert.deepEqual(V.decodeComplaints(fromHex(T.complaints4.value)), [{ by: 2, answered: true }]);
  assert.ok(V.decodeNow(fromHex(vectors.now.value)) > 0);
  assert.throws(() => V.decodeCouncil(fromHex(T.council.value + "00")), /left over/);
});

// SCALE, for a chain kept in the test
const le = (n, size) => Array.from({ length: size }, (_, i) => Number((BigInt(n) >> BigInt(8 * i)) & 0xffn));
const compact = (n) => (n < 64 ? [n << 2] : [((n << 2) | 1) & 0xff, ((n << 2) | 1) >> 8]);
const flags = (list) => [...compact(list.length), ...list.map((b) => (b ? 1 : 0))];
const option = (h) => (h ? [1, ...fromHex(h)] : [0]);
function encodeCouncil(c) {
  return Uint8Array.from([
    ...compact(c.trustees.length), ...c.trustees.flatMap((t) => [...fromHex(t)]),
    ...le(c.threshold, 2),
    ...compact(c.boxKeys.length), ...c.boxKeys.flatMap(option),
    ...flags(c.dealt), ...flags(c.checked),
    ...compact(c.out.length), ...c.out.map((f) => (f ? [1, V.FAULTS.indexOf(f.kind)] : [0])).flat(),
    V.STATES.indexOf(c.state), ...le(c.stepEnds, 8), ...option(c.key),
  ]);
}
const encodeComplaints = (list) =>
  Uint8Array.from([...compact(list.length), ...list.flatMap((k) => [...le(k.by, 2), ...option(k.answer)])]);
const callBytes = (h) => fromHex(h);

test("a council through the module: a dealer cheats, answers in public, the step closes", () => {
  const genesis = "2a".repeat(32);
  const chain = {};
  const put = (at, bytes) => { chain[hex(at)] = hex(bytes); };
  const council = {
    trustees: [1, 2, 3, 4, 5].map((i) => hex(new Uint8Array(32).fill(i))), threshold: 3,
    boxKeys: Array(5).fill(null), dealt: Array(5).fill(false), checked: Array(5).fill(false),
    out: Array(5).fill(null), state: "joining", stepEnds: 2000, key: null,
  };
  const save = () => put(V.at.council(0), encodeCouncil(council));
  const clock = (secs) => put(V.at.now(), Uint8Array.from(le(secs * 1000, 8)));
  save();
  clock(1000);
  const step = (name, j, secrets, more = {}) =>
    wasm.run("trustee", { step: name, genesis, store: { ...chain }, secrets, council: 0, index: j, random: randomHexFor(j), ...more });
  const secrets = [];

  // 1. joining: box keys with proofs
  for (let j = 1; j <= 5; j++) {
    const a = step("join", j, null);
    const call = callBytes(a.call);
    assert.deepEqual([...call.slice(0, 6)], [26, 3, 0, 0, 0, 0]);
    assert.equal(call.length, 6 + 32 + 64);
    council.boxKeys[j - 1] = hex(call.slice(6, 38));
    secrets[j] = a.secrets;
  }
  assert.throws(() => step("deal", 1, secrets[1]), /not at the step of dealing/);

  // 2. dealing: asked again, the same deal; dealer 2 swaps the boxes of 4 and 5
  council.state = "dealing";
  save();
  for (let j = 1; j <= 5; j++) {
    const a = step("deal", j, secrets[j]);
    assert.equal(step("deal", j, a.secrets).call, a.call, "the same deal again");
    assert.equal(a.secrets.dealt.length, 5);
    const call = callBytes(a.call);
    assert.deepEqual([...call.slice(0, 2)], [26, 4]);
    // StoredDeal: commitments and boxes, without the proof
    const commitments = call.slice(6, 6 + 1 + 3 * 32);
    const boxes = call.slice(6 + 1 + 3 * 32 + 64);
    if (j === 2) {
      const b4 = boxes.slice(1 + 3 * 80, 1 + 4 * 80);
      boxes.set(boxes.slice(1 + 4 * 80, 1 + 5 * 80), 1 + 3 * 80);
      boxes.set(b4, 1 + 4 * 80);
    }
    put(V.at.deal(0, j), Uint8Array.from([...commitments, ...boxes]));
    council.dealt[j - 1] = true;
    secrets[j] = a.secrets;
  }

  // 3. checking: trustees 4 and 5 complain about dealer 2
  council.state = "checking";
  save();
  const against2 = [];
  for (let j = 1; j <= 5; j++) {
    const a = step("check", j, secrets[j]);
    const expect = j >= 4 ? [2] : [];
    assert.deepEqual(a.complaints, expect, `trustee ${j}`);
    assert.equal(a.call, hex(Uint8Array.from([26, 5, 0, 0, 0, 0, ...compact(expect.length), ...expect.flatMap((d) => le(d, 2))])));
    assert.equal(a.secrets.opened.length, 5 - expect.length);
    for (const d of expect) against2.push({ by: j, answer: null });
    secrets[j] = a.secrets;
  }
  put(V.at.complaints(0, 2), encodeComplaints(against2));

  // 4. answering: dealer 2 answers both; another dealer has nothing to answer
  council.state = "answering";
  save();
  assert.equal(step("answer", 1, secrets[1]).call, null);
  const a = step("answer", 2, secrets[2]);
  const call = callBytes(a.call);
  assert.deepEqual([...call.slice(0, 7)], [26, 10, 0, 0, 0, 0, ...compact(2)]);
  assert.deepEqual([call[7], call[7 + 2 + 32]], [4, 5], "answers for 4 and 5");
  // a folder whose shares are not those of the deal on the chain never sends
  const wrong = { ...secrets[2], dealt: [...secrets[2].dealt] };
  [wrong.dealt[3], wrong.dealt[4]] = [wrong.dealt[4], wrong.dealt[3]];
  assert.throws(() => step("answer", 2, wrong), /cheater/);

  // the step's end: refused before, a call for anyone after
  clock(1999);
  assert.throws(() => step("close", 0, null), /ends at 2000/);
  clock(2000);
  assert.equal(step("close", 0, null).call, strip(T.close.call));

  // left out: no more steps
  council.out[1] = { kind: "wrongAnswer" };
  save();
  assert.throws(() => step("answer", 2, secrets[2]), /left out/);
  // the key stands, but no public share on this chain: the share is refused
  council.state = "ready";
  save();
  assert.throws(() => step("share", 1, secrets[1]), /public share/);
  assert.throws(() => step("join", 1, null, { random: undefined }), /random/);
});

function randomHexFor(j) {
  return j.toString(16).padStart(2, "0").repeat(32);
}

test("the trustee's screen offers the step the council is at", () => {
  const c = {
    trustees: ["a", "b", "c"], threshold: 2, boxKeys: [null, "k", null], dealt: [false, false, false],
    checked: [false, false, false], out: [null, null, { kind: "noBoxKey" }], state: "joining", stepEnds: 100, key: null,
  };
  assert.equal(nextStep(c, 1, null, [], 50).action, "join");
  assert.equal(nextStep(c, 1, { joinCall: "x" }, [], 50).label, "Send my joining again");
  assert.equal(nextStep(c, 2, null, [], 50).action, null, "joined");
  assert.equal(nextStep(c, 1, null, [], 50).closable, false);
  assert.equal(nextStep(c, 1, null, [], 100).closable, true, "anyone may end it");
  assert.match(nextStep(c, 3, null, [], 50).why, /left out: you did not join in time/);
  c.state = "dealing";
  assert.equal(nextStep(c, 1, { secrets: {} }, [], 50).action, "deal");
  assert.match(nextStep(c, 1, null, [], 50).why, /does not hold/);
  c.state = "checking";
  assert.equal(nextStep(c, 1, { secrets: {} }, [], 50).action, "check");
  c.state = "answering";
  const against = [{ by: 2, answered: false }, { by: 3, answered: true }];
  assert.equal(nextStep(c, 1, { secrets: {} }, against, 50).label, "Answer 1 complaint");
  assert.equal(nextStep(c, 1, { secrets: {} }, [], 50).action, null);
  c.state = "ready";
  assert.equal(nextStep(c, 1, { secrets: {} }, [], 500).closable, false);
  assert.equal(faultWords({ kind: "wrongDecryption", poll: 4 }), "sent a false count (poll 4)");
});

test("a poll's proposal and research basis decode as the runtime stored them (task 2.42)", () => {
  assert.equal(hex(V.at.pollText(0)), strip(vectors.pollText.at));
  const t = V.decodePollText(fromHex(vectors.pollText.value));
  assert.equal(t.proposal, vectors.pollText.proposal);
  assert.equal(t.basis, vectors.pollText.basis);
});

test("the vote history says which option leads and how many took part, never who", () => {
  const p = V.decodePoll(fromHex(vectors.poll.value));
  assert.deepEqual(V.outcome(p), { leader: 0, voters: p.voters, census: p.censusSize });
  assert.equal(V.outcome({ ...p, result: null }), null, "not counted yet");
  assert.equal(V.outcome({ ...p, result: [2, 2] }).leader, null, "a tie has no leader");
  assert.equal(V.outcome({ ...p, result: [0, 0] }).leader, null, "no votes, no leader");
  assert.equal(V.basisLink("https://example.org/r"), "https://example.org/r");
  assert.equal(V.basisLink("javascript:alert(1)"), null, "only web addresses become links");
  assert.equal(V.basisLink("a1b2 content hash"), null);
});
