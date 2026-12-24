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
  /** Every ballot needs a fresh look into the camera (`voting.face_check`). */
  faceCheck: true,
  /** So long a full document check opens a vote by itself (`voting.face_fresh`), seconds. */
  faceFresh: 900,
  /** The look itself: the thresholds of the document check (`ondevice.*`), and the pictures the check takes. */
  look: Object.freeze({ samePerson: 0.363, moves: 2, blink: true, blinkShare: 0.6, depthMin: 0.04, frames: [4, 60], tries: 3 }),
  /** The re-vote hint comes within this share of the time left (`voting.revote_hint_within`). */
  revoteHintWithin: 0.5,
  /** Two PINs, one of them safe (`voting.safe_pin`, ADR 0054). */
  safePin: true,
  /** Digits of a PIN (`voting.pin_digits`), wrong ones in a row (`pin_tries`) before the app waits (`pin_wait`, seconds). */
  pinDigits: 4,
  pinTries: 5,
  pinWait: 900,
  /** The petition door (`petition.*`, ADR 0131): so long others may join a round, seconds; longest title and text, bytes. */
  petition: Object.freeze({ companions: 45 * 86400, maxTitle: 120, maxText: 1000 }),
});
