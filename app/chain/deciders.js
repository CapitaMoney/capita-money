// SPDX-License-Identifier: AGPL-3.0-only
// What the app writes to and reads of those who decide quarrels
// (pallet-capita-deciders, index 43; ADR 0191, 0196). The runtime decodes the
// calls (app/tests/call-vectors.json) and writes the values the tests read
// (app/tests/cases-vectors.json, runtime/src/tests/deciders.rs).
//
// A subject: { kind, id } – "sale", "work" and "late" with a number, "move"
// and "offer" with 32 bytes as hex. The market's module names them the same
// (crates/capita-market/src/door.rs `subject_of`).
import { twox64, twox128 } from "./xxhash.js";
import { blake2b } from "./blake2b.js";
import { concat, fromHex, hex } from "./keys.js";

const enc = new TextEncoder();
export const DECIDERS = 43;
/** In the order of `Subject`. */
export const KINDS = Object.freeze(["sale", "work", "move", "offer", "late"]);
const NUMBERED = Object.freeze(["sale", "work", "late"]);

const bytes32 = (b, what) => {
  const v = typeof b === "string" ? fromHex(b) : b;
  if (!(v instanceof Uint8Array) || v.length !== 32) throw new TypeError(`${what}: 32 bytes`);
  return v;
};
function u64le(n) {
  if (!Number.isSafeInteger(n) || n < 0) throw new TypeError("number: a whole number");
  const out = new Uint8Array(8);
  new DataView(out.buffer).setBigUint64(0, BigInt(n), true);
  return out;
}

/** The subject as the ledger writes it. */
export function subjectBytes({ kind, id }) {
  const at = KINDS.indexOf(kind);
  if (at < 0) throw new TypeError("kind");
  return concat(Uint8Array.of(at), NUMBERED.includes(kind) ? u64le(id) : bytes32(id, "id"));
}
/** One name for a subject, to compare and to keep. */
export const nameOf = (subject) => hex(subjectBytes(subject));

/** Reads what the ledger wrote, from the front; `end` says that nothing is left. */
function reader(b) {
  const view = new DataView(b.buffer, b.byteOffset, b.length);
  let at = 0;
  const on = (n) => { if (at + n > b.length) throw new RangeError("deciders: not the bytes this app knows"); at += n; return at - n; };
  const self = {
    u8: () => b[on(1)],
    u32: () => view.getUint32(on(4), true),
    u64() {
      const v = view.getBigUint64(on(8), true);
      if (v > BigInt(Number.MAX_SAFE_INTEGER)) throw new RangeError("a number this app cannot count");
      return Number(v);
    },
    key() { const from = on(32); return hex(b.slice(from, from + 32)); },
    option(read) {
      const there = self.u8();
      if (there > 1) throw new RangeError("deciders: not the bytes this app knows");
      return there ? read() : null;
    },
    /** A list: none here is longer than 15. */
    list(read) {
      const n = self.u8();
      if (n & 3) throw new RangeError("deciders: not the bytes this app knows");
      return Array.from({ length: n >> 2 }, read);
    },
    subject() {
      const kind = KINDS[self.u8()];
      if (!kind) throw new RangeError("deciders: not the bytes this app knows");
      return { kind, id: NUMBERED.includes(kind) ? self.u64() : self.key() };
    },
    end(v) { if (at !== b.length) throw new RangeError("deciders: not the bytes this app knows"); return v; },
  };
  return self;
}

// ---------------------------------------------------------------- calls

const call = (at, ...rest) => concat(Uint8Array.of(DECIDERS, at), ...rest);
/** `deciders.open(subject, file, others)`: a party opens the case; `file`: the hash of their words. Only the board names `others`, at most two: whom a reported offer is about, and who must not decide. */
export const open = (subject, file, others = []) => {
  if (others.length > 2) throw new TypeError("others: two at most");
  return call(1, subjectBytes(subject), bytes32(file, "file"), Uint8Array.of(others.length << 2), ...others.map((o) => bytes32(o, "other")));
};
/** `deciders.answer(subject, answer)`: from 0 = the mildest; null: rather not. Who was drawn only says null this way: their answer goes sealed (`deciders.answer_sealed`, made by the voting module, see `decodeBallot`). */
export const answer = (subject, said) => call(2, subjectBytes(subject), said === null ? Uint8Array.of(0) : Uint8Array.of(1, said));
/** `deciders.say(subject, words)`: the hash of the other side's words, once. */
export const say = (subject, words) => call(4, subjectBytes(subject), bytes32(words, "words"));
/** `deciders.set_desk(desk)`: where sealed words are sent to. */
export const setDesk = ({ box, sign }) => call(5, bytes32(box, "box"), bytes32(sign, "sign"));

// ---------------------------------------------------------------- storage

const prefix = (item) => concat(twox128(enc.encode("Deciders")), twox128(enc.encode(item)));
const blake = (b) => concat(blake2b(b, 16), b);
export const at = Object.freeze({
  /** Who is on the board (`decodeBoard`). */
  board: () => prefix("Board"),
  /** Under it, one entry per open case (`subjectAt` the address, `decodeCase`). */
  cases: () => prefix("Cases"),
  case: (subject) => concat(prefix("Cases"), blake(subjectBytes(subject))),
  /** Under it, the open cases a person is party to (`subjectAt`). */
  partyTo: (person) => concat(prefix("PartyTo"), blake(bytes32(person, "person"))),
  /** The case a person is asked to decide (`decodeSubject`). */
  sits: (person) => concat(prefix("Sits"), blake(bytes32(person, "person"))),
  /** Under it, the sealed answers of each jury (`subjectAt`). */
  ballots: () => prefix("Ballots"),
  /** The sealed answers of one jury (`decodeBallot`). */
  ballot: (subject) => concat(prefix("Ballots"), blake(subjectBytes(subject))),
  /** What a trustee, by their number, opened of the sum. */
  opened: (subject, trustee) => { const b = Uint8Array.of(trustee & 255, trustee >> 8); return concat(prefix("Opened"), blake(subjectBytes(subject)), twox64(b), b); },
  /** What was said about a case, by whom (`decodeSaid`). */
  said: (subject) => concat(prefix("Said"), blake(subjectBytes(subject))),
  /** What was decided about a reported offer (`decodeOutcome`). */
  offer: (hash) => { const b = bytes32(hash, "hash"); return concat(prefix("Offers"), twox64(b), b); },
  /** The number of the shift now: cases count in shifts (`decodeShift`). */
  shift: () => concat(twox128(enc.encode("Writers")), twox128(enc.encode("CurrentShift"))),
});
/** The subject at the end of an address under `at.cases` or `at.partyTo`; `under`: that address. */
export function subjectAt(address, under) {
  const r = reader(address.slice(under.length + 16));
  return r.end(r.subject());
}

export const decodeBoard = (b) => { if (!b) return []; const r = reader(b); return r.end(r.list(r.key)); };
export const decodeSubject = (b) => { if (!b) return null; const r = reader(b); return r.end(r.subject()); };
/** { council, key }: whose trustees open the sum of a jury's answers, and what answers are sealed to; or null. The sum itself stays with the module. */
export const decodeBallot = (b) => { if (!b) return null; const r = reader(b); return { council: r.u32(), key: r.key() }; };
/** [{ by, words (the hash) }] */
export const decodeSaid = (b) => { if (!b) return []; const r = reader(b); return r.end(r.list(() => ({ by: r.key(), words: r.key() }))); };
export const decodeShift = (b) => { if (!b) return 0; const r = reader(b); return r.end(r.u32()); };
/** What was decided about an offer: 0 it stays, 1 it is taken down, null nothing yet. */
export const decodeOutcome = (b) => { if (!b) return null; const r = reader(b); return r.end(r.u8()); };
/**
 * A case { opened, parties, answers, jury, seats, votes: [{ by, answer }],
 * due, last } – times in shifts –, or null. Without a jury (`jury`) the board
 * decides, and `votes` are those who answered. Of a jury the ledger only says
 * that somebody answered, not what (`answer`: 255); `all`: everybody has.
 */
export function decodeCase(b) {
  if (!b) return null;
  const r = reader(b), opened = r.u32();
  r.u32(); // places
  r.key(); // the hash of the first words: `said` has it with who wrote them
  const parties = r.list(r.key), answers = r.u8(), seats = r.u8();
  r.u8(); // round
  const votes = r.list(() => ({ by: r.key(), answer: r.option(r.u8) }));
  r.u32(); // free since
  const due = r.u32(), last = r.u32();
  r.option(r.key); // whose open cases it counts among
  const all = seats > 0 && votes.length >= seats && votes.every((v) => v.answer !== null);
  return r.end({ opened, parties, answers, jury: seats > 0, seats, votes, all, due, last });
}
