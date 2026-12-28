// SPDX-License-Identifier: AGPL-3.0-only
// The money of an account on the ledger as the screens show it (money.js),
// and the payment code (device.js). What a claim brings is checked against
// the runtime's own numbers in chain-read.test.mjs.
import test from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { RULES } from "../features/wallet/logic.js";
import * as M from "../features/wallet/money.js";
import * as D from "../core/device.js";

const DAY = 86400;
const T0 = 1800000000; // 15 January 2027, seconds
// The presets of rules/alpha.toml (payout schedule, ADR 0036), a short GNI table.
const group = (ageLid = null, capCents = null) => ({ weightPpm: 1000000, ageLid, capCents });
const issuance = {
  minLevel: 1, workingFromAge: 18, pensionFromAge: 65, kids: group(), working: group(18), pension: group(),
  gniDefaultCents: 24000, gni: [{ country: "DE", cents: 6020000, year: 2025 }, { country: "BI", cents: 24000, year: 2025 }],
  stepCents: 1, backingTargetPpm: 1000000, ceilingStartCents: 100, ceilingMaxCents: 400, holdDays: 400, seedCents: 100,
};
const rules = [{ version: 2, validFrom: 0, issuance, claimWindow: 14 * DAY, ripening: 0 }];
// The live numbers of a day: what one weighted year is paid is min(baseline, ceiling).
const numbers = (baselineCents, ceilingCents = 100) => ({
  verifiedMembers: 35, expectedNewMembers: 0, revenueCents: 66500, circulationCents: 3500, roomCents: 63000,
  totalAgeWeight: 630000000, baselineCents, ceilingCents, change: { kind: "same", cents: 0 },
});
const BIRTHDAY = Date.UTC(2027, 4, 17) / 1000;
const BDAY = Math.floor(BIRTHDAY / DAY);
const account = (over = {}) => ({
  person: true, status: "active", openedAt: T0, level: 1, levelUntil: T0 + 300 * DAY, country: null, born: "1990-05-17",
  welcomed: true, paidUntil: T0, lastClaim: T0, carriedCents: 0, carriedRipeAt: 0, moves: 2, ...over,
});
const view = (over = {}, cents = 3700, days = { [BDAY]: numbers(100) }, today = numbers(100)) =>
  ({ cents, account: account(over), rules, days, today });
const ms = (secs) => secs * 1000;

test("what may be sent is the balance", () => {
  assert.equal(M.spendableCents(view()), 3700);
  assert.equal(M.spendableCents(view({}, -5)), 0);
  assert.equal(M.spendableCents({ cents: 0, account: null, rules }), 0);
  assert.equal(M.spendableCents(null), 0);
  // Frozen or locked: nothing can be sent, and the screen says why (ADR 0028).
  assert.equal(M.statusNote(view()), "");
  for (const status of ["frozen", "holder-frozen", "disputed", "moving", "closed"]) {
    assert.equal(M.spendableCents(view({ status })), 0, status);
    assert.ok(M.statusNote(view({ status })).length > 0, status);
    assert.equal(M.claimableCents(view({ status }), ms(BIRTHDAY + 5)), 0, status);
  }
});

test("without a verification the account says when it closes by itself (ADR 0193)", () => {
  const toml = readFileSync(new URL("../../rules/alpha.toml", import.meta.url), "utf8");
  const dial = (name) => JSON.parse(toml.match(new RegExp(`\\[accounts\\.${name}\\]\\nvalue = (.+)`))[1]);
  assert.deepEqual([RULES.closes, RULES.closesAfterYears, RULES.closesNoticeDays], [dial("closes"), dial("closes_after_years"), dial("notice_days")]);
  const on = { ...RULES, closes: true };
  const lapsedDay = Math.floor(Date.UTC(2027, 4, 17) / 86400000), then = Date.UTC(2027, 5, 1), end = Date.UTC(2037, 4, 16);
  const run = (over = {}) => ({ ...view({ levelUntil: Date.UTC(2027, 4, 16) / 1000, ...over }), lapsedDay });
  assert.equal(M.closesOn(run(), then, on), end, "3652 days: the ledger counts them");
  assert.equal(M.closesOn(run({ status: "holder-frozen" }), then, on), end);
  assert.equal(M.closesOn(run({ level: 0, levelUntil: null }), then, on), end, "taken back");
  assert.equal(M.closesOn(run(), then), RULES.closes ? end : null, "off");
  assert.equal(M.closesOn(run(), Date.UTC(2027, 4, 15), on), null, "its last day is still running");
  assert.equal(M.closesOn({ ...run(), lapsedDay: null }, then, on), null);
  for (const status of ["closed", "frozen", "moving", "disputed"]) assert.equal(M.closesOn(run({ status }), then, on), null, status);
  assert.equal(M.closesSoon(run(), Date.UTC(2036, 4, 15), on), null, "nothing in the news before");
  assert.equal(M.closesSoon(run(), Date.UTC(2036, 4, 17), on), end);
  assert.match(M.statusNote({ ...view({ status: "closed" }), rested: true }), /Verify again/);
  assert.doesNotMatch(M.statusNote(view({ status: "closed" })), /Verify/);
});

test("verified while the level holds and the account is active", () => {
  assert.ok(M.isVerified(view(), ms(T0 + DAY)));
  assert.ok(!M.isVerified(view(), ms(T0 + 300 * DAY)), "run out");
  assert.ok(!M.isVerified(view({ level: 0, levelUntil: null, person: false }), ms(T0)));
  assert.ok(!M.isVerified(view({ status: "frozen" }), ms(T0)));
  assert.ok(M.isVerified(view({ levelUntil: null }), ms(T0 + 9000 * DAY)), "a level without end");
  assert.ok(!M.isVerified({ cents: 0, account: null, rules }, ms(T0)));
  assert.ok(!M.isVerified(null, ms(T0)));
  assert.equal(M.daysLeft(view(), ms(T0)), 300);
  assert.equal(M.daysLeft(view(), ms(T0 + 400 * DAY)), 0);
  assert.equal(M.daysLeft(view({ level: 0, levelUntil: null }), ms(T0)), null);
  assert.ok(M.wasVerified(view({ level: 1 })) && !M.wasVerified(view({ person: false })));
});

test("age groups, weights and caps are those of the core", () => {
  assert.equal(M.ageWeight(issuance, 10), 10000000, "kids by age");
  assert.equal(M.ageWeight(issuance, 37), 18000000, "working age at most 18");
  assert.equal(M.ageWeight(issuance, 70), 70000000, "pension age by age");
  assert.equal(M.birthdayPayout(issuance, 37, null, 100), 1800);
  assert.equal(M.birthdayPayout(issuance, 37, null, 133), 2394);
  // At the highest ceiling a 90-year-old: 360, capped at the GNI of the residence.
  assert.equal(M.birthdayPayout(issuance, 90, "DE", 400), 36000);
  assert.equal(M.birthdayPayout(issuance, 90, "BI", 400), 24000);
  assert.equal(M.birthdayPayout(issuance, 90, null, 400), 24000, "unknown residence: the lowest");
  assert.equal(M.birthdayPayout(issuance, 90, "FR", 400), 24000, "a country not listed: the default");
  // A lowered cap, never above the GNI.
  const lowered = { ...issuance, working: group(18, 1000) };
  assert.equal(M.yearlyCap(lowered, 37, "DE"), 1000);
  assert.equal(M.yearlyCap({ ...issuance, working: group(18, 99999) }, 37, "BI"), 24000);
  assert.equal(M.paidOf(numbers(140)), 100, "above the ceiling the rest stays unissued");
  assert.equal(M.paidOf(numbers(40)), 40, "a drought pays the baseline");
  assert.equal(M.paidOf(null), null);
});

test("the payout formula of the rules decides the weight (ADR 0037)", () => {
  const byAge = { ...issuance, policy: { payout: "age-weight" } };
  const flat = { ...issuance, policy: { payout: "flat-per-person" } };
  assert.equal(M.ageWeight(byAge, 40), 18000000);
  assert.equal(M.ageWeight(flat, 40), 1000000);
  assert.equal(M.ageWeight(flat, 90), 1000000);
  // At 4.00 a weighted year: 4.00 for everyone, the cap still holds.
  assert.equal(M.birthdayPayout(flat, 90, "BI", 400), 400);
  assert.equal(M.birthdayPayout(byAge, 90, "BI", 400), 24000);
});

test("the age ladder pays its step for every year of age (ADR 0050)", () => {
  const dose = { workingAgeLid: false, elderlyFactorPpm: 1000000 };
  const ladder = (change) => ({ ...issuance, policy: { payout: "age-ladder" }, dose: { ...dose, ...change } });
  assert.equal(M.ageWeight(ladder({}), 40), 40000000);
  assert.equal(M.ageWeight(ladder({ workingAgeLid: true }), 40), 18000000);
  assert.equal(M.ageWeight(ladder({ elderlyFactorPpm: 1500000 }), 80), 120000000);
  assert.equal(M.ageWeight(ladder({ elderlyFactorPpm: 1500000 }), 64), 64000000);
  assert.equal(M.paidOf({ ...numbers(0), doseStepCents: 200 }), 200, "no sale needed");
  assert.equal(M.paidOf({ ...numbers(40), doseStepCents: null }), 40);
  assert.equal(M.birthdayPayout(ladder({}), 40, "BI", 200), 8000);
});

test("the next birthday brings, at today's numbers, the age weight", () => {
  const next = M.nextBirthday(view(), ms(T0));
  assert.deepEqual(next, { t: ms(BIRTHDAY), age: 37, cents: 1800 });
  assert.equal(M.nextBirthday(view({}, 0, {}, numbers(0)), ms(T0)).cents, 0, "no room: nothing, no promise");
  assert.equal(M.nextBirthday(view({}, 0, {}, null), ms(T0)).cents, 0, "numbers not read: nothing");
  assert.equal(M.nextBirthday(view({ born: "1960-02-01" }), ms(T0)).cents, 6700, "pension age");
  assert.equal(M.nextBirthday(view({ born: null }), ms(T0)), null);
  // On the birthday itself the next one is a year away.
  assert.equal(M.nextBirthday(view(), ms(BIRTHDAY)).age, 38);
  // Born on 29 February: 1 March in a year without it.
  assert.equal(M.nextBirthday(view({ born: "1996-02-29" }), ms(T0)).t, Date.UTC(2027, 2, 1));
});

test("a birthday is due from its first second, for two weeks, once, if verified that day", () => {
  assert.equal(M.birthdaysDue(view(), ms(BIRTHDAY - 1)), 0);
  assert.equal(M.birthdaysDue(view(), ms(BIRTHDAY)), 1800);
  assert.equal(M.birthdaysDue(view(), ms(BIRTHDAY + 14 * DAY - 1)), 1800);
  // At the numbers of the birthday itself, not today's.
  assert.equal(M.birthdaysDue(view({}, 0, { [BDAY]: numbers(50) }, numbers(100)), ms(BIRTHDAY + 5)), 900);
  // The day not read (or not closed yet): today's numbers stand in.
  assert.equal(M.birthdaysDue(view({}, 0, {}, numbers(30)), ms(BIRTHDAY + 5)), 540);
  assert.deepEqual(M.birthdayDays(view(), ms(BIRTHDAY + 5)), [BDAY]);
  assert.deepEqual(M.birthdayDays(view(), ms(BIRTHDAY - 1)), []);
  assert.equal(M.birthdaysDue(view(), ms(BIRTHDAY + 14 * DAY + 1)), 0, "lapsed");
  const none = { ...view(), rules: [{ ...rules[0], claimWindow: 0 }] };
  assert.equal(M.birthdaysDue(none, ms(BIRTHDAY + 200 * DAY)), 1800, "no claim window");
  assert.equal(M.birthdaysDue(view({ paidUntil: BIRTHDAY + 5 }), ms(BIRTHDAY + DAY)), 0, "claimed");
  assert.equal(M.birthdaysDue(view({ levelUntil: BIRTHDAY - DAY }), ms(BIRTHDAY + 5)), 0, "verification had run out");
  assert.equal(M.birthdaysDue(view({ born: null }), ms(BIRTHDAY + 5)), 0);
  assert.equal(M.birthdaysDue(view({ status: "frozen" }), ms(BIRTHDAY + 5)), 0);
  assert.equal(M.birthdaysDue({ cents: 0, account: null, rules }, ms(BIRTHDAY + 5)), 0);
  assert.equal(M.birthdaysDue({ cents: 0, account: account(), rules: [] }, ms(BIRTHDAY + 5)), 0);
  // A rule change counts from its day: the rules in force on the birthday.
  const heavier = { ...issuance, working: { ...group(18), weightPpm: 2000000 } };
  const later = [...rules, { ...rules[0], version: 3, validFrom: BIRTHDAY + DAY, issuance: heavier }];
  const days = { [BDAY]: numbers(100) };
  assert.equal(M.birthdaysDue({ cents: 0, account: account(), rules: later, days }, ms(BIRTHDAY + 2 * DAY)), 1800);
  assert.equal(M.rulesAt(later, BIRTHDAY + 2 * DAY).version, 3);
  // Money that ripens is due only once ripe.
  const ripening = [{ ...rules[0], ripening: DAY }];
  assert.equal(M.birthdaysDue({ cents: 0, account: account(), rules: ripening, days }, ms(BIRTHDAY + 5)), 0);
  assert.equal(M.birthdaysDue({ cents: 0, account: account(), rules: ripening, days }, ms(BIRTHDAY + DAY)), 1800);
});

test("a claim is worth sending for birthdays due and for what the ledger set aside", () => {
  assert.equal(M.claimableCents(view(), ms(BIRTHDAY - 1)), 0);
  assert.equal(M.claimableCents(view(), ms(BIRTHDAY + 5)), 1800);
  // Verified again after the birthday, before claiming: the birthday waits, set aside.
  const renewed = { paidUntil: BIRTHDAY + DAY, carriedCents: 1800, carriedRipeAt: BIRTHDAY + DAY };
  assert.equal(M.birthdaysDue(view(renewed), ms(BIRTHDAY + 2 * DAY)), 0);
  assert.equal(M.claimableCents(view(renewed), ms(BIRTHDAY + 2 * DAY)), 1800);
  assert.equal(M.claimableCents(view({ ...renewed, carriedRipeAt: BIRTHDAY + 9 * DAY }), ms(BIRTHDAY + 2 * DAY)), 0, "not ripe yet");
  assert.equal(M.claimableCents(view({ ...renewed, status: "frozen" }), ms(BIRTHDAY + 2 * DAY)), 0);
  assert.equal(M.claimableCents(null, ms(BIRTHDAY)), 0);
});

test("the book notes what this device did and one line for what came from elsewhere", () => {
  let book = M.newBook("aa");
  // Not opened yet: nothing to write down.
  book = M.settle(book, { cents: 0, account: null, rules }, 1);
  assert.deepEqual([book.cents, book.history], [null, []]);
  // First sight: opened, nothing yet.
  book = M.settle(book, view({}, 0), 2);
  assert.deepEqual([book.cents, book.history], [0, []]);
  // The verification brought the welcome gift; then Capita came in.
  book = M.settle(book, view({}, 100), 3, { kind: "welcome" });
  assert.deepEqual(book.history.at(-1), { t: 3, kind: "welcome", cents: 100 });
  book = M.settle(book, view({}, 3700), 3, { kind: "in" });
  // Nothing changed: nothing written, the view kept.
  const same = M.settle(book, view({ moves: 9 }, 3700), 4);
  assert.equal(same.history, book.history);
  assert.equal(same.view.account.moves, 9);
  // A payment made here, with the name from the code.
  book = M.settle(same, view({}, 2450), 5, { kind: "out", who: "Anna" });
  assert.deepEqual(book.history.at(-1), { t: 5, kind: "out", cents: -1250, who: "Anna" });
  // Money that came, and money another device of the account paid.
  book = M.settle(book, view({}, 2650), 6);
  assert.deepEqual(book.history.at(-1), { t: 6, kind: "in", cents: 200 });
  book = M.settle(book, view({}, 2600), 7);
  assert.deepEqual(book.history.at(-1), { t: 7, kind: "out", cents: -50 });
  assert.equal(book.cents, 2600);
  // A device that joins an account later: what is there, in one line.
  const joined = M.settle(M.newBook("aa"), view({}, 2600), 8);
  assert.deepEqual(joined.history, [{ t: 8, kind: "before", cents: 2600 }]);
  // … or verified before the first look: the welcome gift.
  const fresh = M.settle(M.newBook("aa"), view({}, 100), 9, { kind: "welcome" });
  assert.deepEqual(fresh.history, [{ t: 9, kind: "welcome", cents: 100 }]);
  // The history does not grow without end.
  let long = book;
  for (let i = 0; i < 300; i++) long = M.settle(long, view({}, 2600 + (i % 2)), 10 + i);
  assert.equal(long.history.length, 200);
});

test("people paid before are remembered, latest first, each once", () => {
  let book = M.newBook("aa");
  for (const n of ["a", "b", "c", "d", "e", "f", "g"]) book = M.remember(book, n.toUpperCase(), n.repeat(64));
  book = M.remember(book, "Bea", "b".repeat(64));
  assert.deepEqual(book.people.map((p) => p.name), ["Bea", "G", "F", "E", "D", "C"]);
});

test("a payment code carries account, name and amount – and reads back", () => {
  const mine = "ab".repeat(32);
  const kept = { node: "http://node:9944", service: "http://service:8787/", account: mine, key: { kind: "ed25519" } };
  Object.defineProperty(globalThis, "localStorage", { configurable: true, value: { getItem: () => JSON.stringify(kept), setItem() {}, removeItem() {} } });
  D.load();
  const code = D.payCode("Anna Müller", 1250);
  assert.deepEqual(D.readCode(code), { what: "pay", account: mine, name: "Anna Müller", cents: 1250, sameService: true });
  assert.equal(D.readCode(D.payCode("Ben")).cents, null);
  // Another network's code is told apart; an amount that is none is no amount.
  assert.equal(D.readCode(code.replace("service%3A8787", "other%3A1")).sameService, false);
  for (const c of ["0", "-5", "12.5", "1e3", "9999999999"]) assert.equal(D.readCode(`capita:pay?a=${mine}&c=${c}`).cents, null, c);
  assert.equal(D.readCode(`capita:pay?a=${mine.slice(2)}`), null, "not an account");
  assert.equal(D.readCode(`capita:pay?a=${mine.toUpperCase()}`), null);
  assert.equal(D.readCode("capita:demo/Anna?amount=5").what, "demo");
  assert.equal(D.readCode("https://example.org/?a=1"), null);
});

test("a lapsed account is one verified before and not now", () => {
  assert.equal(M.isLapsed(view(), ms(T0)), false);
  assert.equal(M.isLapsed(view(), ms(T0 + 301 * DAY)), true);
  assert.equal(M.isLapsed(view({ person: false, level: 0, levelUntil: null }), ms(T0)), false);
});

test("the new-member hold keeps the welcome gift until it ends, then a claim releases it (ADR 0044)", () => {
  const held = view({ heldUntil: T0 + 7 * DAY, carriedCents: 100, carriedRipeAt: T0, paidUntil: T0 }, 0);
  assert.equal(M.isHeld(held, ms(T0 + DAY)), true);
  assert.equal(M.claimableCents(held, ms(T0 + DAY)), 0);
  assert.equal(M.releases(held, ms(T0 + DAY)), false);
  assert.equal(M.isHeld(held, ms(T0 + 7 * DAY)), false);
  assert.equal(M.releases(held, ms(T0 + 7 * DAY)), true);
  assert.equal(M.claimableCents(held, ms(T0 + 7 * DAY)), 100);
  // Released: no hold any more.
  const after = view({ heldUntil: null }, 100);
  assert.equal(M.heldUntil(after), null);
  assert.equal(M.releases(after, ms(T0 + 8 * DAY)), false);
});

test("the missed-Capita counter: the gift that waits, and birthdays without a verification (rule 5, task 2.14)", () => {
  // Never verified: no date of birth is known, only the welcome gift waits.
  const fresh = view({ person: false, level: 0, levelUntil: null, born: null, welcomed: false });
  assert.deepEqual(M.missed(fresh, ms(T0 + 900 * DAY)), { gift: 100, birthdays: 0, cents: 0 });
  // Verified: nothing is missed, whatever the birthdays.
  assert.deepEqual(M.missed(view(), ms(BIRTHDAY + DAY)), { gift: 0, birthdays: 0, cents: 0 });
  // Run out before the birthday: it would have paid 18 weighted years (working age) at the day's 1.00.
  const lapsed = view({ levelUntil: BIRTHDAY - DAY });
  assert.deepEqual(M.missed(lapsed, ms(BIRTHDAY - 1)), { gift: 0, birthdays: 0, cents: 0 }, "not yet");
  assert.deepEqual(M.missed(lapsed, ms(BIRTHDAY)), { gift: 0, birthdays: 1, cents: 1800 });
  assert.deepEqual(M.missedDays(lapsed, ms(BIRTHDAY)), [BDAY]);
  // Each at the numbers of its own day; a birthday held under a verification does not count.
  const later = Math.floor(Date.UTC(2028, 4, 17) / 1000 / DAY);
  const two = view({ levelUntil: BIRTHDAY - DAY }, 0, { [BDAY]: numbers(100), [later]: numbers(50) });
  assert.equal(M.missed(two, ms(later * DAY)).cents, 1800 + 900);
  assert.equal(M.missed(view({ levelUntil: BIRTHDAY + 1 }), ms(BIRTHDAY + DAY)).birthdays, 0);
  assert.deepEqual(M.missed({ cents: 0, account: null, rules }, ms(T0)), { gift: 0, birthdays: 0, cents: 0 });
});

// ------------------------------------------------ every year of life pays once (ADR 0120)

const step = (kind, years, open = true) => ({ kind, years, open });
const EVERY = ["email", "selfie", "document", "bank-cent", "address-letter", "face-check"];
/** Owner O150: e-mail, then the document; the past flows in, a year a week. */
const FLOW = { on: true, steps: [step("email", 0), step("document", 0), step("bank-cent", 1, false)], fullFrom: "document", backPayDays: 7, nextYearDays: 365 };
/** Owner O149: every step claims a year. */
const STEPS = { ...FLOW, steps: EVERY.map((k) => step(k, k === "email" ? 0 : 1)), backPayDays: 0 };
const upTo = (n) => Array.from({ length: n }, (_, i) => i + 1);
const withYears = (yearRules, mine, over = {}, cents = 0) => {
  const v = view({ welcomed: false, ...over, years: { proven: [], paid: [], until: null, since: T0, lockedCents: 0, ...mine } }, cents);
  const dose = { workingAgeLid: false, elderlyFactorPpm: 1000000 };
  v.rules = [{ ...rules[0], claimWindow: 0, issuance: { ...issuance, policy: { payout: "age-ladder" }, dose, years: yearRules } }];
  return v;
};

test("the past flows in, a year of life a week, while the check holds", () => {
  const v = withYears(FLOW, { proven: ["document"], until: 36 });
  assert.equal(M.pastDue(v, ms(T0 + 7 * DAY - 1)), 0);
  assert.equal(M.pastDue(v, ms(T0 + 7 * DAY)), 100);
  assert.equal(M.pastDue(v, ms(T0 + 21 * DAY)), 600, "1 + 2 + 3");
  assert.deepEqual(M.nextPast(v, ms(T0)), { year: 1, t: ms(T0 + 7 * DAY), cents: 100 });
  assert.equal(M.yearsLeft(v), 36);
  // The check ran out after 10 days: one year came, no other.
  const short = withYears(FLOW, { proven: ["document"], until: 36 }, { levelUntil: T0 + 10 * DAY });
  assert.equal(M.pastDue(short, ms(T0 + 100 * DAY)), 100);
  // All of childhood is paid, or the rules have it off: nothing flows.
  assert.equal(M.pastDue(withYears(FLOW, { paid: upTo(36), until: 36 }), ms(T0 + 100 * DAY)), 0);
  assert.equal(M.pastDue(withYears({ ...FLOW, on: false }, { until: 36 }), ms(T0 + 100 * DAY)), 0);
  assert.equal(M.nextPast(withYears({ ...FLOW, on: false }, { until: 36 }), ms(T0)), null);
  // The years began on the chain long after this member came: the first is
  // due at once, as on the ledger, then one a week.
  const member = withYears(FLOW, { until: 36, paid: upTo(1) });
  const [on] = member.rules;
  const began = T0 + 50 * DAY;
  member.rules = [{ ...on, issuance: { ...on.issuance, years: { ...FLOW, on: false } } }, { ...on, validFrom: began }];
  assert.equal(M.pastDue(member, ms(began - 1)), 0);
  assert.equal(M.pastDue(member, ms(began)), 200);
  assert.equal(M.pastDue(member, ms(began + 7 * DAY)), 500);
  assert.equal(M.nextPast(member, ms(began)).t, ms(began));
});

test("a birthday paid before does not pay again, and none pays before the document", () => {
  const due = (mine) => M.birthdaysDue(withYears(FLOW, mine), ms(BIRTHDAY + 5));
  assert.equal(due({ until: 36 }), 3700);
  assert.equal(due({ until: 36, paid: [37] }), 0);
  assert.equal(due({ until: 40, paid: upTo(38) }), 0);
  assert.equal(due({ until: null }), 0);
});

test("what came before the document stays in the account", () => {
  const v = withYears(STEPS, { proven: ["selfie"], paid: upTo(1), lockedCents: 100 }, {}, 150);
  assert.equal(M.lockedCents(v), 100);
  assert.equal(M.spendableCents(v), 50, "what somebody sent is free");
  // Still waiting for the hold: not in the balance yet, nothing to subtract.
  assert.equal(M.spendableCents(withYears(STEPS, { paid: upTo(1), lockedCents: 100 }, { carriedCents: 100 }, 50)), 50);
});

test("one card at a time: the next step, in the order of the rules", () => {
  const next = (yearRules, mine, over, offered = EVERY, at = T0) => M.nextStep(withYears(yearRules, mine, over), ms(at), offered);
  // O150: the e-mail brings nothing, the card is the document.
  assert.deepEqual(next(FLOW, {}), { kind: "document", year: null, cents: 0, t: ms(T0) });
  assert.equal(next(FLOW, { proven: ["document"], until: 36 }), null, "a closed step has no card");
  // O149: year by year.
  assert.deepEqual(next(STEPS, {}), { kind: "selfie", year: 1, cents: 100, t: ms(T0) });
  assert.deepEqual(next(STEPS, { proven: ["selfie"], paid: upTo(1) }), { kind: "document", year: 2, cents: 200, t: ms(T0) });
  assert.equal(next(STEPS, { proven: ["selfie", "document"], paid: upTo(2), until: 36 }).kind, "bank-cent");
  assert.equal(next(STEPS, { proven: ["selfie", "document"], paid: upTo(2), until: 2 }), null, "a child of two has no third year");
  // Who stops: the yearly look into the camera, when the year is over.
  const stopped = { proven: ["selfie"], paid: upTo(1) };
  assert.deepEqual(next(STEPS, stopped, {}, ["face-check"]), { kind: "face-check", year: 2, cents: 200, t: ms(T0 + 365 * DAY) });
  // Only what the identity service can check; nothing while off or locked.
  assert.equal(next(STEPS, {}, {}, []), null);
  assert.equal(next({ ...STEPS, on: false }, {}), null);
  assert.equal(next(STEPS, {}, { status: "holder-frozen" }), null);
  // Nobody opened the account yet: the first card is there already.
  assert.equal(M.nextStep({ ...withYears(FLOW, {}), account: null }, ms(T0), EVERY).kind, "document");
});

test("what a device kept from before the years of life still shows", () => {
  const old = view();
  assert.equal(M.spendableCents(old), 3700);
  assert.equal(M.pastDue(old, ms(BIRTHDAY)), 0);
  assert.equal(M.nextStep(old, ms(T0), EVERY), null);
  assert.equal(M.nextPast(old, ms(T0)), null);
});

test("every card has its words, in English and German", async () => {
  const { readFileSync } = await import("node:fs");
  const { stepCard, pastCard } = await import("../features/wallet/years.js");
  const { t, useLanguage } = await import("../core/words.js");
  const say = { t, money: (c) => (c / 100).toFixed(2), day: () => "1.1." };
  const de = JSON.parse(readFileSync(new URL("../lang/de.json", import.meta.url), "utf8"));
  const cards = () => [
    ...EVERY.map((kind) => stepCard({ kind, year: 3, cents: 300, t: 0 }, say, 1)),
    stepCard({ kind: "document", year: null, cents: 0, t: 0 }, say, 1),
    stepCard({ kind: "face-check", year: 3, cents: 300, t: 9 }, say, 1),
    pastCard({ year: 3, t: 0, cents: 300 }, 5, say),
    pastCard({ year: 3, t: 0, cents: 300 }, 1, say),
  ];
  const english = cards();
  try {
    useLanguage("de", de);
    const german = cards();
    english.forEach((c, i) => {
      for (const part of ["title", "text"]) {
        assert.ok(c[part] && german[i][part] && c[part] !== german[i][part], `${i} ${part}`);
        assert.ok(!/[{}]/.test(c[part] + german[i][part]), `${i} ${part}`);
      }
    });
    assert.match(german[3].title, /^Ihr 3\. Lebensjahr abholen: 3\.00 /);
  } finally {
    useLanguage("en", {});
  }
});
