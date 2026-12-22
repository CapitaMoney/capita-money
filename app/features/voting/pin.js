// SPDX-License-Identifier: AGPL-3.0-only
// The two PINs of a voter (owner H2, verification.md §9.7 H2a and H2b, ADR
// 0054). Under the voting PIN a ballot counts, under the safe PIN it leaves
// the vote as it was. Which is which stands nowhere in the open: two slots of
// equal size in random order, each sealed with a key made from its PIN, and
// inside whether that PIN counts. Opening tries both.
//
// Whoever forces a voter may also ask for new PINs, and try the old ones
// afterwards. So every change does the same: the old PINs open nothing any
// more, two new ones do. Only after a change opened with the safe PIN
// neither of them counts – until new PINs are chosen after a passport check.

const ROUNDS = 300_000; // of PBKDF2: a fraction of a second on a phone

const hex = (b) => Array.from(b, (x) => x.toString(16).padStart(2, "0")).join("");
const unhex = (t) => Uint8Array.from(t.match(/../g) ?? [], (h) => parseInt(h, 16));
const random = (n) => crypto.getRandomValues(new Uint8Array(n));

async function keyOf(pin, salt) {
  const raw = await crypto.subtle.importKey("raw", new TextEncoder().encode(pin), "PBKDF2", false, ["deriveKey"]);
  return crypto.subtle.deriveKey({ name: "PBKDF2", hash: "SHA-256", salt: unhex(salt), iterations: ROUNDS }, raw, { name: "AES-GCM", length: 256 }, false, ["encrypt", "decrypt"]);
}
async function seal(pin, salt, counts) {
  const iv = random(12);
  const sealed = await crypto.subtle.encrypt({ name: "AES-GCM", iv }, await keyOf(pin, salt), Uint8Array.of(counts ? 1 : 0));
  return hex(iv) + hex(new Uint8Array(sealed));
}

/** What `pin` opens: { counts }, or null for a PIN that is neither. */
export async function openPin(state, pin) {
  const key = await keyOf(pin, state.salt);
  const all = await Promise.all(state.slots.map(async (text) => {
    const bytes = unhex(text);
    try {
      const [counts] = new Uint8Array(await crypto.subtle.decrypt({ name: "AES-GCM", iv: bytes.slice(0, 12) }, key, bytes.slice(12)));
      return { counts: counts === 1 };
    } catch { return null; }
  }));
  return all.find((x) => x) ?? null;
}

/**
 * New PINs. `opened`: what one of the PINs before opened, or null for the
 * first PINs and after a passport check. The two must differ.
 */
export async function newPins(opened, voting, safe) {
  if (voting === safe) throw new Error("two PINs, not one");
  const salt = hex(random(16));
  const slots = [await seal(voting, salt, opened?.counts ?? true), await seal(safe, salt, false)];
  if (random(1)[0] & 1) slots.reverse();
  return { salt, slots };
}

// Wrong PINs count for `pinWait` seconds each. A right one takes none of
// them back: whoever knows one PIN could else try for the other for ever.
const recent = (wrong, now, { pinWait }) => (wrong ?? []).filter((at) => at <= now && at > now - pinWait);
/** The times of wrong PINs, after one more at `now` (seconds). */
export const oneMoreWrong = (wrong, now, rules) => [...recent(wrong, now, rules), now];
/** Until when the app takes no PIN, or null. */
export function waitsUntil(wrong, now, rules) {
  const times = recent(wrong, now, rules);
  return times.length >= rules.pinTries ? times.at(-rules.pinTries) + rules.pinWait : null;
}

/**
 * One try: what `pin` opens ({ opened }), until when no PIN is taken
 * ({ until }), or that it is neither ({}). `kept` reads and writes the
 * device's "pins" and "wrong". The try counts as a wrong one before it is
 * looked at and is taken back if it opens: tries typed faster than a PIN is
 * checked, or an app closed in the middle, count like any other.
 */
export async function tryPin(kept, pin, now, rules) {
  const until = () => waitsUntil(kept.get("wrong"), now(), rules);
  if (until()) return { until: until() };
  const at = now();
  kept.set("wrong", oneMoreWrong(kept.get("wrong"), at, rules));
  const opened = await openPin(kept.get("pins"), pin);
  if (!opened) return until() ? { until: until() } : {};
  const wrong = kept.get("wrong") ?? [];
  const mine = wrong.indexOf(at);
  kept.set("wrong", wrong.filter((_, i) => i !== mine));
  return { opened };
}
