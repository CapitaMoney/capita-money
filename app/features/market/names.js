// SPDX-License-Identifier: AGPL-3.0-only
// The words of the market: categories, labels, stages, and what went wrong
// (English; the screens put them into the language). The codes are those of
// crates/capita-market (offer.rs) and the upload tool; tests/shelf.test.mjs
// compares the lists with the Rust source.

/** Code → [kind, name]. A code is never given to another category. */
export const CATEGORIES = Object.freeze({
  1: ["work", "Music"], 2: ["work", "Books and texts"], 3: ["work", "Pictures"], 4: ["work", "Courses"], 5: ["work", "Software"],
  6: ["work", "Patterns and plans"], 7: ["work", "Films"], 9: ["work", "Other files"],
  20: ["thing", "House and garden"], 21: ["thing", "Clothes"], 22: ["thing", "Electronics"], 23: ["thing", "Books, music, films"], 24: ["thing", "For children"],
  25: ["thing", "Tools"], 26: ["thing", "Sport and leisure"], 27: ["thing", "Handmade"], 39: ["thing", "Other things"],
  40: ["service", "Languages"], 41: ["service", "Design"], 42: ["service", "Lessons"], 43: ["service", "Computer help"], 44: ["service", "Advice"], 59: ["service", "Other services"],
});
/** The doors into the search on the front of the room: [what it asks for, words]. */
export const DOORS = Object.freeze([["thing", "Things"], ["work", "Files"], ["service", "Online help"], ["gifts", "Given away"], ["corner", "1-cent corner"], ["tickets", "Listening tickets"]]);
/** Lists with nothing in them. */
export const NONE = Object.freeze({ orders: "You have not bought anything yet.", sales: "Nothing sold yet." });
/** What a bought file is, by how it is shown (logic.js `shownAs`). */
export const FILE_KINDS = Object.freeze({ sound: "To listen to", film: "To watch", picture: "To look at", book: "To read", pages: "To read or print", text: "To read", other: "For another app" });
/** What stands in the way of a listening ticket or a bought file („ticket", by its `about`). */
export const TICKET = Object.freeze({
  waiting: "The seller has not sent the key yet. When it has come, it opens here.",
  over: "The time of this ticket is over.",
  refunded: "This was given back, so it does not open any more.",
  open: "The seller has not sent it yet. Then you can keep a song.",
  used: "You have kept a song with this ticket already.",
  late: "The time for keeping a song with this ticket is over.",
  another: "This song is of another seller.",
  pending: "You are buying a song with this ticket already. Look into what you bought.",
  taken: "This does not work just now. Try again tomorrow.",
  new: "This song is too new. Try again later.",
});
/** What a digital work is besides: only a piece, or not finished. */
export const LABELS = Object.freeze({ 1: "Snippet", 2: "Outtake", 3: "Demo", 4: "Draft", 5: "Live", 6: "Rehearsal", 7: "Extra" });

/** Small drawings for what has no photo, 24 × 24: by category, else by kind. */
export const DRAWINGS = Object.freeze({
  work: "M6 3h8l4 4v14H6V3Zm8 0v4h4M12 10v7M9 14l3 3 3-3",
  thing: "M4 8l8-4 8 4v9l-8 4-8-4V8Zm0 0 8 4 8-4M12 12v9",
  service: "M4 6h16v10H4V6Zm5 14h6M12 16v4",
  1: "M9 18V6l10-2v12M9 18a2.5 2.5 0 1 1-5 0 2.5 2.5 0 0 1 5 0ZM19 16a2.5 2.5 0 1 1-5 0 2.5 2.5 0 0 1 5 0Z",
  2: "M12 6C9 4 6 4 3 5v14c3-1 6-1 9 1 3-2 6-2 9-1V5c-3-1-6-1-9 1Zm0 0v14",
  3: "M4 5h16v14H4V5Zm0 11 5-5 4 4 3-3 4 4M15.5 9.5h.1",
  7: "M4 5h16v14H4V5Zm4 0v14M16 5v14M4 10h4M4 14h4M16 10h4M16 14h4",
  20: "M4 11l8-7 8 7M6 10v10h12V10M10 20v-6h4v6",
  21: "M8 4 3 8l3 3 2-1v10h8V10l2 1 3-3-5-4a4 4 0 0 1-8 0Z",
  22: "M8 3h8v18H8V3Zm3 15h2",
  23: "M5 4h4v16H5V4Zm4 0h4v16H9V4Zm5 1 4-1 3 15-4 1L14 5Z",
  24: "M12 9a5 5 0 1 0 0 10 5 5 0 0 0 0-10ZM7 5a2.5 2.5 0 1 0 1 5M17 5a2.5 2.5 0 1 1-1 5M10.5 13h.1M13.5 13h.1M10.5 16h3",
  25: "M14 7a4 4 0 0 1 5-4l-2.500 2.500 2 2L21 5a4 4 0 0 1-5.500 5L7 18.500 4.500 16 13 8",
  26: "M6 13a4 4 0 1 0 0 8 4 4 0 0 0 0-8Zm12 0a4 4 0 1 0 0 8 4 4 0 0 0 0-8ZM6 17l4-8h6l2 8M10 9l3 8h-7M15 6h2",
  27: "M12 20C5 15 3 12 3 9a4.500 4.500 0 0 1 9-1 4.500 4.500 0 0 1 9 1c0 3-2 6-9 11Z",
});

/** What went wrong, by its code. Codes that are missing here are said as OTHER. */
export const WHY = Object.freeze({
  // the way there
  net: "The market cannot be reached just now. Try again in a moment.",
  "not-now": "The ledger cannot be read just now. Try again in a moment.",
  full: "The market has no room just now. Try again later.",
  "no-place": "This network has no market yet.",
  "no-module": "This copy of the app comes without the market.",
  "no-browser": "This browser cannot open the market. Try another one, or a newer version.",
  elsewhere: "The market is open in another window. Close that one first.",
  "not-kept": "This phone has no room left to keep it.",
  closed: "Buying and selling open later.",
  refused: "The ledger did not take it.",
  "other-account": "This phone belongs to another account now. Open the page once more.",
  // two phones of one person
  "no-answer": "The other phone did not answer. Show a new code and scan it once more.",
  "not-yours": "The other phone is not in use with your account. Nothing was handed over.",
  "no-code": "This code has run out. Show a new one on the other phone.",
  "nothing-here": "Nothing was bought on this phone that could be handed over.",
  "no-word": "The ledger does not know this phone as one of yours. Open your account on it first.",
  "asked-there": "Another phone of yours has asked for these files since. The answers go there. Ask once more if you want them here.",
  clock: "The clock of this phone is wrong. Set it right, then ask once more.",
  // buying
  gone: "This is not on the shelf any more.",
  expired: "This is not on the shelf any more.",
  price: "The price has changed meanwhile. Look at it once more.",
  funds: "You do not have enough {units} for this.",
  "may-not-sell": "This seller cannot sell just now.",
  "other-purchase": "What was paid is not what was offered. Send nothing; give the {units} back.",
  "not-bought": "The ledger does not show this purchase yet.",
  again: "You have bought this already.",
  // selling
  "no-id": "To sell this, verify first: free, about two minutes.",
  "no-email": "To sell this, confirm your e-mail address first.",
  "no-longer": "Your verification has run out. Renew it, then your things show again.",
  "no-member-yet": "You are new here: selling opens when your waiting time is over.",
  "not-registered": "This file is not in the registry as yours.",
  outdated: "Your shelf was changed on another phone. Try once more.",
  "too-many": "Your shelf is full.",
  "not-declared": "Say first that you may sell it and that you describe it truly.",
  banned: "This cannot be offered here.",
  "not-in-country": "The law there does not allow this ({country}).",
  doubt: "Look at your words once more: they sound like something that cannot be offered here.",
  "no-key": "The phone that put this on sale has its key. Mark it as sent there.",
  "unknown-offer": "Another phone of yours made this offer. Open the sale there.",
  "in-corner": "Only who has shown an ID takes something out of the 1-cent corner.",
  "corner-full": "All your places in the 1-cent corner are taken. The next buyer opens one more.",
  reader: "The app cannot show a sample of this kind yet.",
  // files on their way
  empty: "This file is empty or cannot be read.",
  twice: "You have picked this file already.",
  taken: "Somebody else has registered this work before.",
  sample: "The free sample does not fit: it is the whole work, or too large.",
  "too-large": "This file is too large.",
  "too-much": "Your files take more room than one seller has.",
  damaged: "This file is damaged.",
  program: "Programs cannot be sold here: nobody could check them for harm.",
  forbidden: "This file is known as harmful or forbidden.",
  "other-kind": "Files of this kind are not taken.",
  "other-sound": "Sound of this kind is not taken. Save it as MP3, WAV or FLAC.",
  "other-picture": "Pictures of this kind are not taken. Save it as JPG or PNG.",
  silent: "There is nothing to hear in this file.",
  "too-slow": "This phone took too long for the file. Try a smaller one, or a computer.",
  stopped: "This phone did not get through the file. Try a smaller one, or a computer.",
  unreadable: "The copyright check could not read this file.",
  lapsed: "The copyright check did not answer in time. Try again.",
  ledger: "The ledger did not take this file.",
  "no-check": "The copyright check cannot be reached. The rest goes on later.",
  tomorrow: "Too many files could not be read today. Go on tomorrow.",
  later: "This one goes on with the next try.",
  file: "Pick this file once more: it was lost in a break.",
  "other-file": "That was another file. Pick the same one once more.",
  "same-file": "Somebody else has registered the same file. If it is yours, say so.",
  alike: "This is very much like a work of somebody else. If it is yours, say so.",
  objected: "Your word is with the people who decide.",
  missed: "The time to answer is over, and this file counts as somebody else's. If it is yours, you can still say so once.",
  late: "Your word is with the people who decide.",
  busy: "One moment: the last step is still running.",
});
export const OTHER = "That did not work. Try again.";

/** What a field is called when it does not hold (`field`). */
export const FIELDS = Object.freeze({
  title: "Give it a title of at most 80 letters.",
  text: "The description is too long.",
  price: "Say a price above zero.",
  category: "Choose a category.",
  country: "Say in which country it is.",
  place: "Say where it can be picked up.",
  delivery: "Say how the buyer gets it: picked up, or by post.",
  postage: "Look at the postage once more.",
  photos: "One of the photos does not fit.",
  age: "The age mark is too low for what is in it.",
  parts: "Choose at least two of your files for a package.",
  gift: "What is given away is picked up; it cannot be sent.",
  ticket: "There are no songs for listening yet.",
  words: "Say in a few words what it is about.",
  home: "Say in the settings where you live: the law is not the same everywhere.",
});

/** Where a file is on its way to the shelf (upload.js). */
export const STATES = Object.freeze({
  waiting: "Waiting", ready: "Ready", checking: "Being compared with other works", registered: "Registered as yours", locked: "Locked for buyers",
  "on-shelf": "On the shelf, on its way to the buyers", done: "On sale", refused: "Not taken",
});
/** What the button beside a quarrel says (features/cases): nobody asked the others yet, the own side is missing, or it is under way. */
export const CASE = Object.freeze({ none: "Let others decide", say: "Others decide: say your side", open: "See how it stands" });
/** Where a purchase stands, in a word. */
export const STAGES = Object.freeze({
  waiting: "Paid and held", sent: "On its way", complained: "Something is wrong", accepted: "Received", paid: "Done", refunded: "Given back", unseen: "Not on the ledger yet",
});
/** What the age mark says without a number: not said, and 0. */
export const AGE_WORDS = Object.freeze({ "": "Not said", 0: "For everybody" });
