// SPDX-License-Identifier: AGPL-3.0-only
// What the ledger keeps about helpers, people others stand for and cards
// (pallets `Family` and `Keys`, ADR 0195): where it lies, how it reads, and
// the one call about it. tests/helper.test.mjs reads what the runtime wrote.
import { mapKey } from "../../chain/calls.js";
import { concat, hex } from "../../chain/keys.js";

/** Index of `pallet-capita-family` in the runtime and its call. */
const FAMILY = Object.freeze({ pallet: 29, vouch: 3 });

/** „This person is real and has no document“ – said by the sender. */
export const vouchCall = (who) => concat(Uint8Array.of(FAMILY.pallet, FAMILY.vouch), who);

export const at = Object.freeze({
  /** The name a member goes by in `Family`; none = their own account. */
  family: (account) => mapKey("Family", "FamilyOf", account),
  helper: (name) => mapKey("Family", "Helpers", name),
  words: (who) => mapKey("Family", "Words", who),
  vouched: (who) => mapKey("Family", "Vouched", who),
  /** Something, if this member vouches for nobody any more. */
  barred: (name) => mapKey("Family", "Barred", name),
  cardSpent: (account) => mapKey("Keys", "CardSpent", account),
});

const number = (b, i) => Number(new DataView(b.buffer, b.byteOffset + i, 8).getBigUint64(0, true));

/** `Family::Helpers`: the second the role ends; 0 = no helper. */
export const decodeHelper = (bytes) => (bytes ? number(bytes, 0) : 0);

/** `Family::Words`, `Family::Vouched`: who gave their word: [{ by, at, helper }] (at most 16: one byte of length). */
export function decodeWords(bytes) {
  if (!bytes) return [];
  const words = [];
  for (let i = 1; i < bytes.length; i += 41) words.push({ by: hex(bytes.slice(i, i + 32)), at: number(bytes, i + 32), helper: bytes[i + 40] === 1 });
  if (bytes.length !== 1 + 41 * (bytes[0] >> 2)) throw new RangeError("words: not the bytes this app knows");
  return words;
}

/** `Keys::CardSpent`: the cents a card paid on `day` (days since 1970-01-01). */
export function decodeCardSpent(bytes, day) {
  if (!bytes) return 0;
  return new DataView(bytes.buffer, bytes.byteOffset, 4).getUint32(0, true) >= day ? number(bytes, 4) : 0;
}
