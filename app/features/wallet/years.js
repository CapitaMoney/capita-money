// SPDX-License-Identifier: AGPL-3.0-only
// The cards of "one verification per year of life" (ADR 0120): one card at
// a time says what the next step is and what it brings. Which card is next
// and what it is worth says money.js (`nextStep`, `nextPast`) from the rules
// on the ledger; here are only the words. Shown while the rules have it on.

/**
 * The words of the card for `step` (money.js `nextStep`): { title, text }.
 * `f`: { t, money, day (ms → words) }.
 */
export function stepCard(step, { t, money, day }, now) {
  if (step.kind === "document" && step.year === null) {
    return {
      title: t("Verify with your passport"),
      text: t("Then every year of your life pays once: year 1 brings 1 {unit}, year 2 brings 2, one year after the other. And every birthday pays your age."),
    };
  }
  const what = {
    "email": t("Confirm your e-mail address."),
    "selfie": t("Film your face for a moment."),
    "document": t("Verify with your passport. From then on every birthday pays your age, and you can send what you have."),
    "bank-cent": t("Send one cent from your bank account."),
    "address-letter": t("Type in the code from the letter we send to your address."),
    "face-check": t("Your next year is over. Film your face for a moment."),
  }[step.kind];
  const year = step.year;
  if (step.t > now) {
    return {
      title: t("Year {year} of your life: from {day}", { year, day: day(step.t) }),
      text: t("What you have stays yours. Then film your face for a moment – or verify with your passport now."),
    };
  }
  return { title: t("Claim year {year} of your life: {amount} {units}", { year, amount: money(step.cents) }), text: what };
}

/** The words while the past flows in (money.js `nextPast`): { title, text }. */
export function pastCard(past, left, { t, money, day }) {
  return {
    title: t("Year {year} of your life: {amount} {units}", { year: past.year, amount: money(past.cents) }),
    text: left > 1
      ? t("It arrives on {day}. After it {count} more years follow, one by one. Every birthday pays your age besides.", { day: day(past.t), count: left - 1 })
      : t("It arrives on {day} – the last year of your past. From then on every birthday pays your age.", { day: day(past.t) }),
  };
}

/**
 * The words when a year of the past has arrived: { title, text, next }.
 * `next`: the year that comes after it – one that came along, or money.js
 * `nextPast` with the day it comes; `left`: how many are still to come.
 */
export function arrivedCard({ year }, next, left, { t, day }) {
  return {
    title: t("Year {year} has arrived", { year }),
    text: year === 1 ? t("The first year of your life, paid once.") : t("Year {year} of your life, paid once.", { year }),
    next: next?.t ? t("Year {year} comes on {day}.", { year: next.year, day: day(next.t) })
      : next ? t("Year {year} came with it.", { year: next.year })
        : left ? "" : t("The years of your past are complete. From now on every birthday pays your age."),
  };
}
