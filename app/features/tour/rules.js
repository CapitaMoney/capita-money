// SPDX-License-Identifier: AGPL-3.0-only
// `app.tour.*` of rules/app.toml (ADR 0184); tests/tour.test.mjs fails when
// they differ from the file.
export const RULES = Object.freeze({
  /** Whether there is a tour at all (`app.tour.on`). */
  on: true,
});
