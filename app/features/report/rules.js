// SPDX-License-Identifier: AGPL-3.0-only
// `safety.report_*` of rules/alpha.toml (ADR 0161, 0184: values in the rules
// file, never chosen here); tests/report.test.mjs fails when they differ.
export const RULES = Object.freeze({
  /** The longest explanation (`safety.report_chars`). */
  chars: 1000,
  /** Reports one person may send a day (`safety.reports_per_day`). */
  perDay: 5,
});
