// SPDX-License-Identifier: AGPL-3.0-only
// The rules of namespace `voting.` the app reads, as in rules/alpha.toml
// (ADR 0034: values in the rules file, never chosen here).
// tests/voting.test.mjs fails when they differ from the file.
export const RULES = Object.freeze({
  /** Longest random wait before a ballot is sent (`voting.send_delay`), seconds. */
  sendDelay: 600,
  /** Time the trustees have to count after the closing (`voting.count_window`), seconds. */
  countWindow: 14 * 86400,
  /** Changes of a ballot a voter may make (`voting.max_revotes`). */
  maxRevotes: 10,
});
