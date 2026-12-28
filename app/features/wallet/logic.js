// SPDX-License-Identifier: AGPL-3.0-only
// The prototype's money rules, mirrored from rules/alpha.toml (payout
// schedule, ADR 0036): the welcome gift at the first verification, and on
// each birthday the age weight times what one weighted year is paid – which
// the market decides. The demo has no market: it pays as if one weighted
// year were covered at the lowest payout ceiling.
// Pure functions: state in, new state out. No storage, no clock, no screen.
// Integer cents everywhere (ADR 0003). No function lets a balance go below
// zero (rules.md rule 10: no debt).

export const RULES = Object.freeze({
  seedCents: 100, // issuance.welcome.seed = "1.00" (decided): the welcome gift
  demoPaidPerWeightedYearCents: 100, // demo only: as if the market covered issuance.payout_ceiling.start = "1.00"
  workingFromAge: 18, // issuance.age_group.working_from_age (decided)
  pensionFromAge: 65, // issuance.age_group.pension_from_age (decided)
  workingAgeLid: 18, // issuance.age_group.working.age_lid (decided); every group weight is 1
  yearlyCapCents: 24000, // issuance.gni.default = "240.00": the demo person's residence is not known
  membershipMs: 365 * 86400000, // membership 365 days: verify again once a year
  closes: false, // accounts.closes: whether an account closes by itself without a verification (ADR 0193)
  closesAfterYears: 10, // accounts.closes_after_years (decided)
  closesNoticeDays: 365, // accounts.notice_days: from when on the news says so
});

// ---------------------------------------------------------------- age (ADR 0026)
// A date of birth is "YYYY-MM-DD"; a birthday begins at 00:00 UTC, as on
// the ledger. Born on 29 February, the birthday of other years is 1 March.

/** "1990-05-17" → [1990, 5, 17], or null if it is no day of the calendar. */
function dateParts(text) {
  const m = /^(\d{4})-(\d{2})-(\d{2})$/.exec(String(text ?? ""));
  if (!m) return null;
  const [y, mo, d] = [Number(m[1]), Number(m[2]), Number(m[3])];
  const real = new Date(Date.UTC(y, mo - 1, d));
  return y >= 1 && real.getUTCMonth() === mo - 1 && real.getUTCDate() === d ? [y, mo, d] : null;
}

export const isDate = (text) => dateParts(text) !== null;

/** Completed years of age at the moment `t`. */
export function ageAt(born, t) {
  const [y, mo, d] = dateParts(born);
  const day = new Date(t);
  const before = day.getUTCMonth() + 1 < mo || (day.getUTCMonth() + 1 === mo && day.getUTCDate() < d);
  return Math.max(0, day.getUTCFullYear() - y - (before ? 1 : 0));
}

/** The moment the birthday begins on which `age` years are completed. */
export function birthdayAt(born, age) {
  const [y, mo, d] = dateParts(born);
  // Date.UTC turns 29 February of a year without it into 1 March.
  return Date.UTC(y + age, mo - 1, d);
}

/** What the demo's birthday of `age` brings: the age weight (working age at most 18) times the demo amount, at most the cap. */
export function birthdayCents(age) {
  const working = age >= RULES.workingFromAge && age < RULES.pensionFromAge;
  const weight = working ? Math.min(age, RULES.workingAgeLid) : age;
  return Math.min(weight * RULES.demoPaidPerWeightedYearCents, RULES.yearlyCapCents);
}

/** The next birthday after `now`: { t, age, cents }, or null without a date of birth. */
export function nextBirthday(s, now) {
  if (!s.born) return null;
  const age = ageAt(s.born, now) + 1;
  return { t: birthdayAt(s.born, age), age, cents: birthdayCents(age) };
}

/** What birthdays since the verification ran out could have brought, in cents (as money.js `missed`). */
export function missedCents(s, now) {
  if (!s.born || !isLapsed(s, now)) return 0;
  const from = s.verifiedAt + RULES.membershipMs;
  let cents = 0;
  for (let age = ageAt(s.born, from) + 1; birthdayAt(s.born, age) <= now; age++) cents += birthdayCents(age);
  return cents;
}

/** The demo is not connected: its person turns 30 on the day of the tap. */
export function demoBorn(now) {
  const day = new Date(now);
  const two = (n) => String(n).padStart(2, "0");
  const born = `${day.getUTCFullYear() - 30}-${two(day.getUTCMonth() + 1)}-${two(day.getUTCDate())}`;
  // Tapped on 29 February: the year 30 years back has none.
  return isDate(born) ? born : `${day.getUTCFullYear() - 30}-03-01`;
}

export const MAX_NAME = 40;

/** A fresh account: nothing yet – Capita come with the first verification. */
export function newAccount(name, now) {
  const clean = cleanName(name);
  if (!clean) throw new Error("name");
  return {
    v: 1,
    name: clean,
    createdAt: now,
    balanceCents: 0,
    verifiedAt: null,
    lastClaimAt: null,
    born: null,
    firstPaid: false, // the welcome gift was paid
    history: [],
  };
}

export function cleanName(name) {
  return String(name ?? "").replace(/\s+/g, " ").trim().slice(0, MAX_NAME);
}

export function isVerified(s, now) {
  return s.verifiedAt !== null && now - s.verifiedAt < RULES.membershipMs;
}

/** Verified once and the year is over: the Capita stay, nothing can be sent. */
export function isLapsed(s, now) {
  return s.verifiedAt !== null && !isVerified(s, now);
}

/** What may be sent: the balance. */
export function spendableCents(s) {
  return Math.max(0, s.balanceCents);
}

/**
 * Verifies (demo: the check itself is a placeholder; it costs no Capita,
 * rule 5 v0.33). `born` is the date of birth the check read, if any.
 * Returns the new state.
 */
export function verify(s, now, born = null) {
  if (isVerified(s, now)) {
    // Verified already: a date of birth learned only now counts.
    return born && !s.born ? verified(s, now, born) : s;
  }
  return verified(s, now, born);
}

/**
 * Records a verification. The first one with a date of birth brings the
 * welcome gift, at once and once per person; birthdays count from `now`.
 */
export function verified(s, now, born = null) {
  // What fell due under the old verification first: nothing reaches back.
  const settled = collect(s, now).state;
  const next = { ...settled, verifiedAt: now, lastClaimAt: now, born: isDate(born) ? born : settled.born ?? null };
  if (!next.born || settled.firstPaid) return next;
  const cents = Math.max(RULES.seedCents, RULES.demoPaidPerWeightedYearCents);
  return {
    ...next,
    firstPaid: true,
    balanceCents: next.balanceCents + cents,
    history: [...next.history, { t: now, kind: "welcome", cents }],
  };
}

/**
 * Collects the birthdays since the last collection: each brings the age
 * weight times the demo amount, all at once – if the verification held on that
 * day. There is no claim window. Returns { state, collected } in cents. Called whenever the app comes to
 * the screen – never by a timer (battery).
 */
export function collect(s, now) {
  if (s.verifiedAt === null || s.lastClaimAt === null || !s.born) return { state: s, collected: 0 };
  if (now <= s.lastClaimAt) return { state: s, collected: 0 };
  const until = s.verifiedAt + RULES.membershipMs;
  let collected = 0;
  const history = [...s.history];
  for (let age = ageAt(s.born, s.lastClaimAt) + 1; ; age++) {
    const t = birthdayAt(s.born, age);
    if (t > now) break;
    if (t <= s.lastClaimAt || t >= until) continue; // counted before, or not verified on that day
    const cents = birthdayCents(age);
    collected += cents;
    history.push({ t: now, kind: "birthday", cents });
  }
  return { state: { ...s, balanceCents: s.balanceCents + collected, lastClaimAt: now, history }, collected };
}

/** `kind`: "out", or "kudos" – given for work one values, never a sale (rule 38). */
export function send(s, toName, cents, now, kind = "out") {
  if (!Number.isInteger(cents) || cents <= 0) throw new Error("amount");
  if (isLapsed(s, now)) throw new Error("lapsed");
  if (cents > spendableCents(s)) throw new Error("funds");
  return {
    ...s,
    balanceCents: s.balanceCents - cents,
    history: [...s.history, { t: now, kind: kind === "kudos" ? "kudos" : "out", cents: -cents, who: cleanName(toName) }],
  };
}

export function receive(s, fromName, cents, now) {
  if (!Number.isInteger(cents) || cents <= 0) throw new Error("amount");
  return {
    ...s,
    balanceCents: s.balanceCents + cents,
    history: [...s.history, { t: now, kind: "in", cents, who: cleanName(fromName) }],
  };
}

/** "12.50" → 1250; accepts "12", "12.5", "12,50". Returns null if not an amount. */
export function parseAmount(text) {
  const m = /^\s*(\d{1,7})(?:[.,](\d{0,2}))?\s*$/.exec(String(text));
  if (!m) return null;
  return Number(m[1]) * 100 + Number((m[2] || "").padEnd(2, "0"));
}

/** 1250 → "12.50" (no currency word: the screen adds the unit, core/words.js). */
export function formatCents(cents, decimal = ".") {
  const sign = cents < 0 ? "−" : "";
  const a = Math.abs(cents);
  const whole = String(Math.floor(a / 100)).replace(/\B(?=(\d{3})+(?!\d))/g, " ");
  return `${sign}${whole}${decimal}${String(a % 100).padStart(2, "0")}`;
}

/** The texts as written, with `vars` put in; {units} stays for the screen (the screen passes core.words.t). */
export const english = (text, vars) => text.replace(/\{(\w+)\}/g, (all, k) => (vars && Object.hasOwn(vars, k) ? String(vars[k]) : all));

/**
 * Plain words for one line of history ({units}: the unit's name, filled by
 * the screen). Never ids, keys or codes. `t`: the app's language (core.words.t).
 */
export function describe(item, t = english) {
  switch (item.kind) {
    case "welcome": return t("Welcome gift");
    case "gift": return t("Welcome gift"); // from before: the start grant
    case "verify": return t("Verification"); // from before: paid in Capita
    case "age": return t("Your age in {units}"); // from before the payout schedule
    case "birthday": return t("Birthday");
    // years of the past (ADR 0120): { years: [{ year, cents }] }
    case "year": return item.years?.length > 1 ? t("Years {from} to {to} of your life", { from: item.years[0].year, to: item.years.at(-1).year }) : t("Year {year} of your life", { year: item.years?.[0]?.year ?? "" });
    case "monthly": return t("Your {units}"); // from before Capita came by age
    // On the ledger a line carries a name only if this device knew it (money.js).
    case "in": return item.who ? t("From {who}", { who: item.who }) : t("Received");
    case "out": return item.who ? t("To {who}", { who: item.who }) : t("Paid from another of your devices");
    case "kudos": return item.who ? t("Kudos to {who}", { who: item.who }) : t("Kudos to someone");
    case "before": return t("Your {units} so far");
    default: return "";
  }
}

// ---------------------------------------------------------------- overview (task 2.41)
// The wallet overview (money-flows.md, owner's sketch O97): what came in and
// what went out this year, one line per kind. Each kind of history line
// belongs to one side and one line here. Kinds still to come (goods sold and
// bought, work, gifts, the community levy …) get their line here; a history
// line with a `project` shows as a sub-line of its kind (the levy: one line
// per project). "before" – what an account held before this device kept its
// book – is no flow of the year and stays out.
export const KINDS = Object.freeze({
  welcome: { side: "in", line: "Welcome gift" },
  gift: { side: "in", line: "Welcome gift" }, // from before: the start grant
  birthday: { side: "in", line: "Birthdays" },
  year: { side: "in", line: "Years of your life" },
  age: { side: "in", line: "Birthdays" }, // from before the payout schedule
  monthly: { side: "in", line: "Birthdays" }, // from before Capita came by age
  in: { side: "in", line: "From people" },
  out: { side: "out", line: "Payments" },
  kudos: { side: "out", line: "Kudos" },
  verify: { side: "out", line: "Verification" }, // from before: paid in Capita
});
/** The line of kinds without one of their own. The screen puts every line into the language (core.words.t). */
export const OTHER = "Other";

/**
 * The year of `now` (the person's own calendar): { year, lastBirthday,
 * in, out, inCents, outCents }. `in` and `out` are lines { line, cents,
 * projects: [{ name, cents }] }, in the order of KINDS, "Other" last; out
 * amounts are positive. lastBirthday = { t, cents } of the latest birthday
 * line of any year, or null.
 */
export function overview(history, now) {
  const year = new Date(now).getFullYear();
  const sides = { in: new Map(), out: new Map() };
  const order = [...new Set(Object.values(KINDS).map((k) => k.line)), OTHER];
  let lastBirthday = null;
  for (const h of history) {
    if (!Number.isInteger(h.cents) || h.cents === 0 || h.kind === "before") continue;
    if (KINDS[h.kind]?.line === "Birthdays" && (!lastBirthday || h.t >= lastBirthday.t)) lastBirthday = { t: h.t, cents: h.cents };
    if (new Date(h.t).getFullYear() !== year) continue;
    const kind = KINDS[h.kind] ?? { side: h.cents > 0 ? "in" : "out", line: OTHER };
    const lines = sides[kind.side];
    const line = lines.get(kind.line) ?? { line: kind.line, cents: 0, projects: new Map() };
    const cents = Math.abs(h.cents);
    line.cents += cents;
    if (h.project) line.projects.set(h.project, (line.projects.get(h.project) ?? 0) + cents);
    lines.set(kind.line, line);
  }
  const done = (lines) => [...lines.values()]
    .sort((a, b) => order.indexOf(a.line) - order.indexOf(b.line))
    .map((l) => ({ line: l.line, cents: l.cents, projects: [...l.projects].map(([name, cents]) => ({ name, cents })) }));
  const sum = (lines) => lines.reduce((a, l) => a + l.cents, 0);
  const inLines = done(sides.in), outLines = done(sides.out);
  return { year, lastBirthday, in: inLines, out: outLines, inCents: sum(inLines), outCents: sum(outLines) };
}

export function sameDay(a, b) {
  const x = new Date(a), y = new Date(b);
  return x.getFullYear() === y.getFullYear() && x.getMonth() === y.getMonth() && x.getDate() === y.getDate();
}

/** Days until the verification must be renewed, or null if not verified. */
export function daysLeft(s, now) {
  if (s.verifiedAt === null) return null;
  return Math.max(0, Math.ceil((s.verifiedAt + RULES.membershipMs - now) / 86400000));
}
