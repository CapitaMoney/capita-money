// SPDX-License-Identifier: AGPL-3.0-only
// `safety.report_*` and `goods.reports` of rules/alpha.toml (ADR 0161, 0184,
// 0192: values in the rules file, never chosen here); tests/report.test.mjs
// fails when they differ.
export const RULES = Object.freeze({
  /** The longest explanation (`safety.report_chars`). */
  chars: 1000,
  /** Reports one person may send a day (`safety.reports_per_day`). */
  perDay: 5,
  /** Days a report can be read (`safety.report_days`). */
  days: 90,
  /** Whether a stolen work is reported on the ledger, for the finder's reward (`goods.reports`). */
  works: false,
});
