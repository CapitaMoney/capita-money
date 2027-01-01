// SPDX-License-Identifier: AGPL-3.0-only
// The card of a person without a phone (ADR 0195), as far as the app sees
// it: a phone of somebody else reads it, the card signs. The key is made on
// the card and never leaves it; the person types a PIN of their own choice,
// which goes to the card and is kept nowhere.
//
// Which program runs on the card is the rule `card.kind`; each has its own
// file here (card-openpgp.js) and the same three things to offer:
//   key()            its key { kind: "card", public }, or null: not set up yet
//   make(pin)        a fresh card: a new key, the person's PIN. Answers the key
//   sign(pin, hash)  the signature (r ‖ s) over 32 bytes, once per PIN
// The plugin CapitaCard only carries bytes to the card and back.
import { t } from "../core/words.js";

/** Loaded with the first card: a phone on a weak network opens the app sooner. */
const KINDS = Object.freeze({ openpgp: () => import("./card-openpgp.js") });
const plugin = () => globalThis.Capacitor?.Plugins?.CapitaCard;
const hex = (b) => Array.from(b, (x) => x.toString(16).padStart(2, "0")).join("");
const bytes = (text) => Uint8Array.from(text.match(/../g) ?? [], (x) => parseInt(x, 16));

/** What went wrong with the card: `code` for the screen, `left` the tries of the PIN. */
export class CardFault extends Error {
  constructor(code, words, left = null) { super(words); this.code = code; this.left = left; }
}

/** Whether this device can read cards: "yes", "off" (NFC switched off) or "no". */
export async function cardReader() {
  const p = plugin();
  if (!p) return "no";
  const s = await p.status();
  return !s.nfc ? "no" : s.enabled ? "yes" : "off";
}

/** Whether a PIN is the first thing a finder would try: one digit over and over, or digits in a row. */
export function weakPin(pin) {
  const step = (by) => [...pin].every((d, i) => i === 0 || Number(d) === (Number(pin[i - 1]) + by + 10) % 10);
  return step(0) || step(1) || step(-1);
}

/** What the phone says of a card it has lost or cannot use, in words. */
function fault(e) {
  if (e?.code === "cancelled") return new DOMException("stopped", "AbortError");
  if (e?.code === "no-program") return new CardFault("no-program", t("That is not a card {app} can use."));
  if (e?.code === "nfc-off") return new CardFault("nfc-off", t("Switch on NFC in the phone's settings first."));
  return new CardFault("unread", t("The card could not be read. Hold it still and try again."));
}
const ask = (said) => said.catch((e) => { throw fault(e); });

/** One command; what the card keeps back or wants shorter is asked for again. Answers { data, sw }. */
const talk = (p) => async (command) => {
  let data = new Uint8Array(0);
  for (let apdu = command, n = 0; n < 32; n++) {
    const answer = bytes((await ask(p.send({ apdu: hex(apdu) }))).answer);
    if (answer.length < 2) break;
    const [sw1, sw2] = answer.slice(-2);
    data = Uint8Array.of(...data, ...answer.slice(0, -2));
    if (sw1 === 0x61) apdu = Uint8Array.of(0, 0xc0, 0, 0, sw2);
    else if (sw1 === 0x6c) apdu = Uint8Array.of(...command.slice(0, -1), sw2);
    else return { data, sw: (sw1 << 8) | sw2 };
  }
  throw fault(null);
};

/**
 * Waits for a card at the back of the phone, does `use(card)` while it lies
 * there, and lets it go. A card taken away too early: `code` "unread". Once
 * `stop` is aborted nothing begins any more, and what the card signed by then
 * is thrown away.
 */
export async function withCard(kind, use, stop) {
  const halt = () => { if (stop?.aborted) throw new DOMException("stopped", "AbortError"); };
  const p = plugin();
  if (!p) throw new CardFault("no-reader", t("This device cannot read cards."));
  const program = await KINDS[kind]();
  const words = {
    hold: t("Hold the card to the phone and keep it there."),
    done: t("You can take the card away."),
  };
  halt();
  let ok = false;
  try {
    await ask(p.open({ program: program.PROGRAM, ...words }));
    halt();
    const answer = await use(program.card(talk(p), CardFault));
    halt();
    ok = true;
    return answer;
  } finally {
    await p.close({ ok }).catch(() => { /* it is gone already */ });
  }
}

/** Stops waiting for a card. */
export const cancelCard = async () => { await plugin()?.cancel(); };
