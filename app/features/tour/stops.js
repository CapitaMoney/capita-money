// SPDX-License-Identifier: AGPL-3.0-only
// The stops of the tour, as data (task 2.16, interface concept §6): the
// screen it leads to, one sentence, and whether it needs an account. The
// order here is the standard one; a door (doors/<id>.json, `tour`) puts its
// own screens first. A stop whose screen is not there (its feature is off)
// is left out. German: lang/de.json.
export const STOPS = Object.freeze([
  { screen: "market", sentence: "Offers from members, from near and from far. You may look at everything.", account: false },
  { screen: "chats", sentence: "Talk: meet somebody with a code, or open a room for several.", account: false },
  { screen: "polls", sentence: "Vote: what the members decide together.", account: false },
  { screen: "statistics", sentence: "The numbers: what the ledger itself counts, open to everybody.", account: false },
  { screen: "petitions", sentence: "Petitions: how a rule can be changed.", account: false },
  { screen: "help", sentence: "Help: how the money and the app work.", account: false },
  { screen: "quick", sentence: "Sell in seconds: a photo or a number fills in the offer.", account: true },
  { screen: "shelf", sentence: "Your shelf: what you offer, and what becomes of it.", account: true },
  { screen: "library", sentence: "Your library: what you bought, and how to take it to your other phone.", account: true },
  { screen: "receive", sentence: "Receive: your code, for somebody who pays you.", account: true },
  { screen: "history", sentence: "History: every {unit} that came and went.", account: true },
  { screen: "door", sentence: "Other ways in: the same app, seen from another side.", account: false },
]);
