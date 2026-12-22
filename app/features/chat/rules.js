// SPDX-License-Identifier: AGPL-3.0-only
// The rules of namespace `chat.` the app reads, as in rules/alpha.toml
// (ADR 0034: values in the rules file, never chosen here).
// tests/chat.test.mjs fails when they differ from the file.
export const RULES = Object.freeze({
  /** Messages a person may send a day (`chat.messages_per_day`). */
  messagesPerDay: 500,
  /** Posts and comments in forums a day (`chat.posts_per_day`). */
  postsPerDay: 20,
  /** Days one confirmation with the money key holds (`chat.cert_days`). */
  certDays: 30,
  /** Largest sealed letter (`chat.mailbox_item_bytes`). */
  mailboxItemBytes: 262144,
  /** Days a forum post is kept (`chat.forum_keep_days`). */
  forumKeepDays: 30,
  /** Seconds until an account is read from the chain again (`chat.chain_fresh_secs`). */
  chainFreshSecs: 60,
  /** Seconds the chat goes on while the chain cannot be asked (`chat.chain_stale_secs`). */
  chainStaleSecs: 3600,
  /** Seconds a video call rings (`chat.call_ring_secs`). */
  callRingSecs: 45,
  /** Seconds a chat does not ring after a call was not wanted (`chat.call_quiet_secs`). */
  callQuietSecs: 300,
});
/** Verification level from which one may chat (`verification.document_level`). */
export const DOCUMENT_LEVEL = 2;
