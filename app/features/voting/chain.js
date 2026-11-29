// SPDX-License-Identifier: AGPL-3.0-only
// What the voting feature reads of the chain (pallet-capita-ballot, index
// 26): storage addresses and the SCALE forms of its values. The runtime
// writes the same bytes into vectors.json (runtime/src/tests.rs,
// a_secret_poll_on_the_test_chain); tests/voting.test.mjs decodes them.
import { twox128, xxhash64 } from "../../chain/xxhash.js";
import { blake2b } from "../../chain/blake2b.js";
import { concat, u32le, hex, fromHex } from "../../chain/keys.js";

const enc = new TextEncoder();
const PALLET = "Ballot";
const prefix = (item) => concat(twox128(enc.encode(PALLET)), twox128(enc.encode(item)));
function u64le(n) {
  const out = new Uint8Array(8);
  let v = BigInt(n);
  for (let i = 0; i < 8; i++) { out[i] = Number(v & 0xffn); v >>= 8n; }
  return out;
}
const twox64Concat = (bytes) => concat(u64le(xxhash64(bytes)), bytes);
const blake2_128Concat = (bytes) => concat(blake2b(bytes, 16), bytes);

/** Storage addresses. */
export const at = Object.freeze({
  nextPoll: () => prefix("NextPoll"),
  poll: (n) => concat(prefix("Polls"), twox64Concat(u32le(n))),
  leaves: (page) => concat(prefix("Leaves"), twox64Concat(u32le(page))),
  ballot: (poll, nullifierHex) => concat(prefix("Ballots"), twox64Concat(u32le(poll)), blake2_128Concat(fromHex(nullifierHex))),
});

/** Leaves per page of the census (pallet's PAGE). */
export const PAGE = 256;

// ------------------------------------------------------------ SCALE reading
function reader(bytes) {
  let i = 0;
  const take = (n) => { if (i + n > bytes.length) throw new Error("short value"); const s = bytes.subarray(i, i + n); i += n; return s; };
  const r = {
    u8: () => take(1)[0],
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
  };
  if (!r.done()) throw new Error("poll: bytes left over");
  return p;
}

/** A page of the census: commitment and the version that emptied it. */
export function decodeLeaves(bytes) {
  const r = reader(bytes);
  const out = r.vec(() => ({ commitment: r.bytes32(), removed: r.option(r.u32) }));
  if (!r.done()) throw new Error("leaves: bytes left over");
  return out;
}

/** The voter's stored ballot: only its round matters to the app. */
export function decodeStoredBallot(bytes) {
  const r = reader(bytes);
  r.vec(() => [r.bytes32(), r.bytes32()]);
  const round = r.u8();
  if (!r.done()) throw new Error("ballot: bytes left over");
  return { round };
}

/** The poll's census as it was at the opening: emptied leaves as zero. */
export function censusOf(poll, pages) {
  const out = [];
  for (const page of pages) for (const leaf of page) {
    if (out.length >= poll.censusSize) break;
    const live = leaf.removed === null || leaf.removed > poll.censusVersion;
    out.push(live ? leaf.commitment : "0".repeat(64));
  }
  return out;
}

/** What the module needs of a poll to make a ballot. */
export const contextOf = (p) => ({ scope: p.scope, key: p.key, root: p.root, options: p.options.length, min: p.min, max: p.max });
