// SPDX-License-Identifier: AGPL-3.0-only
// The rules the statistics page reads, as in rules/alpha.toml (ADR 0034:
// values in the rules file, never chosen here). tests/statistics.test.mjs
// fails when they differ from the file.
export const RULES = Object.freeze({
  /** Groups of fewer people are not shown (`statistics.smallest_group`). */
  smallestGroup: 10,
  /** The age groups of the payout (`issuance.age_group.working_from_age`, `pension_from_age`). */
  workingFromAge: 18,
  pensionFromAge: 65,
});
