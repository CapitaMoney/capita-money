// SPDX-License-Identifier: AGPL-3.0-only
// The two PINs of a voter (owner H2, verification.md §9.7 H2a and H2b, ADR
// 0054). Under the voting PIN a ballot counts, under the safe PIN it leaves
// the vote as it was. Which is which stands nowhere in the open: eight slots
// of equal size, each sealed with a key made from a PIN; two hold a PIN's
// meaning, the others are random bytes. Opening tries all of them.
//
// Whoever forces a voter may also ask for new PINs. So a change opened with
// the safe PIN looks like any other, but both new PINs are safe ones and the
// voting PIN stays the one it was.

export const SLOTS = 8;
const ROUNDS = 300_000; // of PBKDF2: a fraction of a second on a phone

const hex = (b) => Array.from(b, (x) => x.toString(16).padStart(2, "0")).join("");
const unhex = (t) => Uint8Array.from(t.match(/../g) ?? [], (h) => parseInt(h, 16));
const random = (n) => crypto.getRandomValues(new Uint8Array(n));
/** A random slot that is none of `taken`. */
function slotBut(...taken) {
  for (;;) {
    const n = random(1)[0] % SLOTS; // 256 is a multiple of 8: no slot is likelier
    if (!taken.includes(n)) return n;
  }
}

async function keyOf(pin, salt) {
  const raw = await crypto.subtle.importKey("raw", new TextEncoder().encode(pin), "PBKDF2", false, ["deriveKey"]);
  return crypto.subtle.deriveKey({ name: "PBKDF2", hash: "SHA-256", salt: unhex(salt), iterations: ROUNDS }, raw, { name: "AES-GCM", length: 256 }, false, ["encrypt", "decrypt"]);
}
/** A slot: whether the PIN counts, where the voting PIN's slot is, where the other's. */
async function seal(pin, salt, counts, voting, safe) {
  const iv = random(12);
  const sealed = await crypto.subtle.encrypt({ name: "AES-GCM", iv }, await keyOf(pin, salt), Uint8Array.of(counts ? 1 : 0, voting, safe));
  return hex(iv) + hex(new Uint8Array(sealed));
}
const decoy = () => hex(random(12 + 3 + 16));

/** What `pin` opens: { counts, voting, safe }, or null for a PIN that is neither. */
export async function openPin(state, pin) {
  const key = await keyOf(pin, state.salt);
  const all = await Promise.all(state.slots.map(async (text) => {
    const bytes = unhex(text);
    try {
      const [counts, voting, safe] = new Uint8Array(await crypto.subtle.decrypt({ name: "AES-GCM", iv: bytes.slice(0, 12) }, key, bytes.slice(12)));
      return { counts: counts === 1, voting, safe };
    } catch { return null; }
  }));
  return all.find((x) => x) ?? null;
}

/**
 * New PINs. `now`: the state and what one of its PINs opened, or null for
 * the first PINs (and after a passport check, when both are forgotten).
 * Answers the new state, or "same" (the two are one) or "used" (one of them
 * is a PIN of now: whichever PIN opened the change, the answer is the same).
 */
export async function newPins(now, voting, safe) {
  if (voting === safe) return "same";
  if (!now) {
    const salt = hex(random(16));
    const v = slotBut(), s = slotBut(v);
    const slots = Array.from({ length: SLOTS }, decoy);
    slots[v] = await seal(voting, salt, true, v, s);
    slots[s] = await seal(safe, salt, false, v, s);
    return { salt, slots };
  }
  const { state, opened } = now;
  const used = [await openPin(state, voting), await openPin(state, safe)];
  if (used.some((x) => x)) return "used";
  const { salt } = state;
  const v = opened.voting;
  const slots = Array.from({ length: SLOTS }, decoy);
  if (opened.counts) {
    const s = slotBut(v);
    slots[v] = await seal(voting, salt, true, v, s);
    slots[s] = await seal(safe, salt, false, v, s);
    // One slot stays as it was here too: a copy from before shows nothing.
    const left = slotBut(v, s, opened.safe);
    slots[left] = state.slots[left];
  } else {
    const a = slotBut(v), b = slotBut(v, a);
    slots[v] = state.slots[v];
    slots[a] = await seal(voting, salt, false, v, b);
    slots[b] = await seal(safe, salt, false, v, a);
  }
  return { salt, slots };
}

/** The wrong PINs in a row, { n, until }, after one more at `now` (seconds). */
export function oneMoreWrong(wrong, now, { pinTries, pinWait }) {
  const n = (wrong?.until && now >= wrong.until ? 0 : wrong?.n ?? 0) + 1;
  return n >= pinTries ? { n, until: now + pinWait } : { n };
}
/** Until when the app takes no PIN, or null. */
export const waitsUntil = (wrong, now) => (wrong?.until && now < wrong.until ? wrong.until : null);
