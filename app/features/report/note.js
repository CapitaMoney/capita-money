// SPDX-License-Identifier: AGPL-3.0-only
// The signed note of a report (task 2.85, 2.16; ADR 0161, 0184): the same
// bytes as `capita_market::report::Report` (crates/capita-market), which
// reads them and checks the signature; tests/report-vectors.json is checked
// on both sides. It accuses somebody, so it is for those who decide only.
import { blake2b } from "../../chain/blake2b.js";
import { concat, fromHex, hex, proofBytes } from "../../chain/keys.js";

const TAG = new TextEncoder().encode("capita/market-report/v2");
const VERSION = 2;
/** The causes, as numbers (report.rs `Cause::byte`). */
export const CAUSES = Object.freeze({ copies: 7, law: 8, child: 200, harm: 203, junk: 9, other: 204 });
const KINDS = Object.freeze({ offer: 1, person: 2, room: 3, message: 4 });
/** The most of a message that goes with its report, in characters. */
export const QUOTE_CHARS = 1000;
/** The most of a room's name that goes with its report. */
const TITLE_CHARS = 100;

const enc = new TextEncoder();
const u16 = (n) => Uint8Array.of(n & 255, n >>> 8);
const u64 = (n) => { const b = new Uint8Array(8); new DataView(b.buffer).setBigUint64(0, BigInt(n), true); return b; };
const short = (bytes) => concat(u16(bytes.length), bytes);
const id = (h) => {
  const b = h ? fromHex(h.replace(/^0x/, "")) : new Uint8Array(32);
  if (b.length !== 32) throw new RangeError("report: not 32 bytes");
  return b;
};
/** No signs that turn the writing round, no control characters but the new line; cut to `most` characters. */
export const clean = (text, most) => [...String(text ?? "").replace(/\r\n?/g, "\n").replace(/[^\P{Cc}\n]|[\u202a-\u202e\u2066-\u2069]/gu, " ").trim()].slice(0, most).join("");

/** What the report is about, as bytes. `s`: { kind, seller, id, seen } | { kind, account, phone } | { kind, room, title } | { kind, phone, account, id, text }. */
function subject(s) {
  const head = Uint8Array.of(KINDS[s.kind]);
  if (s.kind === "offer") return concat(head, id(s.seller), id(s.id), id(s.seen));
  if (s.kind === "person") return concat(head, id(s.account), id(s.phone));
  if (s.kind === "room") return concat(head, id(s.room), short(enc.encode(clean(s.title, TITLE_CHARS))));
  if (s.kind === "message") return concat(head, id(s.phone), id(s.account), id(s.id), short(enc.encode(clean(s.text, QUOTE_CHARS))));
  throw new RangeError("report: what about?");
}

/** Everything that is signed. `by`: the account (hex); `signer`: the key's bytes as the ledger writes it. */
export function body({ about, cause, words, at, by, signer }) {
  if (!Object.hasOwn(CAUSES, cause)) throw new RangeError("report: cause");
  return concat(Uint8Array.of(VERSION), subject(about), Uint8Array.of(CAUSES[cause]), short(enc.encode(words)), u64(at), id(by), short(signer));
}

/** The 32 bytes the account's key signs, for the chain of `audience` (hex). */
export const challenge = (bytes, audience) => blake2b(concat(TAG, id(audience), bytes));

/** The signed note, as hex; `proof` as `D.prove` answers it. */
export const note = (bytes, proof) => hex(concat(bytes, short(proofBytes(proof))));
