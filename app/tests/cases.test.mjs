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
import { ABOUT, ANSWERS, OUTCOMES, SIDES } from "../features/cases/names.js";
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
  assert.throws(() => Q.open({ kind: "else", id: 1 }, key(3)), /kind/);
  assert.throws(() => Q.say(SALE, "00"), /32 bytes/);
});

test("a case is read as the ledger wrote it, and nothing else is", () => {
  const c = Q.decodeCase(fromHex(V.case));
  assert.deepEqual(c, { opened: 300, parties: [key(1), key(2)], answers: 3, jury: true, seats: 5, votes: [{ by: key(6), answer: null }, { by: key(7), answer: 2 }], due: 400, last: 500 });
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
  for (const text of [...Object.values(ABOUT).flat(), ...Object.values(ANSWERS).flat(), ...Object.values(OUTCOMES)]) assert.doesNotMatch(text, /\blose|\blost|hurry|last chance/i);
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
function phone(me, put = {}) {
  const at = new Map(Object.entries(put)), sent = [], handed = [];
  let desk = false;
  const D = {
    current: () => ({ account: me }),
    read: async (a) => at.get(hex(a)) ?? null,
    under: async (p) => [...at.keys()].filter((k) => k.startsWith(hex(p))).map(fromHex),
    async act(call) {
      sent.push(hex(call));
      if (call[1] === 1 || call[1] === 4) at.set(hex(Q.at.said(SALE)), concat(Uint8Array.of(4), fromHex(me), call.slice(11, 43)));
      if (call[1] === 5) desk = true;
    },
    waitFor: async (f) => f(),
  };
  const words = async () => ({
    desk: async () => ({ box: key(8), sign: key(9), there: desk }),
    write: async (w) => { handed.push(w); return key(3); },
    look: async () => ({ parties: [key(1), key(2)], said: [{ by: key(1), mine: false, words: { text: "a", at: 1, offer: null } }, { by: key(9), mine: false, words: null }] }),
  });
  return { at, sent, handed, s: onLedger({ D, words }) };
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
