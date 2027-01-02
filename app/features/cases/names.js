// SPDX-License-Identifier: AGPL-3.0-only
// What a case is called, who is on which side, what can be answered and what
// came of it, in words. Keys of the language tables (scripts/lang-keys.mjs).
// The answers are in the order of the ledger: 0 = the mildest
// (runtime/src/deciders.rs `Quarrels`).

/** What a case is about: [its name, the question]. */
export const ABOUT = Object.freeze({
  sale: ["A purchase", "The buyer says something is wrong, and both do not agree. Who is right?"],
  work: ["A work", "Two people say this work is theirs, or somebody says it was stolen. Who is right?"],
  late: ["A work, looked at again", "This was decided before the seller had said a word. Now they have. Who is right?"],
  move: ["An account on a new phone", "An account was to move to a new phone, and the old one said no. To whom does it belong?"],
  offer: ["A reported offer", "Somebody reported this offer. May it stay?"],
});

export const ANSWERS = Object.freeze({
  sale: ["The seller is paid", "The buyer gets the {units} back", "The buyer gets the {units} back, and the seller did wrong"],
  work: ["It is the seller’s own work", "It is not, but it was an honest mistake", "It is stolen"],
  late: ["It is the seller’s own work", "It is not, but it was an honest mistake", "It is stolen"],
  move: ["The account goes back to the old phone", "The account goes to the new phone"],
  offer: ["The offer stays", "The offer is taken down"],
});

/** Who wrote something, in the order of the parties of a case; never a name. */
export const SIDES = Object.freeze({
  sale: ["The buyer", "The seller"],
  work: ["The seller", "Who registered it before", "Who reported it"],
  late: ["The seller", "Who registered it before", "Who reported it"],
  move: ["The old phone", "The new phone"],
  offer: ["The seller", "Who reported it"],
});
export const BOARD = "The board";

/** What came of a case. Nobody is named. */
export const OUTCOMES = Object.freeze({
  paid: "The seller is paid.",
  refunded: "The buyer got the {units} back.",
  blamed: "The buyer got the {units} back. The seller did wrong.",
  sellers: "It is the seller’s own work.",
  others: "It is not the seller’s work.",
  stolen: "It was stolen, and is no longer sold.",
  stays: "The offer stays.",
  down: "The offer was taken down.",
  settled: "It is settled.",
});
