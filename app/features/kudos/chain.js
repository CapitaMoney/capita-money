// SPDX-License-Identifier: AGPL-3.0-only
// What the kudos feature writes to and reads of the chain
// (pallet-capita-kudos, index 28; ADR 0048): the calls `reserve` and
// `claim`, a giver's open reservations and the giver under a one-time key.
// The runtime writes the same bytes into vectors.json
// (runtime/src/tests.rs, the_app_reads_reserved_kudos_as_the_runtime_wrote_it);
// tests/kudos.test.mjs decodes them, and the runtime decodes the calls
// (app/tests/call-vectors.json).
import { twox128 } from "../../chain/xxhash.js";
import { blake2b } from "../../chain/blake2b.js";
import { concat, hex } from "../../chain/keys.js";

const enc = new TextEncoder();
export const PALLET = 28;
export const CALLS = Object.freeze({ reserve: 0, claim: 1 });
const prefix = (item) => concat(twox128(enc.encode("Kudos")), twox128(enc.encode(item)));
const blake2_128Concat = (bytes) => concat(blake2b(bytes, 16), bytes);

/** Storage addresses: a giver's list by account, the giver by one-time key (32 bytes each). */
export const at = Object.freeze({
  open: (account) => concat(prefix("Open"), blake2_128Concat(account)),
  giverOf: (key) => concat(prefix("Givers"), blake2_128Concat(key)),
});

const bytes32 = (b, what) => {
  if (!(b instanceof Uint8Array) || b.length !== 32) throw new TypeError(`${what}: 32 bytes`);
  return b;
};
function u64le(n) {
  let v = BigInt(n);
  const out = new Uint8Array(8);
  for (let k = 0; k < 8; k++) { out[k] = Number(v & 255n); v >>= 8n; }
  return out;
}
function u64(b, i) {
  let v = 0n;
  for (let k = 7; k >= 0; k--) v = (v << 8n) | BigInt(b[i + k]);
  return Number(v);
}

/** `kudos.reserve(key, amount)`: `cents` held for whoever holds the one-time key. */
export function reserve(key, cents) {
  if (!Number.isSafeInteger(cents) || cents <= 0) throw new TypeError("amount: whole cents above zero");
  return concat(Uint8Array.of(PALLET, CALLS.reserve), bytes32(key, "key"), u64le(cents));
}

/** `kudos.claim(key, signature)`: the one-time key's signature over claimMessage(key, own account). */
export function claim(key, signature) {
  if (!(signature instanceof Uint8Array) || signature.length !== 64) throw new TypeError("signature: 64 bytes");
  return concat(Uint8Array.of(PALLET, CALLS.claim), bytes32(key, "key"), signature);
}

/** What the receiver signs (`capita_core::kudos::claim_message`). */
export const claimMessage = (key, receiver) =>
  concat(enc.encode("capita kudos claim"), bytes32(key, "key"), bytes32(receiver, "account"));

/**
 * A giver's open reservations: [{ key (hex), cents, until (seconds) }];
 * [] when nothing is stored. A value laid out differently is refused.
 */
export function decodeOpen(b) {
  if (!b) return [];
  let n, i;
  const first = b[0];
  if ((first & 3) === 0) { n = first >> 2; i = 1; } else if ((first & 3) === 1) { n = (first | (b[1] << 8)) >> 2; i = 2; } else throw new RangeError("kudos list: not the bytes this app knows");
  if (b.length !== i + n * 48) throw new RangeError("kudos list: not the bytes this app knows");
  const out = [];
  for (let k = 0; k < n; k++, i += 48) out.push({ key: hex(b.slice(i, i + 32)), cents: u64(b, i + 32), until: u64(b, i + 40) });
  return out;
}

/** The giver under a one-time key (hex of 32 bytes), or null. */
export function decodeGiver(b) {
  if (!b) return null;
  if (b.length !== 32) throw new RangeError("kudos giver: not the bytes this app knows");
  return hex(b);
}
