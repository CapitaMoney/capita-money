// SPDX-License-Identifier: AGPL-3.0-only
// From looking around to an account (task 2.14, ADR 0181), without a
// screen: what is kept of an address and how long, which way a mail goes,
// what a year of the past says. Clicked through in Chrome: tests/access/.
import { test } from "node:test";
import assert from "node:assert/strict";
import { DIGITS, PLAY, mail, readAddress, readCode } from "../features/join/mail.js";
import { sumOf } from "../features/join/index.js";
import { arrivedCard } from "../features/wallet/years.js";
import { newBook, settleClaim, yearsArrived } from "../features/wallet/money.js";
import { describe as says } from "../features/wallet/logic.js";
import { fill } from "../core/words.js";

function phone(network = null) {
  const box = new Map(), clock = { now: 1_000_000 }, sent = [];
  const store = { get: (k) => box.get(k) ?? null, set: (k, v) => box.set(k, v), del: (k) => box.delete(k) };
  const D = {
    on: () => !!network, current: () => network,
    mailStart: async (to, lang) => { sent.push([to, lang]); return { session: "s1", minutes: 10 }; },
    mailConfirm: async (session, code) => { if (code !== "123456") throw Object.assign(new Error("no"), { code: code === "000000" ? "over" : "wrong-code" }); sent.push([session, code]); },
  };
  return { box, clock, sent, post: mail({ store, D, now: () => clock.now }), kept: () => [...box.values()].join() };
}
const refused = (code) => (e) => e.code === code;

test("addresses and codes as people type them", () => {
  for (const [typed, to] of [[" ada@example.org ", "ada@example.org"], ["a.b+c@mail.example.co.uk", "a.b+c@mail.example.co.uk"], ["o'neil_1@xn--mller-kva.de", "o'neil_1@xn--mller-kva.de"]]) assert.equal(readAddress(typed), to);
  for (const none of ["", null, "ada", "ada@", "@example.org", "ada@example", "a b@example.org", "a@b@example.org", "a@example..org", "a@example.org\nBcc: x@y.zz", "a,b@example.org", "<a@example.org>", "-a@example.org", "a@-example.org", "a@exa_mple.org", "a..b@example.org", "v\u0131ctim@example.org", "a\u200b@example.org", `${"x".repeat(65)}@example.org`, `${"x".repeat(250)}@example.org`]) assert.equal(readAddress(none), null, String(none));
  assert.equal(readCode(" 482 193 "), "482193");
  assert.equal(readCode("482-193"), "482193");
  for (const none of ["48219", "4821933", "48219a", "", null]) assert.equal(readCode(none), null);
});

test("the demo plays the mail, and forgets the address once the code was right", async () => {
  const { post, box, kept } = phone();
  assert.equal(post.way(), "play");
  assert.equal(post.done(), false);
  await assert.rejects(post.start("ada"), refused("unreadable"));
  await assert.rejects(post.confirm("123456"), refused("over"), "no mail, no code");
  await post.start("ada@example.org", "en");
  const { to, code } = post.waiting();
  assert.equal(to, "ada@example.org");
  assert.match(code, new RegExp(`^\\d{${DIGITS}}$`));
  await post.confirm(code);
  assert.ok(post.done());
  assert.equal(post.waiting(), null);
  assert.ok(!kept().includes("ada"), "nothing of the address stays");
  assert.deepEqual([...box.keys()], ["confirmed"]);
  post.forget();
  assert.equal(box.size, 0);
  assert.equal(post.done(), false);
});

test("a code ends: by itself, and after some wrong ones; the address goes with it", async () => {
  const { post, clock, kept } = phone();
  await post.start("ada@example.org", "en");
  clock.now += PLAY.minutes * 60000 + 1;
  assert.equal(post.waiting(), null);
  assert.ok(!kept().includes("ada"));
  await post.start("ada@example.org", "en");
  const wrong = post.waiting().code === "111111" ? "222222" : "111111";
  for (let i = 1; i < PLAY.tries; i++) await assert.rejects(post.confirm(wrong), refused("wrong-code"));
  await assert.rejects(post.confirm("12"), refused("wrong-code"), "what is no code costs no try");
  await assert.rejects(post.confirm(wrong), refused("over"));
  assert.ok(!kept().includes("ada"));
});

test("a network asks for an address only where its service can send the mail, and for its own network", async () => {
  assert.equal(phone({ audience: "0x1", checks: ["document"] }).post.done(), true, "nobody sends mails here: only a name");
  assert.equal(phone({ audience: "0x1", checks: ["email"], desk: 3 }).post.way(), null, "a front desk hands on documents only");
  const network = { audience: "0x1", checks: ["document", "email"] };
  const { post, sent, box } = phone(network);
  assert.equal(post.way(), "service");
  await post.start("ada@example.org", "de");
  assert.equal(post.waiting().code, null, "the phone does not know the code");
  await assert.rejects(post.confirm("654321"), refused("wrong-code"));
  assert.ok(post.waiting());
  await post.confirm("123 456");
  assert.deepEqual(sent, [["ada@example.org", "de"], ["s1", "123456"]]);
  assert.ok(post.done());
  network.audience = "0x2";
  assert.equal(post.done(), false, "another network, another confirmation");
  await post.start("ada@example.org", "de");
  await assert.rejects(post.confirm("000000"), refused("over"));
  assert.equal(box.has("waiting"), false, "what the service forgot, the phone forgets");
});

test("the years behind somebody, in words", () => {
  assert.equal(sumOf(1), "1");
  assert.equal(sumOf(4), "1 + 2 + 3 + 4");
  assert.equal(sumOf(45), "1 + 2 + … + 45");
});

test("a year of the past arrives: its screen and its line in the history", () => {
  const years = { on: true, backPayDays: 7 };
  const issuance = { years, policy: { payout: "age-ladder" }, dose: { workingAgeLid: false, elderlyFactorPpm: 1e6 }, workingFromAge: 18, pensionFromAge: 65,
    kids: { weightPpm: 1e6, ageLid: null, capCents: null }, working: { weightPpm: 1e6, ageLid: 18, capCents: null }, pension: { weightPpm: 1e6, ageLid: null, capCents: null }, gni: [], gniDefaultCents: 24000 };
  const view = (paid, on = true) => ({ account: { country: null, years: { paid, until: 30, since: 0, proven: [], lockedCents: 0 } }, today: { doseStepCents: 100 }, rules: [{ validFrom: 0, issuance: { ...issuance, years: { ...years, on } } }] });
  assert.deepEqual(yearsArrived(view([1]), view([1, 2, 3]), 1e6).map((y) => y.year), [2, 3]);
  assert.deepEqual(yearsArrived(null, view([0, 1, 31]), 1e6).map((y) => y.year), [1], "neither the newborn nor a birthday");
  assert.deepEqual(yearsArrived(view([]), view([1], false), 1e6), [], "switched off");
  // What came besides the years has a line of its own, and every sum is the ledger's.
  const book = { ...newBook("a"), cents: 100 }, lines = (b) => b.history.map((h) => [h.kind, h.cents]);
  const came = [{ year: 2, cents: 250 }, { year: 3, cents: 400 }];
  const after = { ...view([1, 2, 3]), cents: 100 + 650 + 4650 };
  assert.deepEqual(lines(settleClaim(book, after, 1e6, came, "birthday")), [["birthday", 4650], ["year", 650]]);
  assert.equal(settleClaim(book, after, 1e6, came, "birthday").cents, after.cents);
  assert.deepEqual(lines(settleClaim(book, { ...after, cents: 750 }, 1e6, came, "birthday")), [["year", 650]]);
  assert.deepEqual(lines(settleClaim(book, after, 1e6, [], "welcome")), [["welcome", 5300]]);
  // Each year with the numbers of the day it fell due, not today's.
  const DAY = 86400, two = view([1]), step = (doseStepCents) => ({ doseStepCents });
  Object.assign(two.account, { status: "active", paidUntil: 0, level: 2, levelUntil: null });
  Object.assign(two, { days: { 7: step(150), 14: step(200) } });
  two.rules[0].ripening = 0; two.rules[0].issuance.minLevel = 0; two.rules[0].issuance.years.backPayDays = 7;
  const priced = yearsArrived(two, { ...view([1, 2, 3]), today: step(999) }, 15 * DAY * 1000);
  const [a, b] = priced.map((y) => y.cents);
  assert.ok(a > 0 && b > a && b < 1000, `${a}, ${b}`);
  const f = { t: fill, day: () => "2 January" };
  assert.deepEqual(arrivedCard({ year: 1 }, { year: 2, t: 5 }, 29, f), { title: "Year 1 has arrived", text: "The first year of your life, paid once.", next: "Year 2 comes on 2 January." });
  assert.equal(arrivedCard({ year: 2 }, { year: 3, cents: 300 }, 27, f).next, "Year 3 came with it.");
  assert.match(arrivedCard({ year: 30 }, null, 0, f).next, /complete/);
  assert.equal(says({ kind: "year", years: [{ year: 2 }] }, fill), "Year 2 of your life");
  assert.equal(says({ kind: "year", years: [{ year: 2 }, { year: 3 }, { year: 4 }] }, fill), "Years 2 to 4 of your life");
});
