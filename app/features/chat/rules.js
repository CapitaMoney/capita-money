// SPDX-License-Identifier: AGPL-3.0-only
// The rules of namespace `chat.` the app reads, as in rules/alpha.toml
// (ADR 0034: values in the rules file, never chosen here).
// tests/chat.test.mjs fails when they differ from the file.
export const RULES = Object.freeze({
  /** Messages a person may send a day (`chat.messages_per_day`). */
  messagesPerDay: 500,
  /** The same for somebody who is not verified (`chat.unverified_messages_per_day`). */
  unverifiedMessagesPerDay: 30,
  /** Questions of unverified people that wait for an answer at a time (`chat.unverified_asking`). */
  unverifiedAsking: 10,
  /** Mailboxes of an unverified account at one host (`chat.unverified_boxes_per_person`). */
  unverifiedBoxesPerPerson: 2,
  /** Full years from which somebody is no minor (`chat.adult_age`). */
  adultAge: 18,
  /** Phones in one room, with the one that opened it (`chat.room_members`). */
  roomMembers: 30,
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
  /** Ratings of messages (`ratings.*`, ADR 0173). */
  ratings: Object.freeze({
    /** Whether messages can be rated at all (`ratings.on`). */
    on: false,
    /** What a message can be rated as, by number (`ratings.kinds`). */
    kinds: Object.freeze(["helpful", "friendly", "insulting", "bullying", "spam"]),
    /** Seconds of a month of ratings (`ratings.period`). */
    periodSecs: 2592000,
    /** Seconds a message can be rated (`ratings.open_for`). */
    openSecs: 604800,
    /** Messages one person may rate a day (`ratings.per_day`). */
    perDay: 50,
    /** Messages of one writer in a report (`ratings.per_writer`). */
    perWriter: 5,
    /** Messages a report is about, no more and no fewer (`ratings.per_row`). */
    perRow: 20,
  }),
});

/** What the screens call `ratings.kinds`, in their order. */
export const KIND_NAMES = Object.freeze(["Helpful", "Friendly", "Insulting", "Bullying", "Advertising"]);

/** The level of a check of a document (`verification.document_level`): who has it is verified. */
export const DOCUMENT_LEVEL = 2;
