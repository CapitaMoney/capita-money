// SPDX-License-Identifier: AGPL-3.0-only
// A helper's phone and the card of somebody without a phone (ADR 0195,
// features/helper): a card made of software signs, a small ledger checks it
// as `keys.carry` does.
import { test } from "node:test";
import assert from "node:assert/strict";
import { ECDH } from "node:crypto";
import { readFileSync } from "node:fs";
import * as C from "../chain/calls.js";
import * as K from "../chain/keys.js";
import { at, decodeCardSpent, decodeHelper, decodeWords, vouchCall } from "../features/helper/chain.js";
import { cards } from "../features/helper/cards.js";
import { centsOf } from "../features/helper/index.js";
import { RULES } from "../features/helper/rules.js";
import { withCard } from "../native/card.js";
import { helperTag } from "../native/verify.js";
import { softCard, softReader } from "./soft-card.mjs";

const read = (p) => readFileSync(new URL(p, import.meta.url), "utf8");
const json = (p) => JSON.parse(read(p));
const H = K.fromHex, h = K.hex;
const PIN = "271828", ME = "11".repeat(32), AUDIENCE = "c0".repeat(32), NOW = 1_810_000_000;

test("the rules are those of rules/alpha.toml, and everything is off", () => {
  const toml = read("../../rules/alpha.toml");
  const value = (name) => JSON.parse(toml.match(new RegExp(`\\n\\[${name.replaceAll(".", "\\.")}\\]\\nvalue = ([^\\n]+)\\n`))[1]);
  const { card, vouching } = RULES;
  assert.deepEqual([card.on, card.carrier, card.kind, card.pinDigits], ["on", "carrier", "kind", "pin_digits"].map((n) => value(`card.${n}`)));
  assert.equal(card.dailyLimitCents, Math.round(Number(value("card.daily_limit")) * 100));
  assert.deepEqual([vouching.on, vouching.vouchers], [value("vouching.on"), value("vouching.vouchers")]);
  assert.deepEqual([value("vouching.within"), vouching.withinSecs], ["1 day", 86400]);
  assert.equal(RULES.unprovenAgeLid, value("issuance.unproven_age.lid"));
  assert.deepEqual([card.on, vouching.on], [false, false]);
});

test("helpers, words and what a card paid read as the runtime wrote them", () => {
  const V = json("./card-vectors.json"), who = H(V.who), helper = H(V.helper);
  for (const [key, entry] of [[at.family(helper), V.family], [at.helper(helper), V.helpers], [at.words(who), V.words], [at.cardSpent(who), V.cardSpent]]) assert.equal(h(key), entry.key);
  assert.equal(h(at.vouched(who)), V.vouched);
  assert.equal(h(at.barred(H(V.member))), V.barred);
  assert.equal(decodeHelper(H(V.helpers.value)), V.until);
  assert.equal(decodeHelper(null), 0);
  assert.deepEqual(decodeWords(H(V.words.value)), V.said);
  assert.deepEqual(decodeWords(null), []);
  assert.throws(() => decodeWords(H(V.words.value).slice(0, -1)), RangeError);
  assert.equal(decodeCardSpent(H(V.cardSpent.value), V.spent.day), V.spent.cents);
  assert.equal(decodeCardSpent(H(V.cardSpent.value), V.spent.day + 1), 0);
  assert.equal(h(vouchCall(who)), V.vouch);
});

test("the word of a helper for one check is the one the identity service asks for", () => {
  // The same numbers in services/issuer/tests/vouched.rs.
  assert.equal(h(K.serviceChallenge(helperTag("0123abcd"), H(AUDIENCE), H(ME), 1_830_000_000)), json("../../services/issuer/tests/helper-word.json").challenge);
});

test("amounts as people type them", () => {
  for (const [text, cents] of [["12", 1200], ["12.5", 1250], ["12,50", 1250], [" 0.01 ", 1], ["0", null], ["", null], ["-1", null], ["1.234", null], ["ten", null]]) assert.equal(centsOf(text), cents, text);
});

// ------------------------------------------------------------ a small ledger
const states = json("./state-vectors.json").accounts;
const account = (name) => H(states.find((a) => a.name === name).account.bytes);
const u32 = (n) => K.u32le(n), u64 = (n) => K.u64le(n);
/** The same account after one more operation of its own. */
function oneMore(bytes) {
  const was = C.decodeAccount(bytes);
  for (let i = bytes.length - 1; i >= 0; i--) {
    const next = bytes.slice(); next[i]++;
    try { assert.deepEqual(C.decodeAccount(next), { ...was, moves: was.moves + 1 }); return next; } catch { /* not that byte */ }
  }
  throw new Error("no moves");
}

/** The hash of block `n`. */
const hashOf = (n) => new Uint8Array(32).fill(n + 1);
/** A phone at whose back `lie` lies, and the ledger behind it. */
function phone({ helper = true, rules = { ...RULES, card: { ...RULES.card, on: true } } } = {}) {
  const store = new Map(), w = { lie: null, acts: [], sent: [], store, refuses: false, offline: null, block: 7, clock: NOW, name: "verified, has paid", born: [] };
  const get = (key) => store.get(h(key)) ?? null, put = (key, value) => store.set(h(key), value);
  const cents = (id) => C.decodeBalance(get(C.at.balance(id))) ?? 0;
  const me = H(ME);
  if (helper) put(at.helper(me), u64(NOW + 60));
  let waits = null;
  async function carry(bytes) {
    if (w.late) { [w.late, waits] = [false, bytes]; return; }
    if (waits) { const first = waits; waits = null; await carry(first); }
    const [id, key] = [bytes.slice(2, 34), bytes.slice(34, 68)];
    const call = bytes.slice(68, -73), last = new DataView(bytes.buffer, bytes.byteOffset + bytes.length - 73, 8);
    const [nonce, seen] = [last.getUint32(0, true), last.getUint32(4, true)];
    assert.ok(seen < w.block && seen >= w.block - 2, "a block just made");
    assert.equal(bytes[bytes.length - 65], 3);
    assert.deepEqual(K.accountOf({ kind: "card", public: key.slice(1) }), id);
    if (w.refuses || C.decodeNonce(get(C.at.nonce(id))) !== nonce) return;
    const point = ECDH.convertKey(Buffer.from(key.slice(1)), "prime256v1", undefined, undefined, "uncompressed");
    const pub = await crypto.subtle.importKey("raw", point, { name: "ECDSA", namedCurve: "P-256" }, false, ["verify"]);
    const challenge = K.carryChallenge(H(AUDIENCE), id, me, nonce, hashOf(seen), call);
    if (!(await crypto.subtle.verify({ name: "ECDSA", hash: "SHA-256" }, pub, bytes.slice(-64), challenge))) return;
    put(C.at.nonce(id), u32(nonce + 1));
    run(id, call);
  }
  function run(id, call) {
    const is = (pallet, n) => call[0] === pallet && call[1] === n, state = get(C.at.capitaAccount(id));
    if (is(C.PALLETS.capita, C.CAPITA.open)) { put(C.at.capitaAccount(id), account(w.name)); put(C.at.balance(id), u64(0)); }
    if (is(C.PALLETS.capita, C.CAPITA.claim) && w.born.length) { put(C.at.balance(id), u64(cents(id) + w.born.pop())); put(C.at.capitaAccount(id), oneMore(state)); }
    if (is(C.PALLETS.capita, C.CAPITA.transfer)) {
      const to = call.slice(2, 34), n = Number(new DataView(call.buffer, call.byteOffset + 34, 8).getBigUint64(0, true));
      if (n > cents(id)) return;
      put(C.at.balance(id), u64(cents(id) - n)); put(C.at.balance(to), u64(cents(to) + n));
      put(C.at.capitaAccount(id), oneMore(state));
      const day = Math.floor(NOW / 86400);
      put(at.cardSpent(id), K.concat(u32(day), u64(decodeCardSpent(get(at.cardSpent(id)), day) + n)));
    }
    if (is(29, 3)) {
      const who = call.slice(2), had = get(at.words(who)) ?? Uint8Array.of(0);
      const said = h(id) === ME ? helper : false;
      put(at.words(who), K.concat(Uint8Array.of(had[0] + 4), had.slice(1), id, u64(NOW), Uint8Array.of(said ? 1 : 0)));
    }
  }
  globalThis.Capacitor = { Plugins: { CapitaCard: softReader(async () => w.lie) } };
  const D = {
    current: () => ({ audience: "0x" + AUDIENCE }), account: () => me, read: async (key) => get(key), fit: async () => {},
    addressed: async (id, answer) => {
      const holder = get(C.at.personAccount(H(answer.claim.subjectRef.slice(2))));
      const moves = holder && h(holder) !== h(id);
      return { ...answer, call: moves ? "credential.requestMove" : "credential.present", from: moves ? "0x" + h(holder) : null };
    },
    justMade: async () => ({ number: w.block - 1, hash: hashOf(w.block - 1) }),
    act: async (call, title) => {
      w.acts.push(title); w.sent.push(h(call));
      if (w.offline === "before") throw new TypeError("Failed to fetch");
      if (call[0] === K.KEYS.pallet && call[1] === K.KEYS.carry) await carry(call); else run(me, call);
      w.block++;
      if (w.offline === "after") throw new TypeError("Failed to fetch");
    },
  };
  w.cents = (id, n) => (n === undefined ? cents(id) : put(C.at.balance(id), u64(n)));
  w.put = put;
  w.shopOf = (stop) => cards({ D, withCard: (use) => withCard("openpgp", use, stop), rules, now: () => w.clock });
  w.shop = w.shopOf();
  return w;
}

test("a new card opens an account with one touch, pays with the PIN, and no more than the day allows", async () => {
  const w = phone(), { shop } = w, card = w.lie = softCard();
  assert.equal(await shop.read(), null);
  const made = await shop.begin(PIN, "Open");
  assert.equal(made.account.status, "active");
  assert.equal(made.hex, h(K.accountOf(made.key)));
  w.cents(made.id, 5000);
  const person = await shop.read();
  assert.deepEqual([person.cents, person.payCents, person.hex], [5000, 2000, made.hex]);
  const ben = "42".repeat(32);
  const after = await shop.pay(person, ben, 1250, PIN, "Pay");
  assert.deepEqual([after.cents, after.payCents, w.cents(H(ben))], [3750, 750, 1250]);
  await assert.rejects(shop.pay(after, ben, 751, PIN, "Pay"), { code: "too-much" });
  assert.equal(w.acts.length, 2, "what cannot be is never sent");
  await assert.rejects(shop.pay(after, ben, 100, "314159", "Pay"), { code: "wrong-pin", left: 2 });
  w.refuses = true; // the role ended, say
  await assert.rejects(shop.pay(after, ben, 100, PIN, "Pay"), { code: "not-carried" });
  assert.equal(w.cents(H(ben)), 1250);
  // No command the card got holds the key, none this phone sent the PIN.
  const spelled = h(new TextEncoder().encode(PIN));
  assert.ok(card.state.seen.some((apdu) => apdu.includes(spelled)), "the card alone got the PIN");
  assert.ok(w.sent.length > 2 && w.sent.every((bytes) => !bytes.includes(spelled)));
  assert.ok(w.acts.every((title) => ["Open", "Pay"].includes(title)));
  assert.equal(card.state.tries.user, 3);
});

test("a payment whose answer got lost is not made twice", async () => {
  const w = phone(), { shop } = w, ben = "42".repeat(32);
  w.lie = softCard();
  const made = await shop.begin(PIN, "Open");
  w.cents(made.id, 5000);
  const person = await shop.read();
  w.offline = "after"; // it arrived, and this phone does not know
  await assert.rejects(shop.pay(person, ben, 300, PIN, "Pay"), TypeError);
  assert.equal(w.cents(H(ben)), 300);
  w.offline = null;
  await assert.rejects(shop.pay(person, ben, 300, PIN, "Pay"), { code: "counted" });
  assert.equal(w.cents(H(ben)), 300);
  // Never arrived: the same once more is the first time.
  const now = await shop.look(person.key);
  w.offline = "before";
  await assert.rejects(shop.pay(now, ben, 300, PIN, "Pay"), TypeError);
  w.offline = null;
  assert.equal((await shop.pay(now, ben, 300, PIN, "Pay")).cents, 4400);
  assert.equal(w.cents(H(ben)), 600);
});

test("another payment that arrives in the place of this one is not called paid", async () => {
  const w = phone(), { shop } = w, [ann, ben] = ["41".repeat(32), "42".repeat(32)];
  w.lie = softCard();
  w.cents((await shop.begin(PIN, "Open")).id, 5000);
  const person = await shop.read();
  w.late = true; // it waits somewhere on the way
  await assert.rejects(shop.pay(person, ann, 1000, PIN, "Pay"), { code: "not-carried" });
  await assert.rejects(shop.pay(person, ben, 500, PIN, "Pay"), { code: "counted" });
  assert.deepEqual([w.cents(H(ann)), w.cents(H(ben))], [1000, 0]);
});

test("whoever leaves the screen before the card was there pays nothing", async () => {
  const w = phone(), ben = "42".repeat(32), card = softCard();
  w.lie = card;
  w.cents((await w.shop.begin(PIN, "Open")).id, 5000);
  const person = await w.shop.read(), sent = w.sent.length, seen = card.state.seen.length;
  const gone = new AbortController();
  gone.abort();
  await assert.rejects(w.shopOf(gone.signal).pay(person, ben, 100, PIN, "Pay"), { name: "AbortError" });
  assert.deepEqual([w.sent.length, card.state.seen.length], [sent, seen], "the card was not even read");
  // Left while the card lay there: what it signed is not sent.
  const while_ = new AbortController(), send = card.send;
  card.send = (apdu) => { while_.abort(); return send(apdu); };
  await assert.rejects(w.shopOf(while_.signal).pay(person, ben, 100, PIN, "Pay"), { name: "AbortError" });
  assert.equal(w.sent.length, sent);
  assert.equal(w.cents(H(ben)), 0);
});

test("a card whose account never opened goes on from there", async () => {
  const w = phone(), { shop } = w;
  w.lie = softCard();
  w.offline = "before";
  await assert.rejects(shop.begin(PIN, "Open"), TypeError);
  const secret = w.lie.state.secret;
  assert.ok(secret);
  w.offline = null;
  await assert.rejects(shop.begin("314159", "Open"), { code: "wrong-pin" });
  const person = await shop.begin(PIN, "Open");
  assert.equal(w.lie.state.secret, secret, "the same key");
  assert.equal(person.account.status, "active");
  // With an account it is somebody's.
  await assert.rejects(shop.begin(PIN, "Open"), { code: "taken" });
});

test("another card than the one that was read signs nothing", async () => {
  const w = phone(), { shop } = w, [hers, his] = [softCard(), softCard()];
  w.lie = hers; const her = await shop.begin(PIN, "Open");
  w.lie = his; await shop.begin(PIN, "Open");
  w.cents(her.id, 500);
  const person = await shop.look(her.key);
  const before = his.state.seen.length;
  await assert.rejects(shop.pay(person, "42".repeat(32), 100, PIN, "Pay"), { code: "other-card" });
  assert.ok(his.state.seen.slice(before).every((apdu) => !apdu.startsWith("0020")), "it never got the PIN");
  w.lie = null;
  await assert.rejects(shop.pay(person, "42".repeat(32), 100, PIN, "Pay"), { name: "AbortError" });
});

test("what was fetched, what waits for a document, and what may not be paid", async () => {
  const w = phone(), { shop } = w;
  w.name = "others stand for them, no document"; w.born = [800];
  w.lie = softCard();
  const person = await shop.begin(PIN, "Open");
  assert.deepEqual([person.level, person.waitsCents, person.payCents], [1, 700, 0]);
  const more = await shop.claim(person, PIN, "Fetch");
  assert.deepEqual([more.cents, more.came], [800, true]);
  const same = await shop.claim(more, PIN, "Fetch");
  assert.deepEqual([same.cents, same.came], [800, false]);
  assert.equal((await shop.claim(same, PIN, "Fetch")).came, false, "the turn goes on");
  // In the first week, and while an account moves, a card pays nothing.
  for (const name of ["verified, in the new-member hold", "moving to a new key"]) {
    w.put(C.at.capitaAccount(person.id), account(name));
    assert.equal((await shop.look(person.key)).payCents, 0, name);
  }
});

test("whose phone may carry: an accredited helper, as long as the role runs", async () => {
  assert.equal(await phone().shop.mayCarry(), true);
  assert.equal(await phone({ helper: false }).shop.mayCarry(), false);
  assert.equal(await phone({ rules: RULES }).shop.mayCarry(), false, "off by rule");
  const w = phone();
  w.put(at.helper(H(ME)), K.u64le(NOW));
  assert.equal(await w.shop.mayCarry(), false, "over");
  // The role goes by the name the family had on the first phone.
  w.put(at.family(H(ME)), H("77".repeat(32)));
  w.put(at.helper(H("77".repeat(32))), K.u64le(NOW + 1));
  assert.equal(await w.shop.mayCarry(), true);
});

test("words for somebody without a document: from this phone, from a card, each once", async () => {
  const w = phone(), { shop } = w, who = "99".repeat(32);
  assert.deepEqual(await shop.words(who), { helper: false, others: 0, mine: false, done: false });
  assert.deepEqual(await shop.vouch(who, "Word"), { helper: true, others: 0, mine: true, done: false });
  await shop.vouch(who, "Word");
  assert.equal(w.acts.length, 1, "not said twice");
  w.lie = softCard();
  let neighbour = await shop.begin(PIN, "Open");
  assert.equal((await shop.vouchWith(neighbour, who, PIN, "Word")).others, 1);
  neighbour = await shop.look(neighbour.key);
  w.refuses = true;
  await assert.rejects(shop.vouchWith(neighbour, who, PIN, "Word"), { code: "not-carried" });
  // Nor does a helper's word count once the role is over, or anybody's who is barred.
  w.put(at.helper(H(ME)), K.u64le(NOW));
  assert.deepEqual(await shop.words(who), { helper: false, others: 1, mine: false, done: false });
  w.put(at.barred(neighbour.id), new Uint8Array(0));
  assert.equal((await shop.words(who)).others, 0);
  // A day later the words count no more, and each can be said again.
  w.clock += 86400;
  assert.deepEqual(await shop.words(who), { helper: false, others: 0, mine: false, done: false });
});

test("a verification reaches the account of the card only if the ledger holds it", async () => {
  const w = phone(), { shop } = w;
  w.lie = softCard();
  let person = await shop.begin(PIN, "Open");
  const birth = C.decodeAccount(w.store.get(h(C.at.capitaAccount(person.id)))).born;
  const claim = { issuer: 0, serial: "0x" + "01".repeat(16), subject: "0x" + person.hex, subjectRef: "0x" + "33".repeat(32), replaces: null, level: 1,
    residence: null, born: birth, attributes: [], issuedAt: 1800000000, expiresAt: 1831536000 };
  const answer = { call: "credential.present", from: null, claim, signature: "0x" + "44".repeat(64) };
  await assert.rejects(shop.present(person, answer, PIN, "Verify"), { code: "not-taken" });
  person = await shop.look(person.key);
  const held = new Uint8Array(4 + 16 + 32 + 32 + 1 + 1 + 1 + 1 + 1 + 8 + 1);
  held[85] = 1; held.set(u64(claim.issuedAt), 89);
  w.put(C.at.credential(person.id), held);
  // Without a document nobody gets older all at once.
  claim.born = "1950-05-17";
  assert.notEqual(birth, claim.born);
  const sent = w.sent.length;
  await assert.rejects(shop.present(person, answer, PIN, "Verify"), { code: "other-birthday", born: birth });
  assert.equal(w.sent.length, sent);
  // The same where the account of a lost card moves here, whatever the service said of it.
  const old = H("88".repeat(32));
  w.put(C.at.personAccount(H("33".repeat(32))), old);
  w.put(C.at.capitaAccount(old), account("verified, has paid"));
  await assert.rejects(shop.present(person, answer, PIN, "Verify"), { code: "other-birthday" });
  w.put(C.at.personAccount(H("33".repeat(32))), person.id);
  claim.born = birth;
  assert.equal((await shop.present(person, answer, PIN, "Verify")).level, 2);
  // A document corrects it. Presented twice, after an answer that got lost, it does no harm.
  Object.assign(claim, { born: "1950-05-17", level: 2 });
  w.offline = "after";
  await assert.rejects(shop.present(person, answer, PIN, "Verify"), TypeError);
  w.offline = null;
  assert.equal((await shop.present(person, answer, PIN, "Verify")).level, 2);
});
