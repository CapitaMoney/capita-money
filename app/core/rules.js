// SPDX-License-Identifier: AGPL-3.0-only
// How the app is laid out, as in rules/app.toml (task 2.90, ADR 0180):
// values in the rules file, never chosen in the code. tests/rooms.test.mjs
// fails when they differ from the file. No money rules here.
export const RULES = Object.freeze({
  /** The places of the bar, in this order (`app.rooms.order`). */
  rooms: Object.freeze(["money", "market", "talk", "vote", "you"]),
  /** Width from which the bar stands at the side, CSS pixels (`app.rooms.wide_from`; app.css has it too). */
  wideFrom: 900,
  /** Where a new person lands: the first of these rooms with something in it (`app.start_room.first`). */
  startFirst: Object.freeze(["market", "talk", "money"]),
  /** Where the app opens for somebody with an account (`app.start_room.member`). */
  startMember: "money",
  /** Whether everything is grey until there is an account (`app.visitor.grey`; app.css `.visitor`). */
  visitorGrey: true,
  /** Whether who looks around is asked for an age first, on a wheel (`app.visitor.age_wheel`). */
  ageWheel: true,
  /** Whether an account begins with an e-mail address, where somebody can send a mail (`app.join.email`). */
  joinEmail: true,
  /** Which piece of news is the one card (`app.card.order`). */
  cardOrder: Object.freeze(["safety", "person", "arrived", "step", "vote", "tour"]),
  /** Days before its end from which a poll is news (`app.card.vote_within`). */
  voteWithinDays: 2,
  /** The door of who comes without a link (`app.door.standard`). */
  door: "oneness",
  /** What is grey until which step (`app.unlock.*`): visitor, email, id, later. */
  unlock: Object.freeze({
    chat: "email", room: "email",
    pay: "id", kudos: "id", buy: "id", closed: "later", vote: "id", petition: "id", device: "id", report: "email",
  }),
});
