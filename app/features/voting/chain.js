// SPDX-License-Identifier: AGPL-3.0-only
// What the voting feature reads of the chain (pallet-capita-ballot, index
// 26, and the petition door, index 32): storage addresses and the SCALE forms of its values – the voter's
// and the trustee's. The runtime
// writes the same bytes into vectors.json (runtime/src/tests.rs,
// a_secret_poll_on_the_test_chain); tests/voting.test.mjs decodes them.
import { twox128, xxhash64 } from "../../chain/xxhash.js";
import { blake2b } from "../../chain/blake2b.js";
import { concat, u32le, hex, fromHex } from "../../chain/keys.js";

const enc = new TextEncoder();
const PALLET = "Ballot";
const prefix = (item, pallet = PALLET) => concat(twox128(enc.encode(pallet)), twox128(enc.encode(item)));
function u64le(n) {
  const out = new Uint8Array(8);
  let v = BigInt(n);
  for (let i = 0; i < 8; i++) { out[i] = Number(v & 0xffn); v >>= 8n; }
  return out;
}
const u16le = (n) => Uint8Array.of(n & 0xff, (n >> 8) & 0xff);
const twox64Concat = (bytes) => concat(u64le(xxhash64(bytes)), bytes);
const blake2_128Concat = (bytes) => concat(blake2b(bytes, 16), bytes);

/** Storage addresses. */
export const at = Object.freeze({
  nextPoll: () => prefix("NextPoll"),
  poll: (n) => concat(prefix("Polls"), twox64Concat(u32le(n))),
  pollText: (n) => concat(prefix("PollTexts"), twox64Concat(u32le(n))),
  censusVersion: () => prefix("CensusVersion"),
  leaves: (page) => concat(prefix("Leaves"), twox64Concat(u32le(page))),
  ballot: (poll, nullifierHex) => concat(prefix("Ballots"), twox64Concat(u32le(poll)), blake2_128Concat(fromHex(nullifierHex))),
  lastCast: (poll, nullifierHex) => concat(prefix("LastCast"), twox64Concat(u32le(poll)), blake2_128Concat(fromHex(nullifierHex))),
  // the trustees' side
  nextCouncil: () => prefix("NextCouncil"),
  council: (n) => concat(prefix("Councils"), twox64Concat(u32le(n))),
  deal: (council, dealer) => concat(prefix("Deals"), twox64Concat(u32le(council)), twox64Concat(u16le(dealer))),
  complaints: (council, dealer) => concat(prefix("Complaints"), twox64Concat(u32le(council)), twox64Concat(u16le(dealer))),
  shareKey: (council, trustee) => concat(prefix("ShareKeys"), twox64Concat(u32le(council)), twox64Concat(u16le(trustee))),
  tally: (poll) => concat(prefix("Tally"), twox64Concat(u32le(poll))),
  partials: (poll, trustee) => concat(prefix("Partials"), twox64Concat(u32le(poll)), twox64Concat(u16le(trustee))),
  /** The chain's clock (`Timestamp::Now`, milliseconds). */
  now: () => concat(twox128(enc.encode("Timestamp")), twox128(enc.encode("Now"))),
});

/** Where the round of the ratings in the chat stands (pallet-capita-ratings, index 42, ADR 0173): who can hand in a report now, about which month. */
export const ratingsRoundAt = () => prefix("Current", "Ratings");
/** The mark of who handed in about `month` (`Ratings::Handed`). */
export const ratingsHandedAt = (month, nullifierHex) => concat(prefix("Handed", "Ratings"), twox64Concat(u32le(month)), blake2_128Concat(fromHex(nullifierHex)));

const door = (item, n) => concat(prefix(item, "Petition"), twox64Concat(u32le(n)));
const marked = (item, n, nullifierHex) => concat(door(item, n), blake2_128Concat(fromHex(nullifierHex)));
/** Storage addresses of the petition door (pallet-capita-petition, index 32, ADR 0131). */
export const petitionAt = Object.freeze({
  nextRoll: () => prefix("NextRoll", "Petition"),
  roll: (n) => door("Rolls", n),
  next: () => prefix("NextPetition", "Petition"),
  petition: (n) => door("Petitions", n),
  words: (n) => door("WordsOf", n),
  removed: (n) => door("Removed", n),
  report: (n) => door("Reports", n),
  proposal: (n) => door("Proposals", n),
  topic: (id) => { const name = enc.encode(id); return concat(prefix("TopicStates", "Petition"), blake2_128Concat(concat(Uint8Array.of(name.length << 2), name))); },
  opener: (roll, nullifierHex) => marked("Openers", roll, nullifierHex),
  signer: (n, nullifierHex) => marked("Signers", n, nullifierHex),
});

/** Leaves per page of the census (pallet's PAGE). */
export const PAGE = 256;

// ------------------------------------------------------------ SCALE reading
function reader(bytes) {
  let i = 0;
  const take = (n) => { if (i + n > bytes.length) throw new Error("short value"); const s = bytes.subarray(i, i + n); i += n; return s; };
  const r = {
    u8: () => take(1)[0],
    u16: () => { const b = take(2); return b[0] | (b[1] << 8); },
    u32: () => { const b = take(4); return (b[0] | (b[1] << 8) | (b[2] << 16)) + b[3] * 2 ** 24; },
    u64: () => { const b = take(8); let v = 0n; for (let k = 7; k >= 0; k--) v = (v << 8n) | BigInt(b[k]); return Number(v); },
    compact() {
      const b = bytes[i];
      const mode = b & 3;
      if (mode === 0) { i += 1; return b >> 2; }
      if (mode === 1) { const v = take(2); return (v[0] | (v[1] << 8)) >> 2; }
      if (mode === 2) { const v = take(4); return ((v[0] | (v[1] << 8) | (v[2] << 16)) >>> 2) + v[3] * 2 ** 22; }
      throw new Error("big compact");
    },
    bytes32: () => hex(take(32)),
    vec: (item) => { const n = r.compact(); const out = []; for (let k = 0; k < n; k++) out.push(item()); return out; },
    text: () => new TextDecoder().decode(take(r.compact())),
    option: (item) => (r.u8() ? item() : null),
    done: () => i === bytes.length,
  };
  return r;
}

/** A poll as stored: everything fixed at its opening, the turnout, the count. */
export function decodePoll(bytes) {
  const r = reader(bytes);
  const p = {
    council: r.u32(),
    question: r.text(),
    options: r.vec(r.text),
    min: r.u8(),
    max: r.u8(),
    opens: r.u64(),
    closes: r.u64(),
    root: r.bytes32(),
    censusSize: r.u32(),
    censusVersion: r.u32(),
    scope: r.bytes32(),
    key: r.bytes32(),
    voters: r.u32(),
    result: r.option(() => r.vec(r.u64)),
    eligible: r.u32(),
  };
  if (!r.done()) throw new Error("poll: bytes left over");
  return p;
}

/** What a poll puts to the vote: the proposal and its research basis (task 2.42). */
export function decodePollText(bytes) {
  const r = reader(bytes);
  const t = { proposal: r.text(), basis: r.text() };
  if (!r.done()) throw new Error("poll text: bytes left over");
  return t;
}

/**
 * The count in a few words' worth of numbers: the option with most votes
 * (null on a tie or with no votes) and the turnout. Never who voted (O71).
 */
export function outcome(p) {
  if (!p.result) return null;
  const top = Math.max(...p.result);
  const leaders = p.result.flatMap((c, i) => (c === top ? [i] : []));
  return { leader: top > 0 && leaders.length === 1 ? leaders[0] : null, voters: p.voters, census: p.eligible };
}

/** A research basis that is a web address becomes a link; anything else stays text. */
export function basisLink(text) {
  try {
    const u = new URL(String(text));
    return u.protocol === "https:" || u.protocol === "http:" ? u.href : null;
  } catch {
    return null;
  }
}

/** A page of the census: commitment, the version that put it there and the one that emptied it. */
export function decodeLeaves(bytes) {
  const r = reader(bytes);
  const out = r.vec(() => ({ commitment: r.bytes32(), placed: r.u32(), removed: r.option(r.u32) }));
  if (!r.done()) throw new Error("leaves: bytes left over");
  return out;
}

const choice = (r) => ({ a: r.bytes32(), b: r.bytes32() });

/** The voter's stored ballot: its round, and its choices as they are now. */
export function decodeStoredBallot(bytes) {
  const r = reader(bytes);
  const choices = r.vec(() => choice(r));
  const round = r.u8();
  if (!r.done()) throw new Error("ballot: bytes left over");
  return { round, choices };
}

/** The choices of the voter's last ballot as cast (`LastCast`, ADR 0054). */
export function decodeChoices(bytes) {
  const r = reader(bytes);
  const choices = r.vec(() => choice(r));
  if (!r.done()) throw new Error("choices: bytes left over");
  return choices;
}

/** Where a council stands (`CouncilState`, by index). */
export const STATES = Object.freeze(["joining", "dealing", "checking", "ready", "failed", "answering"]);
/** Why a trustee was left out (`Fault`, by index). */
export const FAULTS = Object.freeze(["noBoxKey", "noDeal", "noAnswer", "wrongAnswer", "wrongDecryption"]);

/** A council of trustees as stored. */
export function decodeCouncil(bytes) {
  const r = reader(bytes);
  const flag = () => r.u8() === 1;
  const fault = () => {
    const kind = FAULTS[r.u8()];
    if (!kind) throw new Error("council: unknown fault");
    return kind === "wrongDecryption" ? { kind, poll: r.u32() } : { kind };
  };
  const c = {
    trustees: r.vec(r.bytes32),
    threshold: r.u16(),
    boxKeys: r.vec(() => r.option(r.bytes32)),
    dealt: r.vec(flag),
    checked: r.vec(flag),
    out: r.vec(() => r.option(fault)),
    state: STATES[r.u8()],
    stepEnds: r.u64(),
    key: r.option(r.bytes32),
  };
  if (!c.state) throw new Error("council: unknown state");
  if (!r.done()) throw new Error("council: bytes left over");
  return c;
}

/** The complaints against one dealer: who complained, whether answered. */
export function decodeComplaints(bytes) {
  const r = reader(bytes);
  const out = r.vec(() => ({ by: r.u16(), answered: r.option(r.bytes32) !== null }));
  if (!r.done()) throw new Error("complaints: bytes left over");
  return out;
}

/** The chain's clock in seconds (`Timestamp::Now` is in milliseconds). */
export function decodeNow(bytes) {
  return Math.floor(reader(bytes).u64() / 1000);
}

/** The poll's census as it was at the opening: emptied leaves as zero. */
export function censusOf(poll, pages) {
  const out = [];
  for (const page of pages) for (const leaf of page) {
    if (out.length >= poll.censusSize) break;
    const live = leaf.placed <= poll.censusVersion && (leaf.removed === null || leaf.removed > poll.censusVersion);
    out.push(live ? leaf.commitment : "0".repeat(64));
  }
  return out;
}

// ------------------------------------------------------------ petitions
/** Reads all of a value with `read`, or throws. */
function whole(bytes, what, read) {
  const r = reader(bytes);
  const value = read(r);
  if (!r.done()) throw new Error(`${what}: bytes left over`);
  return value;
}
/** Where a petition stands (`Stage`, by index). */
export const STAGES = Object.freeze(["collecting", "discussion", "research", "report", "writing", "proposal", "vote", "accepted", "rejected", "noQuorum", "uncounted", "notSupported", "unanswered", "takenDown"]);
/** Why words were taken down (`Reason`, by index). */
export const REASONS = Object.freeze(["law", "privatePerson"]);
function stage(r) {
  const name = STAGES[r.u8()];
  if (!name) throw new Error("petition: unknown stage");
  return name === "vote" ? { name, poll: r.u32() } : { name };
}
/** The census frozen for a time. */
export const decodeRoll = (bytes) => whole(bytes, "roll", (r) => ({
  root: r.bytes32(), censusSize: r.u32(), censusVersion: r.u32(), voters: r.u32(), members: r.u64(), from: r.u64(), until: r.u64(), keptUntil: r.u64(),
}));
/** The round of the ratings: the census to prove from, as a roll. */
export const decodeRatingsRound = (bytes) => whole(bytes, "ratings", (r) => ({
  month: r.u32(), root: r.bytes32(), censusSize: r.u32(), censusVersion: r.u32(), voters: r.u32(), until: r.u64(),
}));
/** A petition, without its words. */
export const decodePetition = (bytes) => whole(bytes, "petition", (r) => ({
  topic: r.text(), core: r.u8() === 1, roll: r.u32(), needed: r.u32(), signatures: r.u32(), stage: stage(r), until: r.u64(), look: r.u64(),
  quorum: r.u32(), counts: r.option(() => [r.u64(), r.u64()]), steps: r.vec(() => ({ stage: stage(r), at: r.u64() })),
}));
export const decodeWords = (bytes) => whole(bytes, "words", (r) => ({ title: r.text(), text: r.text() }));
export const decodeText = (bytes) => whole(bytes, "text", (r) => r.text());
export const decodeRemoved = (bytes) => whole(bytes, "removed", (r) => ({ reason: REASONS[r.u8()], at: r.u64() }));
export const decodeReport = (bytes) => whole(bytes, "report", (r) => ({ lawful: r.u8() === 1, supported: r.u8() === 1, text: r.text(), basis: r.text() }));
export const decodeTopicState = (bytes) => whole(bytes, "topic", (r) => ({
  round: r.option(() => ({ from: r.u64(), until: r.u64(), open: r.u32(), leaders: r.vec(() => [r.u32(), r.u32()]) })),
  running: r.option(r.u32), restsUntil: r.u64(),
}));

/** What the module needs of a poll to make a ballot. */
export const contextOf = (p) => ({ scope: p.scope, key: p.key, root: p.root, options: p.options.length, min: p.min, max: p.max });
