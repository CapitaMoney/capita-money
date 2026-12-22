// SPDX-License-Identifier: AGPL-3.0-only
// Run: node --test app/tests/
import test from "node:test";
import assert from "node:assert/strict";
import * as L from "../features/wallet/logic.js";

const T0 = Date.UTC(2026, 10, 14, 9, 0, 0);
const DAY = 86400000;

test("a new account holds nothing: Capita come with the verification", () => {
  const s = L.newAccount("  Anna   Müller ", T0);
  assert.equal(s.name, "Anna Müller");
  assert.equal(s.balanceCents, 0);
  assert.equal(L.spendableCents(s), 0);
  assert.deepEqual(s.history, []);
  assert.throws(() => L.newAccount("   ", T0));
});

test("the verification costs no Capita", () => {
  const s = L.verify(L.newAccount("Ben", T0), T0);
  assert.equal(s.balanceCents, 0);
  assert.ok(L.isVerified(s, T0 + DAY));
  assert.equal(L.daysLeft(s, T0), 365);
  assert.equal(L.verify(s, T0 + DAY), s, "verifying twice changes nothing");
});

test("no debt: nothing can be sent beyond what is there", () => {
  const s = L.newAccount("Cem", T0);
  assert.throws(() => L.send(s, "Dana", 1, T0), /funds/);
  const r = L.receive(s, "Dana", 250, T0);
  assert.equal(L.spendableCents(r), 250);
  const out = L.send(r, "Dana", 250, T0);
  assert.equal(out.balanceCents, 0);
  assert.throws(() => L.send(out, "Dana", 1, T0), /funds/);
  assert.throws(() => L.send(r, "Dana", 0, T0), /amount/);
  assert.throws(() => L.send(r, "Dana", 1.5, T0), /amount/);
});

const BORN = "1990-05-17"; // 36 on T0 (14 November 2026)
const at = (y, m, d, h = 0) => Date.UTC(y, m - 1, d, h);

test("age and birthdays follow the calendar, in UTC", () => {
  assert.equal(L.ageAt(BORN, T0), 36);
  assert.equal(L.ageAt(BORN, at(2027, 5, 16, 23)), 36);
  assert.equal(L.ageAt(BORN, at(2027, 5, 17)), 37);
  assert.equal(L.ageAt(BORN, at(1980, 1, 1)), 0);
  assert.equal(L.birthdayAt(BORN, 37), at(2027, 5, 17));
  // Born on 29 February: 1 March in a year without that day.
  assert.equal(L.birthdayAt("1996-02-29", 31), at(2027, 3, 1));
  assert.equal(L.birthdayAt("1996-02-29", 32), at(2028, 2, 29));
  assert.equal(L.ageAt("1996-02-29", at(2027, 2, 28, 23)), 30);
  assert.equal(L.ageAt("1996-02-29", at(2027, 3, 1)), 31);
  assert.ok(L.isDate("2028-02-29"));
  for (const no of ["2027-02-29", "1990-13-01", "17.05.1990", "", null]) assert.ok(!L.isDate(no), String(no));
});

test("the first verification brings the welcome gift, once", () => {
  const s = L.verify(L.newAccount("Eva", T0), T0, BORN);
  assert.equal(s.balanceCents, 100);
  assert.equal(s.born, BORN);
  assert.ok(s.firstPaid);
  assert.deepEqual(s.history.at(-1), { t: T0, kind: "welcome", cents: 100 });
  // Verified again a year later: no second time.
  const later = T0 + 366 * DAY;
  const again = L.verify(L.collect(s, later).state, later, BORN);
  assert.equal(again.history.filter((h) => h.kind === "welcome").length, 1);
});

test("without a date of birth nothing comes by age, until one is known", () => {
  let s = L.verify(L.newAccount("Noa", T0), T0);
  assert.equal(s.balanceCents, 0);
  assert.equal(L.collect(s, T0 + 300 * DAY).collected, 0);
  assert.equal(L.nextBirthday(s, T0), null);
  // The passport check comes later, while still verified: it pays.
  s = L.verify(s, T0 + 10 * DAY, BORN);
  assert.equal(s.balanceCents, 100);
});

test("each birthday brings the age weight, all at once", () => {
  let s = L.verify(L.newAccount("Finn", T0), T0, BORN);
  // Working age counts at most 18 years; the demo pays 1.00 a weighted year.
  assert.deepEqual(L.nextBirthday(s, T0), { t: at(2027, 5, 17), age: 37, cents: 1800 });
  let r = L.collect(s, at(2027, 5, 16, 23));
  assert.equal(r.collected, 0);
  r = L.collect(r.state, at(2027, 5, 17));
  assert.equal(r.collected, 1800);
  assert.equal(r.state.balanceCents, 100 + 1800);
  assert.deepEqual(r.state.history.at(-1), { t: at(2027, 5, 17), kind: "birthday", cents: 1800 });
  // Never twice.
  assert.equal(L.collect(r.state, at(2027, 5, 18)).collected, 0);
});

test("a birthday collected late does not lapse", () => {
  const s = L.verify(L.newAccount("Gil", T0), T0, BORN);
  const late = L.collect(s, at(2027, 9, 1));
  assert.equal(late.collected, 1800);
  assert.equal(late.state.balanceCents, 1900);
});

test("a lapsed account keeps its Capita and cannot send", () => {
  const s = L.verify(L.newAccount("Gil", T0), T0, BORN);
  assert.equal(L.send(s, "Dana", 1, T0).balanceCents, 99);
  assert.throws(() => L.send(s, "Dana", 1, T0 + 400 * DAY), /lapsed/);
  assert.equal(L.receive(s, "Dana", 1, T0 + 400 * DAY).balanceCents, 101);
});

test("an unverified account collects nothing", () => {
  const s = L.newAccount("Gül", T0);
  const r = L.collect(s, T0 + 10 * DAY);
  assert.equal(r.collected, 0);
  assert.equal(r.state, s);
});

test("a birthday after the verification has run out brings nothing", () => {
  // Verified one day after the birthday: the next one is 364 days on, in time.
  const start = at(2026, 5, 18);
  const s = L.verify(L.newAccount("Hana", start), start, BORN);
  assert.equal(L.collect(s, at(2027, 5, 17)).collected, 1800);
  // Verified two days before the birthday: a year later it has run out
  // one day before the next birthday.
  const early = at(2026, 5, 15);
  const t = L.verify(L.newAccount("Ida", early), early, BORN);
  const first = L.collect(t, at(2026, 5, 17));
  assert.equal(first.collected, 1800);
  assert.ok(!L.isVerified(first.state, at(2027, 5, 17)));
  assert.equal(L.collect(first.state, at(2027, 5, 17)).collected, 0);
});

test("renewal a year later costs nothing either", () => {
  let s = L.verify(L.newAccount("Ivo", T0), T0);
  s = L.receive(s, "Jo", 500, T0 + DAY);
  const later = T0 + 366 * DAY;
  const r = L.verify(s, later);
  assert.equal(r.balanceCents, 500);
  assert.ok(L.isVerified(r, later));
});

test("the demo's birthdays follow the age groups and the cap", () => {
  assert.equal(L.birthdayCents(10), 1000, "kids by age");
  assert.equal(L.birthdayCents(17), 1700);
  assert.equal(L.birthdayCents(18), 1800, "working age at most 18");
  assert.equal(L.birthdayCents(64), 1800);
  assert.equal(L.birthdayCents(65), 6500, "pension age by age");
  assert.equal(L.birthdayCents(300), 24000, "at most the cap");
});

test("the demo without a network verifies a person of 30", () => {
  const born = L.demoBorn(T0);
  assert.equal(born, "1996-11-14");
  assert.equal(L.ageAt(born, T0), 30);
  assert.equal(L.demoBorn(at(2028, 2, 29, 12)), "1998-03-01");
  const s = L.verify(L.newAccount("Lea", T0), T0, born);
  assert.equal(s.balanceCents, 100);
});

test("amounts: parse and format", () => {
  assert.equal(L.parseAmount("12"), 1200);
  assert.equal(L.parseAmount("12.5"), 1250);
  assert.equal(L.parseAmount("12,05"), 1205);
  assert.equal(L.parseAmount("0.01"), 1);
  assert.equal(L.parseAmount("1.234"), null);
  assert.equal(L.parseAmount("-1"), null);
  assert.equal(L.parseAmount(""), null);
  assert.equal(L.formatCents(100), "1.00");
  assert.equal(L.formatCents(123456789), "1 234 567.89");
  assert.equal(L.formatCents(-5), "−0.05");
});

test("history speaks plain words, never codes", () => {
  assert.equal(L.describe({ kind: "in", who: "Anna" }), "From Anna");
  assert.equal(L.describe({ kind: "welcome" }), "Welcome gift");
  assert.equal(L.describe({ kind: "gift" }), "Welcome gift");
  assert.equal(L.describe({ kind: "age" }), "Your age in {units}");
  assert.equal(L.describe({ kind: "birthday" }), "Birthday");
});

test("the overview sums this year by kind; earlier years and the book's start stay out (task 2.41)", () => {
  const now = Date.UTC(2026, 5, 1, 12);
  const last = Date.UTC(2025, 11, 30, 12);
  const h = [
    { t: last, kind: "birthday", cents: 1800 },
    { t: last, kind: "out", cents: -500, who: "Ann" },
    { t: Date.UTC(2026, 0, 2, 12), kind: "before", cents: 9000 },
    { t: Date.UTC(2026, 0, 3, 12), kind: "welcome", cents: 100 },
    { t: Date.UTC(2026, 1, 1, 12), kind: "in", cents: 250, who: "Ben" },
    { t: Date.UTC(2026, 1, 2, 12), kind: "kudos", cents: -200, who: "Cem" },
    { t: Date.UTC(2026, 1, 3, 12), kind: "out", cents: -300, who: "Dana" },
    { t: Date.UTC(2026, 1, 4, 12), kind: "kudos", cents: -100, who: "Ewa" },
    { t: Date.UTC(2026, 1, 5, 12), kind: "levy", cents: -40, project: "App work" },
    { t: Date.UTC(2026, 1, 6, 12), kind: "levy", cents: -60, project: "App work" },
  ];
  const o = L.overview(h, now);
  assert.equal(o.year, 2026);
  assert.deepEqual(o.lastBirthday, { t: last, cents: 1800 }, "the last birthday may be last year's");
  assert.deepEqual(o.in.map((l) => [l.line, l.cents]), [["Welcome gift", 100], ["From people", 250]]);
  assert.equal(o.inCents, 350);
  assert.deepEqual(o.out.map((l) => [l.line, l.cents]), [["Payments", 300], ["Kudos", 300], ["Other", 100]]);
  assert.deepEqual(o.out[2].projects, [{ name: "App work", cents: 100 }], "a line with a project shows as a sub-line");
  assert.equal(o.outCents, 700);
  const none = L.overview([], now);
  assert.equal(none.lastBirthday, null);
  assert.deepEqual([none.in, none.out], [[], []]);
});

test("the overview knows every kind describe() names", () => {
  for (const kind of ["welcome", "gift", "birthday", "age", "monthly", "in", "out", "kudos", "verify"]) {
    assert.ok(L.KINDS[kind], kind);
    assert.ok(L.describe({ kind, cents: 1 }), kind);
  }
});

test("the demo counts the birthdays after the verification ran out (task 2.14)", () => {
  const start = Date.UTC(2027, 0, 1);
  const s = L.verify(L.newAccount("Ada", start), start, "1990-05-17");
  assert.equal(L.missedCents(s, start + 200 * 86400000), 0, "verified: nothing missed");
  assert.equal(L.missedCents(s, Date.UTC(2028, 4, 16)), 0, "run out, no birthday yet");
  assert.equal(L.missedCents(s, Date.UTC(2028, 4, 17)), 1800);
  assert.equal(L.missedCents(L.newAccount("Ben", start), Date.UTC(2030, 0, 1)), 0);
});
