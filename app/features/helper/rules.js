// SPDX-License-Identifier: AGPL-3.0-only
// The rules about cards with a PIN and about people without a document the
// app reads, as in rules/alpha.toml (ADR 0034: values in the rules file,
// never chosen here). tests/helper.test.mjs fails when they differ.
export const RULES = Object.freeze({
  card: Object.freeze({
    /** Whether the ledger takes what a card signed (`card.on`). */
    on: false,
    /** Whose phone may pass it on: "helper" or "member" (`card.carrier`). */
    carrier: "helper",
    /** Most a card pays in a day, in cents (`card.daily_limit`). */
    dailyLimitCents: 2000,
    /** The program on the card (`card.kind`). */
    kind: "openpgp",
    /** Digits of the PIN (`card.pin_digits`). */
    pinDigits: 6,
  }),
  vouching: Object.freeze({
    /** Whether people without a document are taken in (`vouching.on`). */
    on: false,
    /** How many besides the helper give their word (`vouching.vouchers`). */
    vouchers: 2,
    /** How long a word waits for the others, in seconds (`vouching.within`). */
    withinSecs: 86400,
  }),
  /** Above this age nothing is paid before a document proves it (`issuance.unproven_age.lid`). */
  unprovenAgeLid: 18,
});
