// SPDX-License-Identifier: AGPL-3.0-only
// The rules of namespace `funnel.` the app reads, as in rules/alpha.toml
// (ADR 0034: values in the rules file, never chosen here).
// tests/funnel.test.mjs fails when they differ from the file.
export const RULES = Object.freeze({
  /** From how many senders to one address the notice shows (`funnel.notice_from`). */
  noticeFrom: 10,
});
