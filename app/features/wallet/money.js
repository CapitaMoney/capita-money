// SPDX-License-Identifier: AGPL-3.0-only
// The money of an account on the ledger, as the screens need it (ADR 0027).
// Pure functions over what app/chain/calls.js reads: no network, no clock,
// no storage, no screen. Amounts in integer cents; `now` in milliseconds as
// everywhere in the app, the ledger's times in seconds.
//
// The ledger decides every amount. What is counted here only says when a
// claim is worth sending and what the next birthday will bring – with the
// rules and the live numbers of the payout schedule read from the chain
// (ADR 0036), never with numbers of the app's own.

import { ageAt, birthdayAt, RULES } from "./logic.js";

const DAY_MS = 86400000;

// ---------------------------------------------------------------- the rules in force

/** The version of the rules in force at `secs`: the latest that has begun. */
export function rulesAt(rules, secs) {
  let hit = rules[0] ?? null;
  for (const version of rules) if (version.validFrom <= secs) hit = version;
  return hit;
}

/** The years of life of an account (ADR 0120); none in what a device kept from before. */
const NO_YEARS = Object.freeze({ proven: [], paid: [], until: null, since: 0, lockedCents: 0, heldCents: 0 });
const yearsOf = (account) => account?.years ?? NO_YEARS;
const LAST_YEAR = 127;
/** The years of life up to `upto` that were not paid yet. */
const unpaid = ({ paid }, upto) => {
  const out = [];
  for (let year = 1; year <= Math.min(upto, LAST_YEAR); year++) if (!paid.includes(year)) out.push(year);
  return out;
};

// ---------------------------------------------------------------- the payout schedule (ADR 0036)
// As `capita_core::issuance::schedule`: a birthday pays what one weighted
// year of age is paid that day – min(baseline, ceiling) – times the age
// weight, at most the yearly cap.

const DAY = 86400;
const PPM = 1000000n;

/** The day number of a moment in seconds (days since 1970-01-01, UTC). */
export const dayOf = (secs) => Math.floor(secs / DAY);

/** The age group of `age`: kids, working age or pension age. */
export function groupOf(issuance, age) {
  if (age >= issuance.pensionFromAge) return issuance.pension;
  return age >= issuance.workingFromAge ? issuance.working : issuance.kids;
}

/**
 * The age weight in millionths of a weighted year, by the payout formula of
 * the rules (`issuance.payout.policy`, ADR 0037): `age-weight` min(age, lid)
 * × group weight; `flat-per-person` one weighted year whatever the age;
 * `age-ladder` the full age (the lid is a switch) × group weight, from
 * pension age on × the elderly factor (ADR 0050).
 */
export function ageWeight(issuance, age) {
  if (issuance.policy?.payout === "flat-per-person") return Number(PPM);
  const g = groupOf(issuance, age);
  const ladder = issuance.policy?.payout === "age-ladder" ? issuance.dose : null;
  const lid = ladder && !ladder.workingAgeLid ? null : g.ageLid;
  const weight = (lid === null ? age : Math.min(age, lid)) * g.weightPpm;
  if (!ladder || age < issuance.pensionFromAge) return weight;
  return Number((BigInt(weight) * BigInt(ladder.elderlyFactorPpm)) / PPM);
}

/** Most Capita per year: the GNI per person of the country (unknown: the default), or the group's lower cap. */
export function yearlyCap(issuance, age, country) {
  const gni = issuance.gni.find((c) => c.country === country)?.cents ?? issuance.gniDefaultCents;
  const cap = groupOf(issuance, age).capCents;
  return cap === null ? gni : Math.min(cap, gni);
}

/**
 * The age that counts at a verification `level`: as stated, or – while no
 * document proves it (ADR 0195) – at most the lid of the rules.
 */
export function countedAge(issuance, level, age) {
  const { lid, provenFrom } = issuance.unprovenAge ?? {};
  return (lid ?? null) !== null && level < provenFrom ? Math.min(age, lid) : age;
}

/** What a birthday of `age` pays at `paidCents` per weighted year, in cents. */
export function birthdayPayout(issuance, age, country, paidCents) {
  const cents = Number((BigInt(paidCents) * BigInt(ageWeight(issuance, age))) / PPM);
  return Math.min(cents, yearlyCap(issuance, age, country));
}

/** What one weighted year is paid by the numbers of a day: the step of the age ladder while it is in force, else min(baseline, ceiling); null without them. */
export const paidOf = (day) => (day ? day.doseStepCents ?? Math.min(day.baselineCents, day.ceilingCents) : null);

/** The numbers a birthday on day `number` is paid with: that day's, else (not read or not closed yet) the latest. */
const numbersOf = (view, number) => view.days?.[number] ?? view.today ?? null;

/** The verification level that counts at `secs`: none once it has run out. */
export const levelAt = (account, secs) => (account.levelUntil !== null && secs >= account.levelUntil ? 0 : account.level);

// ---------------------------------------------------------------- what a view says
// A view is what the device read: { cents, account, rules, days, today } –
// `account` is null while the ledger does not know the account; `days`
// the live numbers of the days asked for, by day number; `today` those of
// the last day the ledger closed.

export function isVerified(view, now) {
  return !!view?.account && view.account.status === "active" && levelAt(view.account, Math.floor(now / 1000)) >= 1;
}

/** Whether the account was verified before and the year is over. */
export const wasVerified = (view) => !!view?.account?.person;

/** Verified once, not now: the Capita stay, nothing can be sent (rules diary 20). */
export const isLapsed = (view, now) => wasVerified(view) && levelAt(view.account, Math.floor(now / 1000)) < 1;

/** What stays in the account until the document (ADR 0120), of what is there already. */
export const lockedCents = (view) => Math.max(0, yearsOf(view?.account).lockedCents - (view?.account?.carriedCents ?? 0));

/** What birthdays did not pay because no document proves the age: it comes with the document (ADR 0195). */
export const waitsForDocument = (view) => yearsOf(view?.account).heldCents ?? 0;

/** What may be sent: the balance without what waits for the document; nothing while the account is frozen or locked. */
export const spendableCents = (view) => (view?.account?.status === "active" ? Math.max(0, view.cents - lockedCents(view)) : 0);

/**
 * What to say under the balance while the account is not in normal
 * operation ("" if it is), in the app's language (`t` = core.words.t): frozen by the authority, locked by its holder,
 * or locked because a move to another device was stopped (ADR 0028).
 */
export function statusNote(view, t = (text) => text) {
  switch (view?.account?.status) {
    case "frozen": return t("Your account is frozen. Nothing can be sent or received.");
    case "holder-frozen": return t("Your account is locked. Verify again to use it on a new device.");
    case "disputed": return t("A move of your account to another device was stopped. It is locked until the board has decided.");
    case "moving": return t("Your account is locked while it moves to a new phone.");
    case "closed": return view.rested ? t("This account closed by itself, long after your last verification. Verify again and it opens, empty.") : t("This account is closed.");
    default: return "";
  }
}

/**
 * The day (ms) an account without a verification closes by itself (ADR 0193);
 * null while it is verified, frozen or moving, or the rule is off. Children or
 * an open purchase put it off: the ledger then gives a later day.
 */
export function closesOn(view, now, rules = RULES) {
  const day = view?.lapsedDay ?? null;
  if (!rules.closes || day === null || !isLapsed(view, now) || !["active", "holder-frozen"].includes(view.account.status)) return null;
  return (day + Math.floor((rules.closesAfterYears * 1461) / 4)) * DAY_MS;
}

/** The same day once the news says so, else null. */
export function closesSoon(view, now, rules = RULES) {
  const day = closesOn(view, now, rules);
  return day !== null && day - now <= rules.closesNoticeDays * DAY_MS ? day : null;
}

/** Days until the verification must be renewed; null if not verified or without end. */
export function daysLeft(view, now) {
  const until = view?.account?.levelUntil ?? null;
  if (!view?.account?.level || until === null) return null;
  return Math.max(0, Math.ceil((until * 1000 - now) / 86400000));
}

/** The birthdays a claim sent at `now` would reach: [{ age, day (seconds) }]. */
function birthdaysReached(view, now) {
  const a = view?.account;
  if (!a || a.status !== "active" || !a.born || !view.rules.length) return [];
  const secs = Math.floor(now / 1000);
  const current = rulesAt(view.rules, secs);
  const upto = secs - current.ripening;
  let from = a.paidUntil;
  if (upto <= from) return [];
  if (current.claimWindow > 0 && upto - from > current.claimWindow) from = upto - current.claimWindow;
  const out = [];
  for (let age = ageAt(a.born, from * 1000) + 1; ; age++) {
    const day = birthdayAt(a.born, age) / 1000;
    if (day > upto) break;
    if (day > from) out.push({ age, day }); // else counted before
  }
  return out;
}

/** The day numbers whose live numbers a claim sent at `now` would be paid with (for the device to read). */
export const birthdayDays = (view, now) => birthdaysReached(view, now).map((b) => dayOf(b.day));

/**
 * What a claim sent at `now` would bring for birthdays, in cents: every
 * birthday since the ledger last counted (at most the claim window back, if
 * the rules have one),
 * on which the verification held, each at the numbers of its own day
 * (`capita_core::issuance::birthdays_due`).
 */
export function birthdaysDue(view, now) {
  let cents = 0;
  for (const { age, day } of birthdaysReached(view, now)) {
    const rules = rulesAt(view.rules, day).issuance;
    if (levelAt(view.account, day) < rules.minLevel) continue; // not verified on that day
    const years = yearsOf(view.account);
    if (age > LAST_YEAR || years.paid.includes(age) || (years.until === null ? rules.years?.on : age <= years.until)) continue; // paid before, or childhood
    const paid = paidOf(numbersOf(view, dayOf(day))) ?? 0;
    cents += birthdayPayout(rules, countedAge(rules, levelAt(view.account, day), age), view.account.country, paid);
  }
  return cents;
}

// ---------------------------------------------------------------- every year of life pays once (ADR 0120)

/** Whether the rules of `now` pay every year of life once. */
export const yearsOn = (view, now) => !!view?.rules?.length && !!rulesAt(view.rules, Math.floor(now / 1000)).issuance.years?.on;

/** How many past years are still to come (0 before the document). */
export const yearsLeft = (view) => {
  const y = yearsOf(view?.account);
  return unpaid(y, y.until ?? 0).length;
};

/** What the past brings by `now`, in cents. */
export const pastDue = (view, now) => pastYears(view, now).reduce((sum, y) => sum + y.cents, 0);

/**
 * The years of the past that are due by `now`: [{ year, cents }]. From the
 * document on one year of life every so many days, each like the birthday of
 * that age with the numbers of its own day, while the verification holds
 * (`capita_core::issuance::years::flow`).
 */
function pastYears(view, now) {
  const a = view?.account, due = [];
  if (!a || a.status !== "active" || !view.rules.length) return due;
  const secs = Math.floor(now / 1000);
  const upto = secs - rulesAt(view.rules, secs).ripening;
  let { since } = yearsOf(a);
  let t = a.paidUntil;
  for (const left = unpaid(yearsOf(a), yearsOf(a).until ?? 0); left.length; ) {
    const rules = rulesAt(view.rules, t).issuance;
    const span = rules.years?.on ? rules.years.backPayDays * DAY : 0;
    const day = span ? Math.max(since + span, t) : Infinity;
    const change = view.rules.find((v) => v.validFrom > t)?.validFrom ?? Infinity;
    if (Math.min(day, change) > upto) break;
    if (change <= day) {
      t = change;
      continue;
    }
    const level = levelAt(a, day);
    if (level < rules.minLevel || countedAge(rules, level, left[0]) < left[0]) break; // the rest after the document
    const year = left.shift();
    due.push({ year, cents: birthdayPayout(rules, year, a.country, paidOf(numbersOf(view, dayOf(day))) ?? 0) });
    since = t = day;
  }
  return due;
}

/**
 * The years of the past the ledger paid between two looks: [{ year, cents }],
 * each with the numbers it fell due with (today's, if the look before did not
 * see it coming).
 */
export function yearsArrived(before, after, now) {
  if (!yearsOn(after, now)) return [];
  const { paid, until } = yearsOf(after.account), had = yearsOf(before?.account).paid;
  const { issuance } = rulesAt(after.rules, Math.floor(now / 1000));
  const due = new Map(pastYears(before, now).map((y) => [y.year, y.cents]));
  return paid.filter((year) => year > 0 && year <= (until ?? LAST_YEAR) && !had.includes(year)).sort((a, b) => a - b)
    .map((year) => ({ year, cents: due.get(year) ?? birthdayPayout(issuance, year, after.account.country, paidOf(after.today) ?? 0) }));
}

/** The next past year: { year, t (ms), cents } at today's numbers, or null. */
export function nextPast(view, now) {
  const a = view?.account;
  if (!yearsOn(view, now) || !yearsLeft(view)) return null;
  const { issuance } = rulesAt(view.rules, Math.floor(now / 1000));
  if (!issuance.years.backPayDays) return null;
  const { until, since } = yearsOf(a);
  const [year] = unpaid(yearsOf(a), until);
  if (countedAge(issuance, a.level, year) < year) return null; // it waits for the document
  // Members of a chain on which the years began later: not before that.
  let began = 0;
  for (const v of view.rules) if (v.validFrom * 1000 <= now) began = v.issuance.years?.on ? began || v.validFrom : 0;
  return { year, t: Math.max(since + issuance.years.backPayDays * DAY, began) * 1000, cents: birthdayPayout(issuance, year, a.country, paidOf(view.today) ?? 0) };
}

/**
 * The card for the next verification step, one at a time, in the order of
 * the rules: { kind, year (the next year of life it claims; null if none),
 * cents, t (ms; when it is due, for the yearly look into the camera) } or
 * null. `offered`: the steps the identity service of this app can check.
 * Only steps that bring something: a year, or the full payout.
 */
export function nextStep(view, now, offered) {
  if (!yearsOn(view, now)) return null;
  const { issuance } = rulesAt(view.rules, Math.floor(now / 1000));
  const rules = issuance.years;
  const mine = yearsOf(view.account);
  if (view.account && view.account.status !== "active") return null;
  const full = mine.until !== null;
  if (full && isLapsed(view, now)) return null; // the document again comes first
  for (const step of rules.steps) {
    if (!step.open || !offered.includes(step.kind)) continue;
    const yearly = step.kind === "face-check";
    if (yearly ? full || !mine.paid.some((year) => year > 0) : mine.proven.includes(step.kind)) continue;
    // Once childhood is paid a further step brings nothing.
    const years = unpaid(mine, mine.until ?? LAST_YEAR).slice(0, step.years);
    if (!years.length && step.kind !== rules.fullFrom) continue;
    const year = years[0] ?? null;
    const cents = years.reduce((sum, y) => sum + birthdayPayout(issuance, y, view.account?.country ?? null, paidOf(view.today) ?? 0), 0);
    return { kind: step.kind, year, cents, t: yearly ? Math.max(now, (mine.since + rules.nextYearDays * DAY) * 1000) : now };
  }
  return null;
}

/**
 * What a claim sent at `now` would bring by age, in cents: the birthdays
 * due, and what the ledger set aside when the verification changed (a
 * birthday not yet claimed at a renewal waits there).
 */
export function claimableCents(view, now) {
  const a = view?.account;
  if (!a || a.status !== "active") return 0;
  if (isHeld(view, now)) return 0; // the new-member hold: nothing is created before it ends
  const ripe = a.carriedCents > 0 && Math.floor(now / 1000) >= a.carriedRipeAt ? a.carriedCents : 0;
  return ripe + birthdaysDue(view, now) + pastDue(view, now);
}

/**
 * The new-member hold (ADR 0044): after the first verification nothing is
 * created for a week; the first claim from its end releases the welcome
 * gift and what fell due meanwhile. `heldUntil` (seconds) or null.
 */
export const heldUntil = (view) => view?.account?.heldUntil ?? null;
/** Whether the hold still keeps the account's Capita at `now` (ms). */
export const isHeld = (view, now) => heldUntil(view) !== null && Math.floor(now / 1000) < heldUntil(view);
/** Whether a claim at `now` (ms) would end the hold. */
export const releases = (view, now) => heldUntil(view) !== null && !isHeld(view, now);

/**
 * The next birthday after `now`: { t (ms), age, cents } – the cents at
 * today's numbers: the market decides what the day itself pays (no
 * promise). Null without a date of birth.
 */
export function nextBirthday(view, now) {
  const a = view?.account;
  if (!a?.born || !view.rules.length) return null;
  const age = ageAt(a.born, now) + 1;
  const t = birthdayAt(a.born, age);
  const paid = paidOf(view.today) ?? 0;
  const { issuance } = rulesAt(view.rules, t / 1000);
  // Without a verification now: as the next one will find it, with a document.
  return { t, age, cents: birthdayPayout(issuance, countedAge(issuance, a.level || Infinity, age), a.country, paid) };
}

/** The birthdays since the verification ran out (or, before the first, since the account opened): [{ age, day (seconds) }]. */
function birthdaysMissed(view, now) {
  const a = view?.account;
  if (!a?.born || !view.rules.length || isVerified(view, now)) return [];
  const upto = Math.floor(now / 1000);
  const from = wasVerified(view) ? a.levelUntil ?? upto : a.openedAt;
  const out = [];
  for (let age = ageAt(a.born, from * 1000) + 1; ; age++) {
    const day = birthdayAt(a.born, age) / 1000;
    if (day > upto) return out;
    if (day >= from) out.push({ age, day });
  }
}

/** The day numbers whose live numbers `missed` counts with (for the device to read). */
export const missedDays = (view, now) => birthdaysMissed(view, now).map((b) => dayOf(b.day));

/**
 * The missed-Capita counter (rule 5, task 2.14): what a person who is not
 * verified could have been given by now – { gift, birthdays, cents }: the
 * welcome gift that still waits, and the birthdays that went by with what
 * they would have paid, each at the numbers of its own day. Those are not
 * paid later (owner O18); the screen says so calmly and never pushes (O142).
 */
export function missed(view, now) {
  const a = view?.account;
  if (!a || !view.rules.length || a.status !== "active" || isVerified(view, now)) return { gift: 0, birthdays: 0, cents: 0 };
  let cents = 0;
  const days = birthdaysMissed(view, now);
  for (const { age, day } of days) {
    cents += birthdayPayout(rulesAt(view.rules, day).issuance, age, a.country, paidOf(numbersOf(view, dayOf(day))) ?? 0);
  }
  // With every year of life paid once there is no gift besides: year 1 is one of them.
  const gift = yearsOn(view, now) ? paidOf(view.today) ?? 0 : rulesAt(view.rules, Math.floor(now / 1000)).issuance.seedCents;
  return { gift: a.welcomed || yearsOf(a).paid.some((year) => year > 0) ? 0 : gift, birthdays: days.length, cents };
}

// ---------------------------------------------------------------- the book of this device
// The ledger keeps balances, not a history a phone could read cheaply. The
// device writes down what it did itself, with the name it knew; whatever
// else changed the balance is one line without a name.

const MAX_HISTORY = 200;
const MAX_PEOPLE = 6;

export const newBook = (account) => ({ v: 1, account, cents: null, history: [], people: [], view: null });

/**
 * Brings the book up to what the ledger says. `as` names the change if
 * this device caused it ({ kind, who? }); without it the change came from
 * elsewhere: a payment received, or one made on another device.
 */
export function settle(book, view, now, as = null) {
  if (!view?.account) return { ...book, view };
  if (book.cents === null) {
    // First sight of the account: what was there before – or, named, what
    // this device just did (the welcome gift of its verification).
    const history = view.cents !== 0 ? [{ t: now, kind: "before", cents: view.cents, ...(as ?? {}) }] : [];
    return { ...book, cents: view.cents, history, view };
  }
  const delta = view.cents - book.cents;
  if (delta === 0) return { ...book, view };
  const entry = { t: now, kind: delta > 0 ? "in" : "out", cents: delta, ...(as ?? {}) };
  return { ...book, cents: view.cents, history: [...book.history, entry].slice(-MAX_HISTORY), view };
}

/**
 * A claim just made: the `years` of the past it brought are a line of their
 * own; what else came with them (a birthday, the welcome gift) is one of `kind`.
 */
export function settleClaim(book, view, now, years, kind) {
  const past = years.reduce((sum, y) => sum + y.cents, 0), rest = view.cents - (book.cents ?? 0) - past;
  if (!years.length) return settle(book, view, now, { kind });
  const first = rest > 0 ? settle(book, { ...view, cents: view.cents - past }, now, { kind }) : book;
  return settle(first, view, now, { kind: "year", years });
}

/** Remembers whom this device paid, latest first: { name, account }. */
export function remember(book, name, account) {
  const people = [{ name, account }, ...book.people.filter((p) => p.account !== account)].slice(0, MAX_PEOPLE);
  return { ...book, people };
}
