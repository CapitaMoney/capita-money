// SPDX-License-Identifier: AGPL-3.0-only
// Cases (task 2.97, ADR 0196): the bytes are those of the ledger
// (cases-vectors.json, written by the runtime), the values those of the rules
// files, who is asked what, and that the ledger's cases and those of the demo
// answer the same. The screens: tests/access/cases.mjs.
import test from "node:test";
import assert from "node:assert/strict";
import { existsSync, readFileSync } from "node:fs";
import * as Q from "../chain/deciders.js";
import * as M from "../chain/market.js";
import { concat, fromHex, hex } from "../chain/keys.js";
import { ABOUT, ANSWERS, BEFORE, CAUSES, OUTCOMES, REPORTED, SIDES } from "../features/cases/names.js";
import { RULES, WORDS_CHARS } from "../features/cases/rules.js";
import { cameOf, onLedger } from "../features/cases/ledger.js";
import { demo } from "../features/cases/demo.js";
import { waitsUntil } from "../features/cases/cases.js";

const read = (p) => readFileSync(new URL(p, import.meta.url), "utf8");
const V = JSON.parse(read("cases-vectors.json"));
const key = (n) => n.toString(16).padStart(2, "0").repeat(32);
const SUBJECTS = [{ kind: "sale", id: 300 }, { kind: "work", id: 300 }, { kind: "move", id: key(4) }, { kind: "offer", id: key(5) }, { kind: "late", id: 300 }];
const SALE = SUBJECTS[0];

test("the values are those of the rules files", () => {
  const value = (file, name) => JSON.parse(new RegExp(`\\n\\[${name.replaceAll(".", "\\.")}\\]\\nvalue = (.+)\\n`).exec(read(`../../rules/${file}.toml`))[1]);
  assert.deepEqual([RULES.on, RULES.seats], [value("alpha", "deciders.on"), value("alpha", "deciders.jury_seats")]);
  assert.deepEqual([RULES.waitForWords, RULES.keep], [value("app", "app.cases.wait_for_words"), value("app", "app.cases.keep")]);
  assert.equal(RULES.on, false);
  const rust = /WORDS_CHARS: usize = ([\d_]+)/.exec(read("../../crates/capita-market/src/hearing.rs"))[1];
  assert.equal(WORDS_CHARS, Number(rust.replace("_", "")));
});

test("subjects and addresses are those of the ledger", () => {
  V.subjects.forEach((v, i) => {
    const s = SUBJECTS[i];
    assert.equal(s.kind, v.kind);
    assert.equal(Q.nameOf(s), v.bytes);
    assert.equal(hex(Q.at.case(s)), v.at);
    assert.deepEqual(Q.subjectAt(fromHex(v.at), Q.at.cases()), s);
    assert.ok(v.partyTo.startsWith(hex(Q.at.partyTo(key(1)))));
    assert.deepEqual(Q.subjectAt(fromHex(v.partyTo), Q.at.partyTo(key(1))), s);
  });
  assert.equal(hex(Q.at.board()), V.at.board);
  assert.equal(hex(Q.at.sits(key(1))), V.at.sits);
  assert.equal(hex(Q.at.said(SALE)), V.at.said);
  assert.equal(hex(Q.at.offer(key(5))), V.at.offer);
  assert.equal(hex(Q.at.shift()), V.at.shift);
});

test("calls are those of the ledger", () => {
  const calls = {
    open: Q.open(SALE, key(3)), answer: Q.answer(SALE, 2), decline: Q.answer(SALE, null),
    say: Q.say(SALE, key(3)), setDesk: Q.setDesk({ box: key(8), sign: key(9) }),
  };
  for (const [name, bytes] of Object.entries(calls)) assert.equal(hex(bytes), V.calls[name], name);
  // Whom the board names goes after it, and never more than two.
  assert.equal(hex(Q.open(SALE, key(3), [key(4), key(5)])), `${V.calls.open.slice(0, -2)}08${key(4)}${key(5)}`);
  assert.throws(() => Q.open(SALE, key(3), [key(4), key(5), key(6)]), /two/);
  assert.throws(() => Q.open({ kind: "else", id: 1 }, key(3)), /kind/);
  assert.throws(() => Q.say(SALE, "00"), /32 bytes/);
});

test("a case is read as the ledger wrote it, and nothing else is", () => {
  const c = Q.decodeCase(fromHex(V.case));
  assert.deepEqual(c, { opened: 300, parties: [key(1), key(2)], answers: 3, jury: true, seats: 5, votes: [{ by: key(6), answer: null }, { by: key(7), answer: 255 }], all: false, due: 400, last: 500 });
  assert.equal(Q.decodeCase(fromHex(V.boards)).jury, false);
  assert.deepEqual(Q.decodeSaid(fromHex(V.said)), [{ by: key(1), words: key(3) }]);
  assert.deepEqual(Q.decodeBoard(fromHex(V.board)), [key(1), key(2)]);
  assert.equal(Q.decodeCase(null), null);
  const bytes = fromHex(V.case);
  for (const bad of [bytes.slice(0, -1), concat(bytes, Uint8Array.of(0)), bytes.slice(0, 50)]) assert.throws(() => Q.decodeCase(bad), RangeError);
});

test("every kind has its words, as many answers and sides as the ledger knows", () => {
  const answers = { sale: 3, work: 3, late: 3, move: 2, offer: 2 };
  for (const kind of Q.KINDS) {
    assert.equal(ABOUT[kind].length, 2);
    assert.equal(ANSWERS[kind].length, answers[kind]);
    assert.ok(SIDES[kind].length >= 2);
  }
  // Rule O142: nothing is lost, nothing runs out before one's eyes.
  for (const text of [...Object.values(ABOUT).flat(), ...Object.values(ANSWERS).flat(), ...Object.values(OUTCOMES), ...Object.values(BEFORE)]) assert.doesNotMatch(text, /\blose|\blost|hurry|last chance/i);
});

test("what came of a case is read from what it was about", () => {
  const sale = (purchase) => cameOf(SALE, { purchase });
  assert.equal(sale({ stage: "complained" }), null);
  assert.equal(sale({ stage: "paid" }), "paid");
  assert.equal(sale({ stage: "refunded", blamed: false }), "refunded");
  assert.equal(sale({ stage: "refunded", blamed: true }), "blamed");
  const work = (held, w) => cameOf(SUBJECTS[1], { held, work: w, seller: key(1) });
  assert.equal(work({ stage: "disputed" }, null), null);
  assert.equal(work(null, { seller: key(1), stolen: false }), "sellers");
  assert.equal(work(null, { seller: key(1), stolen: true }), "stolen");
  assert.equal(work({ stage: "missed" }, { seller: key(2), stolen: false }), "others");
  assert.equal(cameOf(SUBJECTS[3], { offer: 1 }), "down");
  assert.equal(cameOf(SUBJECTS[3], { offer: 0 }), "stays");
  assert.equal(cameOf(SUBJECTS[3], { offer: null }), null);
  for (const k of ["paid", "refunded", "blamed", "sellers", "stolen", "others", "down", "stays", "settled"]) assert.ok(OUTCOMES[k]);
});

test("who decides is told to wait for the other side, a while and never beyond their own time", () => {
  const c = { opened: 1000, silent: 1, until: null }, days = RULES.waitForWords * 86400;
  assert.equal(waitsUntil(c, 2000), 1000 + days);
  assert.equal(waitsUntil({ ...c, silent: 0 }, 2000), null);
  assert.equal(waitsUntil(c, 1000 + days), null);
  assert.equal(waitsUntil({ ...c, until: 1500 }, 1200), null);
});

/** A ledger in memory and the market's module, for one phone with the key `me`. */
function phone(me, put = {}, { reports = async () => [], there = false, seal } = {}) {
  const at = new Map(Object.entries(put)), sent = [], handed = [];
  let desk = there;
  const D = {
    current: () => ({ account: me, audience: "0x" + key(5) }),
    read: async (a) => at.get(hex(a)) ?? null,
    under: async (p) => [...at.keys()].filter((k) => k.startsWith(hex(p))).map(fromHex),
    async act(call) {
      sent.push(hex(call));
      if (call[1] === 1 || call[1] === 4) at.set(hex(Q.at.said({ kind: Q.KINDS[call[2]], id: call[3] + 256 * call[4] })), concat(Uint8Array.of(4), fromHex(me), call.slice(11, 43)));
      if (call[1] === 5) desk = true;
    },
    waitFor: async (f) => f(),
  };
  const words = async () => ({
    desk: async () => ({ box: key(8), sign: key(9), there: desk }),
    write: async (w) => { handed.push(w); return key(3); },
    look: async () => ({ parties: [key(1), key(2)], said: [{ by: key(1), mine: false, words: { text: "a", at: 1, offer: null } }, { by: key(9), mine: false, words: null }] }),
    reports: { all: reports },
  });
  return { at, sent, handed, D, s: onLedger({ D, words, seal }) };
}
const shift = (n) => { const b = new Uint8Array(4); new DataView(b.buffer).setUint32(0, n, true); return b; };

test("everybody finds the cases that are theirs, and nobody else's", async () => {
  const all = {
    [V.subjects[0].at]: fromHex(V.case), [V.at.said]: fromHex(V.said), [V.at.shift]: shift(310),
    [hex(Q.at.partyTo(key(1))) + V.subjects[0].partyTo.slice(hex(Q.at.partyTo(key(1))).length)]: new Uint8Array(),
  };
  const [mine] = await phone(key(1), all).s.all();
  assert.deepEqual([mine.role, mine.spoke, mine.silent, mine.answered, mine.until], ["party", true, 1, 1, null]);
  const juror = { ...all, [hex(Q.at.sits(key(6)))]: fromHex(V.subjects[0].bytes) };
  const [drawn] = await phone(key(6), juror).s.all();
  assert.deepEqual([drawn.role, drawn.mine, drawn.jury], ["juror", null, true]);
  assert.ok(Math.abs(drawn.until - Date.now() / 1000 - 90 * 3600) < 5);
  assert.ok(Math.abs(Date.now() / 1000 - drawn.opened - 10 * 3600) < 5);
  // the board sees the cases of the board, not those of a jury
  const board = { ...all, [V.at.board]: fromHex(V.board).map((b, i) => (i ? 0x0a : b)) };
  assert.deepEqual(await phone(key(10), board).s.all(), []);
  const [theirs] = await phone(key(10), { ...board, [V.subjects[0].at]: fromHex(V.boards) }).s.all();
  assert.equal(theirs.role, "board");
  assert.deepEqual(await phone(key(20), all).s.all(), []);
  assert.equal(await phone(key(20), all).s.one(SALE), null);
});

test("who speaks opens the case or answers it, and only then names a desk", async () => {
  const first = phone(key(1));
  await first.s.speak(SALE, "It is rusty", { order: key(7) });
  assert.deepEqual(first.sent, [V.calls.open, V.calls.setDesk]);
  assert.deepEqual(first.handed, [{ case: SALE, text: "It is rusty", order: key(7) }]);
  const second = phone(key(2), { [V.subjects[0].at]: fromHex(V.case) });
  await second.s.speak(SALE, "It is not");
  assert.deepEqual(second.sent, [V.calls.say, V.calls.setDesk]);
});

test("the words stand under their side, never under a name", async () => {
  const p = await phone(key(6)).s.papers(SALE);
  assert.deepEqual(p.map((x) => x.side), [0, null]);
  assert.doesNotMatch(JSON.stringify(p), new RegExp(key(1)));
});

const R = JSON.parse(read("market-vectors.json"));
const raw = (x) => fromHex(x.replace(/^0x/, ""));
/** A reported work of the seller 5 (market-vectors.json), in the stage of `cases[i]`. */
const reported = (i) => ({ [hex(M.at.casesOf(raw(R.first))) + hex(raw(R.at.caseOf)).slice(-96)]: Uint8Array.from([44, 1, 0, 0, 0, 0, 0, 0]), [hex(M.at.works(300))]: raw(R.cases[i]) });

test("a seller sees what was reported about a work of theirs, before anybody decides", async () => {
  const me = hex(raw(R.first));
  const stages = await Promise.all([0, 4, 5, 7].map(async (i) => (await phone(me, reported(i)).s.all()).map((c) => [c.subject.kind, c.before, c.until, c.role, c.spoke])));
  assert.deepEqual(stages, [[], [["work", "reported", 1801209600, "party", false]], [["work", "disputed", null, "party", false]], [["late", "missed", 1801209600, "party", false]]]);
  for (const k of ["reported", "disputed", "missed", "late"]) assert.ok(BEFORE[k]);
  assert.deepEqual(await phone(key(1), reported(4)).s.all(), []);
});

test("a seller's answer tells the registry first, then those who decide", async () => {
  const me = hex(raw(R.first)), p = phone(me, reported(4));
  const act = p.D.act;
  p.D.act = async (call) => { await act(call); if (call[0] !== Q.DECIDERS) p.at.set(hex(M.at.works(300)), raw(R.cases[5])); };
  await p.s.speak({ kind: "work", id: 300 }, "I wrote it");
  assert.deepEqual(p.sent.slice(0, 2), [hex(M.object(300, fromHex(key(3)))), hex(Q.open({ kind: "work", id: 300 }, key(3)))]);
  // the finder, or a seller who has answered, does not
  const q = phone(key(1), reported(5));
  await q.s.speak({ kind: "work", id: 300 }, "I know it");
  assert.equal(q.sent[0], hex(Q.open({ kind: "work", id: 300 }, key(3))));
});

test("the board reads what was reported, and nobody else; who reported is named only where it is one of them", async () => {
  const [seen, now] = [key(0x31), key(0x32)];
  const by = (n) => ({ name: key(n), by: key(n), cause: "junk", words: "w", at: 5, verified: true });
  const list = [
    { about: { kind: "offer", seller: key(9), id: key(3), seen }, since: 5, offer: { hash: now, offer: { title: "A lamp" } }, reports: [by(0x21), by(2)] },
    { about: { kind: "offer", seller: key(9), id: key(4), seen: "00".repeat(32) }, since: 6, offer: null, reports: [by(0x22)] },
    { about: { kind: "person", account: key(9), phone: key(8), title: "B" }, since: 7, offer: null, reports: [by(0x23)] },
  ];
  const board = { [V.at.board]: fromHex(V.board) };
  const who = (me, put, there = true) => phone(me, put, { reports: async () => list, there }).s.reported();
  assert.equal(await who(key(9), board), null);
  assert.deepEqual(await who(key(1), board, false), { key: false, all: [] });
  const { all } = await who(key(1), board);
  assert.deepEqual(all.map((r) => [r.hash, r.title, r.others]), [[seen, "A lamp", [key(9), key(2)]], [null, null, [key(9)]], [null, "B", []]]);
  // No name of who reported reaches the screen.
  assert.doesNotMatch(JSON.stringify(all.map((r) => r.reports)), new RegExp(key(0x21)));
  // With the board, or decided: gone from the list.
  for (const there of [{ [hex(Q.at.case({ kind: "offer", id: seen }))]: fromHex(V.boards) }, { [hex(Q.at.offer(seen))]: Uint8Array.of(0) }]) assert.equal((await who(key(1), { ...board, ...there })).all.length, 2);
  for (const k of ["offer", "person", "room", "message"]) assert.ok(REPORTED[k]);
  // What the form offers has its words here, and the market's module knows it.
  const offered = [...read("../features/report/index.js").matchAll(/name="report-cause" value="(\w+)"/g)].map((m) => m[1]);
  assert.deepEqual(offered, Object.keys(CAUSES));
  const known = read("../../crates/capita-market/src/report.rs") + read("../../crates/capita-market/src/banned.rs");
  for (const c of offered) assert.match(known, new RegExp(`=> "${c}"`));
});

test("the answer of somebody drawn goes sealed, that of the board and a no as they are", async () => {
  const asked = [], seal = async (r) => { asked.push(r); return V.sealed; };
  const put = { [V.subjects[0].at]: fromHex(V.case), [V.at.ballot]: fromHex(V.ballot), [hex(Q.at.sits(key(6)))]: fromHex(V.subjects[0].bytes) };
  const drawn = phone(key(6), put, { seal });
  await assert.rejects(drawn.s.answer(SALE, 1, true), { code: "refused" }); // this ledger never changes
  const { key: sealedTo } = Q.decodeBallot(fromHex(V.ballot));
  assert.deepEqual(asked, [{ genesis: "0x" + key(5), subject: V.subjects[0].bytes, opened: 300, key: sealedTo, answers: 3, juror: key(6), said: 1 }]);
  assert.deepEqual(drawn.sent, [V.sealed]);
  // Nothing to seal to: nothing is sent, least of all in the open.
  const bare = phone(key(6), { [V.subjects[0].at]: fromHex(V.case) }, { seal });
  await assert.rejects(bare.s.answer(SALE, 1, true), { code: "refused" });
  assert.deepEqual(bare.sent, []);
  await assert.rejects(drawn.s.answer(SALE, null, true), { code: "refused" });
  assert.equal(drawn.sent[1], V.calls.decline);
  // Over, or with the board, since the screen asked; or asked by somebody who was not drawn.
  for (const there of [{}, { [V.subjects[0].at]: fromHex(V.boards) }]) {
    const late = phone(key(6), { ...put, [V.subjects[0].at]: undefined, ...there }, { seal });
    for (const said of [2, null]) await assert.rejects(late.s.answer(SALE, said, true), { code: "refused" });
    assert.deepEqual(late.sent, []);
  }
  const other = phone(key(0x33), put, { seal });
  for (const jury of [true, false]) await assert.rejects(other.s.answer(SALE, 1, jury), { code: "refused" });
  assert.deepEqual(other.sent, []);
  const ours = { [V.subjects[0].at]: fromHex(V.boards), [V.at.board]: fromHex(V.board) };
  const board = phone(key(1), ours, { seal });
  await assert.rejects(board.s.answer(SALE, 2, false), { code: "refused" });
  assert.deepEqual(board.sent, [V.calls.answer]);
  assert.equal(asked.length, 1);
});

test("where the sealed answers of a jury stand", () => {
  assert.equal(hex(Q.at.ballots()), V.at.ballots);
  assert.equal(hex(Q.at.ballot(SALE)), V.at.ballot);
  assert.equal(hex(Q.at.opened(SALE, 300)), V.at.opened);
  assert.deepEqual(Q.subjectAt(Q.at.ballot(SALE), Q.at.ballots()), SALE);
  assert.equal(Q.decodeBallot(fromHex(V.ballot)).council, 300);
  // everybody has answered: a 255 each, and nothing about what
  const c = Q.decodeCase(fromHex(V.case));
  assert.equal(c.all, false);
});

test("the demo answers what the ledger's cases do, and makes nothing up while it is off", async () => {
  const kept = new Map(), store = { get: (k) => kept.get(k) ?? null, set: (k, v) => kept.set(k, v), del: (k) => kept.delete(k) };
  const made = demo({ store, t: (x) => x }), real = phone(key(1)).s;
  for (const name of Object.keys(real)) assert.equal(typeof made[name], "function", name);
  const [drawn, own] = await made.all(), [real1] = await phone(key(6), { [V.subjects[0].at]: fromHex(V.case), [V.at.shift]: shift(310), [hex(Q.at.sits(key(6)))]: fromHex(V.subjects[0].bytes) }).s.all();
  assert.deepEqual(Object.keys(drawn).sort(), Object.keys(real1).sort());
  await made.speak(own.subject, "x");
  assert.equal((await made.one(own.subject)).spoke, true);
  await made.answer(drawn.subject, 1);
  assert.equal((await made.all()).length, 1);
  const index = read("../features/cases/index.js");
  assert.match(index, /const on = \(\) => RULES\.on/);
  assert.ok(existsSync(new URL("../features/cases/demo.js", import.meta.url)));
});
