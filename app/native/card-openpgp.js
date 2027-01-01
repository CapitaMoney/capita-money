// SPDX-License-Identifier: AGPL-3.0-only
// A card that runs the program "OpenPGP card" (version 3.4, free
// specification of gnupg.org; free programs for blank cards exist): the key
// for signatures on P-256, the PIN (PW1) asked before each one, three wrong
// PINs in a row lock the card. The admin PIN (PW3) is made up when the card
// is set up and forgotten: nobody can open a locked card or change its key.
//
// Bytes in and bytes out only; card.js brings them to the card.
import { t } from "../core/words.js";

/** The program's name on the card (AID, hexadecimal). */
export const PROGRAM = "d27600012401";
/** What an empty card comes with. */
const ADMIN = "12345678";
/** Written last when a card is set up (DO 5E, "login data"): only then it counts as somebody's. */
export const MARK = "capita/card/v1";

const enc = new TextEncoder();
const join = (...parts) => Uint8Array.from(parts.flatMap((p) => [...p]));
const command = (ins, p1, p2, data, answers = false) =>
  join([0, ins, p1, p2], data ? join([data.length], data) : [], answers ? [0] : []);
/** ECDSA on the curve P-256, for the signature key. */
const P256 = [0x13, 0x2a, 0x86, 0x48, 0xce, 0x3d, 0x03, 0x01, 0x07];
/** The signature key, in the commands about keys. */
const SIGNS = [0xb6, 0];

/** The value of the tag `want` in TLV bytes, looked for also inside of others; null without it. */
export function find(bytes, want) {
  for (let i = 0; i < bytes.length;) {
    let tag = bytes[i++];
    const holds = (tag & 0x20) !== 0;
    if ((tag & 0x1f) === 0x1f) tag = (tag << 8) | bytes[i++];
    let length = bytes[i++];
    if (length > 0x80) { let n = length & 0x7f; for (length = 0; n > 0; n--) length = length * 256 + bytes[i++]; }
    const value = bytes.slice(i, i + length);
    if (!(i + length <= bytes.length)) return null;
    if (tag === want) return value;
    const inside = holds ? find(value, want) : null;
    if (inside) return inside;
    i += length;
  }
  return null;
}

/** The key as the chain writes it: the point, shortened (33 bytes). */
function keyOf(answer) {
  const point = find(answer, 0x86);
  if (point?.length !== 65 || point[0] !== 4) return null;
  return { kind: "card", public: join([2 + (point[64] & 1)], point.slice(1, 33)) };
}

/** `send(bytes)` → { data, sw }; `Fault(code, words, left)` what is thrown. */
export function card(send, Fault) {
  const must = async (...c) => {
    const { data, sw } = await send(command(...c));
    if (sw !== 0x9000) throw new Fault("unread", t("The card could not be read. Hold it still and try again."));
    return data;
  };
  const publicKey = async () => {
    const { data, sw } = await send(command(0x47, 0x81, 0, SIGNS, true));
    return sw === 0x9000 ? keyOf(data) : null;
  };
  const about = () => must(0xca, 0, 0x6e, null, true);

  async function key() {
    const { data, sw } = await send(command(0xca, 0, 0x5e, null, true));
    return sw === 0x9000 && new TextDecoder().decode(data) === MARK ? publicKey() : null;
  }

  async function make(pin) {
    if (await key()) throw new Fault("taken", t("This card belongs to somebody already. Read it, or take a new one."));
    // A card somebody signs their mail with has a fingerprint beside its key: theirs is never overwritten.
    // Three places, for signing, for secret mail and for logging in; a card that does not say is left alone.
    const prints = find(await about(), 0xc5);
    const used = !prints || prints.some((b) => b !== 0);
    const admin = used ? null : await send(command(0x20, 0, 0x83, enc.encode(ADMIN)));
    if (admin?.sw !== 0x9000) throw new Fault("used", t("This card was used for something else. Take a new one."));
    const curve = await send(command(0xda, 0, 0xc1, P256));
    if (curve.sw !== 0x9000) throw new Fault("no-program", t("That is not a card {app} can use."));
    await must(0xda, 0, 0xc4, [0]); // the PIN again for every signature
    const made = keyOf(await must(0x47, 0x80, 0, SIGNS, true));
    if (!made) throw new Fault("no-program", t("That is not a card {app} can use."));
    await must(0x2c, 2, 0x81, enc.encode(pin)); // the PIN, whatever stood there before
    const forgotten = enc.encode(Array.from(crypto.getRandomValues(new Uint8Array(16)), (b) => b.toString(16).padStart(2, "0")).join(""));
    await must(0x24, 0, 0x83, join(enc.encode(ADMIN), forgotten));
    await must(0x20, 0, 0x83, forgotten);
    await must(0xda, 0, 0x5e, enc.encode(MARK));
    return made;
  }

  async function sign(pin, hash) {
    const { sw } = await send(command(0x20, 0, 0x81, enc.encode(pin)));
    if (sw !== 0x9000) {
      // Seven bytes: how long the PINs may be, then the tries left of each.
      const left = find(await about(), 0xc4)?.[4] ?? null;
      if (left === 0) throw new Fault("locked", t("Three wrong PINs: the card is locked for good. With a new card and a new verification the account moves over."), 0);
      throw new Fault("wrong-pin", left === 1 ? t("That is not the PIN. One more try, then the card locks.")
        : left ? t("That is not the PIN. {n} more tries.", { n: left }) : t("That is not the PIN."), left);
    }
    const signature = await must(0x2a, 0x9e, 0x9a, hash, true);
    if (signature.length !== 64) throw new Fault("no-program", t("That is not a card {app} can use."));
    return signature;
  }

  return { key, make, sign };
}
