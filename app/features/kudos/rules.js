// SPDX-License-Identifier: AGPL-3.0-only
// The rules of namespace `kudos.` the app reads, as in rules/alpha.toml
// (ADR 0034: values in the rules file, never chosen here).
// tests/kudos.test.mjs fails when they differ from the file.
export const RULES = Object.freeze({
  /** How long kudos stay reserved for their receiver (`kudos.reserve_for`), in days. */
  reserveForDays: 90,
});
