// SPDX-License-Identifier: AGPL-3.0-only
// `deciders.*` of rules/alpha.toml and `app.cases.*` of rules/app.toml (ADR
// 0191, 0196: values in the rules files, never chosen here);
// tests/cases.test.mjs fails when they differ.
export const RULES = Object.freeze({
  /** Whether cases can be opened (`deciders.on`). Off: this feature shows nothing. */
  on: false,
  /** Seats of a jury (`deciders.jury_seats`). */
  seats: 5,
  /** So long those who decide are asked to wait for the other side's words (`app.cases.wait_for_words`), days. */
  waitForWords: 2,
  /** So long a decided case stays on the list (`app.cases.keep`), days. */
  keep: 30,
});
/** The longest explanation (`WORDS_CHARS`, crates/capita-market/src/hearing.rs). */
export const WORDS_CHARS = 4000;
