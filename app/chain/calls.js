// SPDX-License-Identifier: AGPL-3.0-only
// The calls the screens send, in SCALE, and the chain state they read.
//
// Calls: `capita.open`, `capita.claim`, `capita.transfer` (ADR 0027),
// `capita.catchUp` (ADR 0043),
// `credential.present` / `credential.requestMove` from the identity
// service's answer, and the device calls of `pallet-capita-keys` (ADR 0020). The runtime decodes the same bytes in
// its tests (`runtime/src/tests.rs`, vectors `app/tests/call-vectors.json`
// made by `app/tests/make-call-vectors.mjs`).
//
// State: storage addresses (twox128 of pallet and item, then BLAKE2b-128 ‖
// key) and the few values the screens need – the keys of an account, its
// nonce, a pending home claim, the claim it holds, its balance, what the
// ledger remembers of it, the rules in force and the live numbers of the
// payout schedule by day (ADR 0036). The runtime writes those
// values for fixed inputs (`app/tests/state-vectors.json`); the app's tests
// read the same bytes. Nothing here is shown to the person.

import { blake2b } from "./blake2b.js";
import { twox64, twox128 } from "./xxhash.js";
import { KEYS, concat, compact, bytesVec, fromHex, hex, keyBytes } from "./keys.js";

/** Pallet indexes of the runtime (`runtime/src/lib.rs`) and the calls used. */
export const PALLETS = Object.freeze({ capita: 10, credential: 22, keys: KEYS.pallet });
export const CAPITA = Object.freeze({ open: 0, claim: 1, transfer: 2, catchUp: 11 });
export const CREDENTIAL = Object.freeze({ present: 0, requestMove: 4, stopMove: 5, prove: 8 });

const u16le = (n) => Uint8Array.of(n & 255, (n >>> 8) & 255);
const u32le = (n) => Uint8Array.of(n & 255, (n >>> 8) & 255, (n >>> 16) & 255, (n >>> 24) & 255);
function u64le(n) {
  let v = BigInt(n);
  const out = new Uint8Array(8);
  for (let k = 0; k < 8; k++) { out[k] = Number(v & 255n); v >>= 8n; }
  return out;
}
function exact(text, n, what) {
  const b = fromHex(text);
  if (b.length !== n) throw new TypeError(`${what}: ${n} bytes`);
  return b;
}
const option = (value, encode) => (value === null || value === undefined ? Uint8Array.of(0) : concat(Uint8Array.of(1), encode(value)));
/** A day "YYYY-MM-DD" as the chain's `Date`: year (u16), month, day. */
function dateBytes(text) {
  const m = /^(\d{4})-(\d{2})-(\d{2})$/.exec(String(text));
  if (!m) throw new TypeError("date: YYYY-MM-DD");
  const [year, month, day] = [Number(m[1]), Number(m[2]), Number(m[3])];
  const real = new Date(Date.UTC(year, month - 1, day));
  if (year < 1 || real.getUTCMonth() !== month - 1 || real.getUTCDate() !== day) throw new TypeError("date: not a day of the calendar");
  return Uint8Array.of(year & 255, year >> 8, month, day);
}

// ---------------------------------------------------------------- refusals

/**
 * Why the chain did not take a transaction, in words for the screen. There
 * is no fee; in its place every verified person has a number of free
 * transactions per day, and an account that is not verified can only verify
 * (ADR 0029). The node names the two cases by number (`pallet-capita-quota`:
 * `USED_UP` 32, `NOT_FOR_NEW_KEYS` 33). While an update converts the records
 * the chain takes nothing for some minutes (`UPDATING` 34, ADR 0170).
 * Anything else keeps the node's words.
 */
export function refusalWords(error) {
  const custom = /Custom error: (\d+)/.exec(String(error?.data ?? ""));
  if (custom?.[1] === "32") return "That was enough for today. Tomorrow it works again.";
  if (custom?.[1] === "33") return "Verify yourself first – then this works.";
  if (custom?.[1] === "34") return "The network is being updated. Try again in a few minutes.";
  return String(error?.message ?? "The network did not take it.");
}

// ---------------------------------------------------------------- calls

/** `capita.open()`: the account joins the ledger (no Capita before the verification). */
export const openAccount = () => Uint8Array.of(PALLETS.capita, CAPITA.open);

/**
 * `credential.stopMove()`: as the old key, "this was not me" – the waiting
 * move of the account is stopped and the account stays locked until the
 * second check decides (ADR 0028); as the new key, the move is withdrawn.
 */
export const stopMove = () => Uint8Array.of(PALLETS.credential, CREDENTIAL.stopMove);

/** `capita.claim()`: the Capita that fell due – the birthdays – reach the account. */
export const claim = () => Uint8Array.of(PALLETS.capita, CAPITA.claim);

/** `capita.transfer(to, amount)`: `cents` to the account `to` (its 32 bytes). */
export function transfer(to, cents) {
  if (!(to instanceof Uint8Array) || to.length !== 32) throw new TypeError("account: 32 bytes");
  if (!Number.isSafeInteger(cents) || cents <= 0) throw new TypeError("amount: whole cents above zero");
  return concat(Uint8Array.of(PALLETS.capita, CAPITA.transfer), to, u64le(cents));
}

/**
 * Most versions of the rules one call of the chain loads
 * (`capita_core::history::MAX_VERSIONS_PER_CALL`, ADR 0043): an account
 * whose call would reach back across more catches up first.
 */
export const MAX_VERSIONS = 16;

/**
 * `capita.catch_up(account, from)`: brings the account forward across the
 * versions of the rules from position `from` – the one in force when it last
 * settled – as far as one call loads. Changes nothing it is entitled to or
 * owes; anyone may send it (ADR 0043).
 */
export function catchUp(account, from) {
  if (!(account instanceof Uint8Array) || account.length !== 32) throw new TypeError("account: 32 bytes");
  if (!Number.isInteger(from) || from < 0 || from > 0xffffffff) throw new TypeError("from: a position");
  return concat(Uint8Array.of(PALLETS.capita, CAPITA.catchUp), account, u32le(from));
}

/**
 * `Claim` in SCALE, from the JSON the identity service answers
 * (`capita_issuer::http::call_json`). The service sends no residence and no
 * attributes; a claim with either is refused here rather than guessed. The
 * date of birth (`born`, "YYYY-MM-DD" or null) is part of what it signed.
 */
export function claimBytes(c) {
  if (c.residence !== null && c.residence !== undefined) throw new TypeError("claim with residence");
  return concat(
    u32le(c.issuer),
    exact(c.serial, 16, "serial"),
    exact(c.subject, 32, "subject"),
    exact(c.subjectRef, 32, "subjectRef"),
    option(c.replaces, (r) => exact(r, 32, "replaces")),
    Uint8Array.of(c.level),
    Uint8Array.of(0), // residence: none
    option(c.born, dateBytes), // date of birth: the ledger issues Capita by age
    compact(c.attributes?.length ?? 0), // only in a claim about a verification step (ADR 0120)
    ...(c.attributes ?? []).map(({ key, value }) => concat(u16le(key), u64le(value))),
    u64le(c.issuedAt),
    option(c.expiresAt, u64le),
  );
}

/**
 * The call an answer of the identity service asks for: `credential.present`
 * or, for a person whose account moves to this key, `credential.requestMove`.
 * No name: an identity's name is public for ever; the chain derives one.
 */
export function claimCall(answer) {
  if (answer.claim.attributes?.length) throw new TypeError("claim with attributes");
  const index = { "credential.present": CREDENTIAL.present, "credential.requestMove": CREDENTIAL.requestMove }[answer.call];
  if (index === undefined) throw new TypeError(`unknown call ${answer.call}`);
  return concat(
    Uint8Array.of(PALLETS.credential, index),
    claimBytes(answer.claim),
    Uint8Array.of(0), exact(answer.signature, 64, "signature"), // Signature::Ed25519
    Uint8Array.of(0), // name: none
  );
}

/** How the ledger numbers a person: by the realm of the service and the key the service gives them (`person_bytes`). */
export const personOf = (realm, ref) => blake2b(concat(enc.encode("capita-person-v1"), Uint8Array.of(realm >>> 24, (realm >>> 16) & 255, (realm >>> 8) & 255, realm & 255), ref));

/**
 * `answer` of the identity service with the call that is right for the account
 * `id` now. The service does not learn whether an earlier claim ever arrived;
 * the ledger knows (`read`): while another account holds the person, that one
 * moves here (`from`), else the claim is presented.
 */
export async function addressed(read, id, answer) {
  const { claim } = answer, service = decodeIssuer(await read(at.issuer(claim.issuer)));
  if (!service) return answer; // no service the ledger knows: it says so itself
  let holder = null;
  for (const ref of [claim.subjectRef, claim.replaces]) {
    if (ref && !holder) holder = await read(at.personAccount(personOf(service.realm, fromHex(ref.replace(/^0x/, "")))));
  }
  for (let n = 0, next; holder && n < 64 && (next = await read(at.movedTo(holder))); n++) holder = next;
  const moves = !!holder && hex(holder) !== hex(id);
  return { ...answer, call: moves ? "credential.requestMove" : "credential.present", from: moves ? "0x" + hex(holder) : null };
}

/** The number that says "step proven" in a claim: 1000 + the step's number (`StepKind::attribute`). */
export const stepAttribute = (kind) => 1000 + STEPS.indexOf(kind);

/**
 * `credential.prove(claim, signature)`: one verification step proven (ADR
 * 0120). Such a claim says the step and nothing about the person.
 */
export function proveCall({ claim, signature }) {
  const [step, more] = claim.attributes ?? [];
  if (!step || more || claim.born || !STEPS[step.key - 1000] || STEPS[step.key - 1000] === "document") throw new TypeError("not a claim about one step");
  return concat(Uint8Array.of(PALLETS.credential, CREDENTIAL.prove), claimBytes(claim), Uint8Array.of(0), exact(signature, 64, "signature"));
}

/** `keys.add_key(key, possession)` from the bytes a new device handed over. */
export const addKeyRaw = (keyRaw, possessionRaw) => concat(Uint8Array.of(PALLETS.keys, KEYS.addKey), keyRaw, possessionRaw);
/** `keys.remove_key(key)` from a key's bytes. */
export const removeKeyRaw = (keyRaw) => concat(Uint8Array.of(PALLETS.keys, KEYS.removeKey), keyRaw);
/** `keys.claim_home()`, `keys.take_home()`, `keys.refuse_home()`. */
export const claimHome = () => Uint8Array.of(PALLETS.keys, KEYS.claimHome);
export const takeHome = () => Uint8Array.of(PALLETS.keys, KEYS.takeHome);
export const refuseHome = () => Uint8Array.of(PALLETS.keys, KEYS.refuseHome);

// ---------------------------------------------------------------- storage addresses

const enc = new TextEncoder();
const prefix = (pallet, item) => concat(twox128(enc.encode(pallet)), twox128(enc.encode(item)));

/** Address of a `Blake2_128Concat` map entry. */
export const mapKey = (pallet, item, key) => concat(prefix(pallet, item), blake2b(key, 16), key);

/** A day number (days since 1970-01-01), or a position, as SCALE `u32`. */
const dayBytes = (day) => {
  if (!Number.isInteger(day) || day < 0 || day > 0xffffffff) throw new TypeError("day or position");
  return Uint8Array.of(day & 255, (day >>> 8) & 255, (day >>> 16) & 255, (day >>> 24) & 255);
};

export const at = Object.freeze({
  keys: (account) => mapKey("Keys", "Keys", account),
  nonce: (account) => mapKey("Keys", "Nonce", account),
  homeClaim: (account) => mapKey("Keys", "HomeClaim", account),
  keyOwner: (keyRaw) => mapKey("Keys", "KeyOwner", keyRaw),
  credential: (account) => mapKey("Credential", "Credentials", account),
  issuer: (id) => concat(prefix("Credential", "Issuers"), twox64(dayBytes(id)), dayBytes(id)),
  // the account that moves to this one, while the move waits (ADR 0028)
  moveOf: (account) => mapKey("Credential", "MoveOf", account),
  capitaAccount: (account) => mapKey("Capita", "Accounts", account),
  balance: (account) => mapKey("Capita", "Balances", account),
  /** The Capita an account has reserved for kudos (`decodeReserved`). */
  reserved: (account) => mapKey("Kudos", "Open", account),
  movedTo: (account) => mapKey("Capita", "MovedTo", account),
  /** The account a verified person holds, by their number (`personOf`). */
  personAccount: (person) => mapKey("Capita", "PersonAccount", person),
  // the versions of the rules: how many, and each by its position (ADR 0043)
  rulesCount: () => prefix("Capita", "ParamsCount"),
  rulesVersion: (index) => concat(prefix("Capita", "ParamsVersions"), twox64(dayBytes(index)), dayBytes(index)),
  closedUntil: () => prefix("Capita", "ClosedUntil"),
  /** The first day without a verification (a day number); nothing while there is one, or never was. */
  lapsed: (account) => concat(prefix("Capita", "LapsedMembers"), twox64(account), account),
  /** Something, if the account closed by itself (ADR 0193): verified again, it opens. */
  rested: (account) => mapKey("Capita", "Rested", account),
  dayRecord: (day) => concat(prefix("Capita", "DayRecords"), twox64(dayBytes(day)), dayBytes(day)),
});

// ---------------------------------------------------------------- reading values

class Reader {
  constructor(bytes) { this.b = bytes; this.i = 0; }
  take(n) {
    if (this.i + n > this.b.length) throw new RangeError("short value");
    const out = this.b.slice(this.i, this.i + n);
    this.i += n;
    return out;
  }
  u8() { return this.take(1)[0]; }
  u16() { const b = this.take(2); return b[0] | (b[1] << 8); }
  u32() { const b = this.take(4); return (b[0] | (b[1] << 8) | (b[2] << 16)) + b[3] * 2 ** 24; }
  u64() { const b = this.take(8); let v = 0n; for (let k = 7; k >= 0; k--) v = (v << 8n) | BigInt(b[k]); return Number(v); }
  compact() {
    const first = this.b[this.i];
    const mode = first & 3;
    if (mode === 0) { this.i += 1; return first >> 2; }
    if (mode === 1) { const b = this.take(2); return (b[0] | (b[1] << 8)) >> 2; }
    if (mode === 2) return this.u32() >>> 2;
    throw new RangeError("compact too large");
  }
  option(read) { return this.u8() === 1 ? read() : null; }
  /** The chain's `Date` as "YYYY-MM-DD". */
  date() {
    const two = (n) => String(n).padStart(2, "0");
    return `${String(this.u16()).padStart(4, "0")}-${two(this.u8())}-${two(this.u8())}`;
  }
  country() { const c = this.take(2); return String.fromCharCode(c[0], c[1]); }
  /** Every byte must have been read: a value laid out differently is refused, not guessed. */
  end(what) { if (this.i !== this.b.length) throw new RangeError(`${what}: not the bytes this app knows`); }
}

const KEY_LENGTH = [32, 33, 33, 33];
const KIND = ["ed25519", "passkey", "hardware", "card"];

/** One `DeviceKey`: { kind, raw } – raw = its SCALE bytes (the chain's name for it). */
function deviceKey(r) {
  const tag = r.u8();
  if (tag > 3) throw new RangeError("unknown key kind");
  return { kind: KIND[tag], raw: concat(Uint8Array.of(tag), r.take(KEY_LENGTH[tag])) };
}

/** `Keys::Keys`: the account's keys, home key first. */
export function decodeKeys(bytes) {
  if (!bytes) return [];
  const r = new Reader(bytes);
  return Array.from({ length: r.compact() }, () => deviceKey(r));
}

/** `Keys::Nonce` (missing = 0). */
export const decodeNonce = (bytes) => (bytes ? new Reader(bytes).u32() : 0);

/** An entry of the ledger's list of identity services (`Credential::Issuers`): { keys, realm, active }; its Ed25519 keys. */
export function decodeIssuer(bytes) {
  if (!bytes?.length) return null;
  const r = new Reader(bytes);
  r.take(r.compact()); // its did
  const keys = Array.from({ length: r.compact() }, () => ({ kind: r.u8(), key: r.take(32) })).filter((k) => k.kind === 0).map((k) => k.key);
  // The state is the last byte: 0 = active.
  return { keys, realm: r.u32(), active: bytes[bytes.length - 1] === 0 };
}

/** The keys of an identity service the ledger trusts now. */
export const decodeIssuerKeys = (bytes) => { const service = decodeIssuer(bytes); return service?.active ? service.keys : []; };

/** `Keys::HomeClaim`: { key, since } (seconds), or null. */
export function decodeHomeClaim(bytes) {
  if (!bytes) return null;
  const r = new Reader(bytes);
  return { key: deviceKey(r), since: r.u64() };
}

/** `Credential::Credentials`: { level, born, issuedAt, expiresAt } of the claim held, or null. */
export function decodeCredential(bytes) {
  if (!bytes) return null;
  const r = new Reader(bytes);
  r.take(4 + 16 + 32 + 32); // issuer, serial, subject, person key
  r.option(() => r.take(32)); // replaces
  const level = r.u8();
  r.option(() => r.take(2 + 8)); // residence: country, proven at
  const born = r.option(() => r.date());
  for (let n = r.compact(); n > 0; n--) r.take(2 + 8); // attributes
  const issuedAt = r.u64();
  const expiresAt = r.option(() => r.u64());
  return { level, born, issuedAt, expiresAt };
}

// ---------------------------------------------------------------- money (ADR 0027)

/** `Kudos::Open`: the cents still reserved at `secs` (seconds since 1970-01-01). */
export function decodeReserved(bytes, secs) {
  if (!bytes) return 0;
  const r = new Reader(bytes);
  let cents = 0;
  for (let n = r.compact(); n > 0; n--) {
    r.take(32); // the one-time key
    const amount = r.u64();
    if (secs < r.u64()) cents += amount;
  }
  r.end("reserved");
  return cents;
}

/** `Capita::Balances`: cents (missing = 0). */
export function decodeBalance(bytes) {
  if (!bytes) return 0;
  const r = new Reader(bytes);
  const b = r.take(8);
  r.end("balance");
  let v = 0n;
  for (let k = 7; k >= 0; k--) v = (v << 8n) | BigInt(b[k]);
  return Number(BigInt.asIntN(64, v));
}

// "frozen": by the authority. "holder-frozen": locked by its own holder.
// "disputed": a move to a new key was stopped and waits for the second
// check (ADR 0028). "moving": a new verification claimed the account for a
// new key; locked until the move completes at `moveUntil` (owner O52).
// Only an active account spends or claims.
const STATUS = ["active", "frozen", "closed", "holder-frozen", "disputed", "moving"];

/**
 * `Capita::Accounts`: what the ledger remembers of an account, as far as
 * the screens need it – or null if the account is not open. Times in
 * seconds, amounts in cents.
 */
export function decodeAccount(bytes) {
  if (!bytes) return null;
  const r = new Reader(bytes);
  r.take(32); // the account itself
  const person = r.option(() => r.take(32)) !== null;
  const status = STATUS[r.u8()];
  if (!status) throw new RangeError("account: unknown status");
  let moveUntil = null;
  if (status === "moving") { moveUntil = r.u64(); r.u8(); } // and whether its holder had locked it
  const openedAt = r.u64();
  r.take(2 + 8); // step of the ladder, and since when
  const level = r.u8();
  const levelUntil = r.option(() => r.u64());
  const country = r.option(() => { const c = r.country(); r.take(8); return c; });
  const born = r.option(() => r.date());
  const welcomed = r.u8() === 1; // the welcome gift was accounted (paid, or waiting in the hold)
  const heldUntil = r.option(() => r.u64()); // the new-member hold: nothing created before (ADR 0044)
  r.take(16 + 8); // seniority ramp of the cap
  r.take(8 + 16 + 8); // issuance by rate: anchor, rate, paid since the anchor
  const paidUntil = r.u64();
  const lastClaim = r.u64();
  const carriedCents = r.u64(); // set aside at a change of the verification, minted by the next claim …
  const carriedRipeAt = r.u64(); // … from this moment on
  r.take(8 + 8); // credit line, debt
  r.option(() => r.take(32)); // lender
  const demurrageSettledAt = r.u64();
  r.take(8 + 8); // the remainder of demurrage; latest time seen
  const moves = r.u64(); // ledger operations of this account so far
  r.take(8); // revision
  // Every year of life pays once (ADR 0120): the steps proven, the years
  // paid (one bit each), the age where childhood ends (null before the
  // document), since when the next year is waited for, and what stays in
  // the account until the document.
  const proven = r.u8();
  const bits = r.take(16);
  const years = {
    proven: STEPS.filter((_, i) => proven & (1 << i)), paid: [...Array(128).keys()].filter((year) => (bits[year >> 3] >> (year & 7)) & 1), until: r.option(() => r.u16()),
    since: r.u64(), lockedCents: r.u64(),
    // what birthdays did not pay because no document proves the age (ADR 0195)
    heldCents: r.u64(),
  };
  r.end("account");
  return { person, status, moveUntil, openedAt, level, levelUntil, country, born, welcomed, heldUntil, paidUntil, lastClaim, carriedCents, carriedRipeAt, demurrageSettledAt, moves, years };
}

/** One age group of the payout schedule: weight (ppm), lid (years or null), cap (cents, null = the GNI). */
function ageGroup(r) {
  const weightPpm = r.u32();
  const ageLid = r.option(() => r.u16());
  const tag = r.u8();
  if (tag > 1) throw new RangeError("rules: unknown yearly cap");
  const capCents = tag === 1 ? r.u64() : null;
  return { weightPpm, ageLid, capCents };
}

/**
 * The names of the swappable formulas (ADR 0037), by their tag on the chain:
 * the order of `capita_core::issuance::policy` (append only). The runtime
 * test `the_app_reads_the_ledger_as_the_runtime_wrote_it` checks them.
 */
export const POLICY_NAMES = {
  payout: ["age-weight", "flat-per-person", "age-ladder"],
  backing: ["uncovered-room", "full-revenue", "money-target"],
  distribution: ["members-and-expected", "verified-only"],
  release: ["lowest-of-hold-days", "straight-baseline", "never-falling"],
};

/** The verification steps by their number on the chain (`StepKind` in capita-core). */
export const STEPS = Object.freeze(["email", "selfie", "document", "bank-cent", "address-letter", "face-check"]);
function stepName(tag) {
  if (tag >= STEPS.length) throw new RangeError("rules: unknown verification step");
  return STEPS[tag];
}

/** The payout schedule (rules file `issuance.*`, ADR 0036; formulas ADR 0037). */
function issuance(r) {
  const minLevel = r.u8();
  const workingFromAge = r.u16();
  const pensionFromAge = r.u16();
  const kids = ageGroup(r);
  const working = ageGroup(r);
  const pension = ageGroup(r);
  const gniDefaultCents = r.u64();
  const gni = Array.from({ length: r.compact() }, () => ({ country: r.country(), cents: r.u64(), year: r.u16() }));
  const stepCents = r.u64();
  const backingTargetPpm = r.u32();
  const ceilingStartCents = r.u64();
  const ceilingMaxCents = r.u64();
  const holdDays = r.u16();
  const seedCents = r.u64();
  const policy = {};
  for (const [formula, names] of Object.entries(POLICY_NAMES)) {
    const tag = r.u8();
    if (tag >= names.length) throw new RangeError(`rules: unknown ${formula} policy`);
    policy[formula] = names[tag];
  }
  const moneyTargetMonths = r.u8();
  const newMemberHoldDays = r.u16();
  // The age ladder and its two use signals (ADR 0050).
  const dose = {
    startCents: r.u64(), riseCents: r.u64(), maxCents: r.u64(), stepMonth: r.u8(), stepDay: r.u8(),
    windowDays: r.u16(), minActiveMembers: r.u32(), unspentHoldAbovePpm: r.u32(), emptyRiseAbovePpm: r.u32(),
    emptyBelowPpm: r.u32(), workingAgeLid: r.u8() === 1, elderlyFactorPpm: r.u32(), signals: r.u8() === 1,
  };
  // One verification per year of life (ADR 0120).
  const years = {
    on: r.u8() === 1,
    steps: Array.from({ length: r.compact() }, () => ({ kind: stepName(r.u8()), years: r.u8(), open: r.u8() === 1 })),
    fullFrom: stepName(r.u8()), backPayDays: r.u16(), nextYearDays: r.u16(),
  };
  // Below this verification level nothing proves the age: it counts up to the lid (null: as stated; ADR 0195).
  const unprovenAge = { lid: r.option(() => r.u16()), provenFrom: r.u8() };
  return {
    minLevel, workingFromAge, pensionFromAge, kids, working, pension, gniDefaultCents, gni,
    stepCents, backingTargetPpm, ceilingStartCents, ceilingMaxCents, holdDays, seedCents,
    policy, moneyTargetMonths, newMemberHoldDays, dose, years, unprovenAge,
  };
}

/** One version of the rules: the values the money screens show or count with. */
function rulesVersion(r) {
  const version = r.u32();
  const validFrom = r.u64();
  for (let n = r.compact(); n > 0; n--) r.take(2 + 1 + 16); // the ladder
  const schedule = issuance(r);
  const claimWindow = r.u64();
  r.take(8 + 8); // caps: period, global cap
  for (let n = r.compact(); n > 0; n--) r.take(2 + 8 + 4); // caps per country
  r.take(8); // seniority ramp
  r.take(8 + 8 + 4); // lending
  const demurragePpm = r.u32();
  r.take(8 + 8); // demurrage: period, free allowance
  const ripening = r.u64();
  for (let n = r.compact(); n > 0; n--) r.take(2); // sponsor keys
  r.take(1); // balance of a closed account
  return { version, validFrom, issuance: schedule, claimWindow, demurragePpm, ripening };
}

/** `Capita::ParamsVersions`: one version of the rules, or null. */
export function decodeVersion(bytes) {
  if (!bytes) return null;
  const r = new Reader(bytes);
  const version = rulesVersion(r);
  r.end("rules");
  return version;
}

/** `Capita::ParamsCount`: how many versions of the rules there are. */
export const decodeRulesCount = (bytes) => (bytes ? new Reader(bytes).u32() : 0);

/** `Capita::ClosedUntil`: the last day the ledger closed (days since 1970-01-01), or null. */
export const decodeClosedUntil = (bytes) => (bytes ? new Reader(bytes).u32() : null);

/** `Capita::LapsedMembers`: a day number too. */
export const decodeLapsed = decodeClosedUntil;

const CHANGE = ["same", "rise", "fall"];

/**
 * `Capita::DayRecords`: the live numbers of one closed day (ADR 0036), or
 * null. Amounts in cents; `totalAgeWeight` in millionths of a weighted year.
 */
export function decodeDay(bytes) {
  if (!bytes) return null;
  const r = new Reader(bytes);
  const day = {
    verifiedMembers: r.u64(),
    expectedNewMembers: r.u64(),
    revenueCents: r.u64(),
    circulationCents: r.u64(),
    roomCents: r.u64(),
    totalAgeWeight: r.u64(),
    baselineCents: r.u64(),
    ceilingCents: r.u64(),
  };
  const kind = CHANGE[r.u8()];
  if (!kind) throw new RangeError("day: unknown change");
  day.change = { kind, cents: kind === "same" ? 0 : r.u64() };
  day.doseStepCents = r.u8() === 1 ? r.u64() : null; // the age ladder, while in force
  r.end("day");
  return day;
}

/** The kind of device a key stands for, in the words the screens use. */
export const deviceOf = (keyRaw) => (keyRaw[0] === 2 ? "phone" : "browser");

/** The SCALE bytes of the app's own key object (chain name of the key). */
export const rawOf = (key) => keyBytes(key);

export { hex, fromHex, bytesVec };
