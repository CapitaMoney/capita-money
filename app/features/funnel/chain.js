// SPDX-License-Identifier: AGPL-3.0-only
// What the funnel feature reads of the chain (pallet-capita-funnel, index
// 27; ADR 0046): the account's own record and the number of its receiver.
// The runtime writes the same bytes into vectors.json
// (runtime/src/tests.rs, the_app_reads_the_funnel_as_the_runtime_wrote_it);
// tests/funnel.test.mjs decodes them.
import { twox128 } from "../../chain/xxhash.js";
import { blake2b } from "../../chain/blake2b.js";
import { concat, hex } from "../../chain/keys.js";

const enc = new TextEncoder();
const PALLET = "Funnel";
const prefix = (item) => concat(twox128(enc.encode(PALLET)), twox128(enc.encode(item)));
const blake2_128Concat = (bytes) => concat(blake2b(bytes, 16), bytes);

/** Storage addresses, by the 32 bytes of an account. */
export const at = Object.freeze({
  pass: (account) => concat(prefix("Passes"), blake2_128Concat(account)),
  senders: (account) => concat(prefix("Senders"), blake2_128Concat(account)),
});

function u64(b, i) {
  let v = 0n;
  for (let k = 7; k >= 0; k--) v = (v << 8n) | BigInt(b[i + k]);
  return Number(v);
}

/**
 * The record of a sender (`capita_core::funnel::Pass`): { payout, at, to,
 * sent, passed } – cents, seconds, the receiver's hex or null. null for no
 * record. A value laid out differently is refused, never guessed.
 */
export function decodePass(bytes) {
  if (!bytes) return null;
  const some = bytes[16];
  const size = some === 1 ? 58 : 26;
  if ((some !== 0 && some !== 1) || bytes.length !== size) throw new RangeError("funnel record: not the bytes this app knows");
  const to = some === 1 ? hex(bytes.slice(17, 49)) : null;
  const rest = some === 1 ? 49 : 17;
  const passed = bytes[rest + 8];
  if (passed !== 0 && passed !== 1) throw new RangeError("funnel record: not the bytes this app knows");
  return { payout: u64(bytes, 0), at: u64(bytes, 8), to, sent: u64(bytes, rest), passed: passed === 1 };
}

/** The number of senders of a receiver (`u32`); 0 when nothing is stored. */
export function decodeSenders(bytes) {
  if (!bytes) return 0;
  if (bytes.length !== 4) throw new RangeError("funnel number: not the bytes this app knows");
  return (bytes[0] | (bytes[1] << 8) | (bytes[2] << 16)) + bytes[3] * 2 ** 24;
}

/**
 * Whether the notice shows: the latest payout was passed on, and at least
 * `noticeFrom` accounts (this one included) passed theirs to the same
 * address. { others, key } or null; `key` names this payout and receiver,
 * so "All is well" holds until the next one.
 */
export function notice(pass, senders, noticeFrom) {
  if (!pass?.passed || !pass.to || senders < noticeFrom) return null;
  return { others: senders - 1, key: `${pass.to}:${pass.at}` };
}
