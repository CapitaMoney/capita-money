// SPDX-License-Identifier: AGPL-3.0-only
// The card of a person without a phone (ADR 0195, native/card.js and
// card-openpgp.js), against a card made of software (soft-card.mjs).
import { test } from "node:test";
import assert from "node:assert/strict";
import { CardFault, cardReader, weakPin, withCard } from "../native/card.js";
import { MARK, find } from "../native/card-openpgp.js";
import { softCard, softReader } from "./soft-card.mjs";
import { hex } from "../chain/keys.js";

const lay = (card, status) => { globalThis.Capacitor = { Plugins: { CapitaCard: softReader(async () => card, status) } }; };
const on = (card, use) => { lay(card); return withCard("openpgp", use); };
const sha256 = async (b) => new Uint8Array(await crypto.subtle.digest("SHA-256", b));
const PIN = "271828";

/** The point of a shortened key, for the browser's own arithmetic. */
async function verifies(key, challenge, signature, card) {
  card.state.brief = false;
  const answer = card.send(Uint8Array.of(0, 0x47, 0x81, 0, 2, 0xb6, 0, 0));
  const point = find(answer.slice(0, -2), 0x86);
  assert.equal(hex(key.public.slice(1)), hex(point.slice(1, 33)));
  const k = await crypto.subtle.importKey("raw", point, { name: "ECDSA", namedCurve: "P-256" }, false, ["verify"]);
  return crypto.subtle.verify({ name: "ECDSA", hash: "SHA-256" }, k, signature, challenge);
}

test("a new card: its own key, the PIN of the person, and nobody knows the admin PIN", async () => {
  const card = softCard();
  assert.equal(await on(card, (c) => c.key()), null);
  const key = await on(card, (c) => c.make(PIN));
  assert.equal(key.kind, "card");
  assert.equal(key.public.length, 33);
  assert.deepEqual(await on(card, (c) => c.key()), key);
  const { state } = card;
  assert.equal(state.pins.user, PIN);
  assert.match(state.pins.admin, /^[0-9a-f]{32}$/);
  assert.equal(new TextDecoder().decode(state.login), MARK);
  assert.equal(state.once, true, "the PIN is asked for every signature");
  await assert.rejects(on(card, (c) => c.make("314159")), { code: "taken" });
  assert.equal(state.pins.user, PIN);
});

test("the card signs 32 bytes with the PIN, once", async () => {
  for (const brief of [false, true]) {
    const card = softCard({ brief }), challenge = crypto.getRandomValues(new Uint8Array(32));
    const key = await on(card, (c) => c.make(PIN));
    const hash = await sha256(challenge);
    const signature = await on(card, (c) => c.sign(PIN, hash));
    assert.equal(await verifies(key, challenge, signature, card), true);
    // The same touch does not sign again without the PIN.
    assert.equal(hex(card.send(Uint8Array.of(0, 0x2a, 0x9e, 0x9a, 32, ...hash, 0))), "6982");
  }
});

test("wrong PINs are counted, the third locks the card; the right one in between starts anew", async () => {
  const card = softCard(), hash = new Uint8Array(32);
  await on(card, (c) => c.make(PIN));
  const wrong = (left, words) => assert.rejects(on(card, (c) => c.sign("000000", hash)), (e) => e instanceof CardFault && e.code === (left ? "wrong-pin" : "locked") && e.left === left && words.test(e.message));
  await wrong(2, /2 more tries/);
  await wrong(1, /One more try/);
  await on(card, (c) => c.sign(PIN, hash));
  await wrong(2, /2 more tries/);
  await wrong(1, /One more try/);
  await wrong(0, /locked for good/);
  await assert.rejects(on(card, (c) => c.sign(PIN, hash)), { code: "locked" });
});

test("a card taken away while it is set up can be laid down again, whenever that was", async () => {
  const whole = softCard();
  await on(whole, (c) => c.make(PIN));
  const steps = whole.state.seen.length;
  // `late`: the card did what it was told, and only the answer got lost.
  for (const late of [false, true]) for (let n = 1; n < steps; n++) {
    const card = softCard({ tear: n, late }), when = `torn ${late ? "in" : "before"} command ${n + 1} of ${steps}`;
    await assert.rejects(on(card, (c) => c.make("111222")), { code: "unread" }, when);
    card.state.tear = Infinity;
    const key = await on(card, (c) => c.key());
    if (key) {
      // The very last answer: all was done, and the card goes on with its PIN.
      assert.ok(late && n === steps - 1, when);
      assert.ok(await on(card, (c) => c.sign("111222", new Uint8Array(32))));
    } else if (/^[0-9a-f]{32}$/.test(card.state.pins.admin)) {
      // Between the new admin PIN and the mark the card is lost: then it says so, and never counts as somebody's.
      await assert.rejects(on(card, (c) => c.make(PIN)), { code: "used" });
      assert.ok(n >= steps - (late ? 3 : 2), `only once it has its new admin PIN, not ${when}`);
    } else {
      await on(card, (c) => c.make(PIN));
      assert.equal(card.state.pins.user, PIN);
      assert.ok(await on(card, (c) => c.key()));
    }
  }
});

test("a card somebody signs their mail with is never overwritten", async () => {
  // Each of the three places for a key: to sign, to read mail, to log in.
  for (const place of [0, 20, 40]) {
    const print = new Uint8Array(60); print[place + 3] = 7;
    const card = softCard({ print });
    card.state.secret = 5n;
    await assert.rejects(on(card, (c) => c.make(PIN)), { code: "used" }, `${place}`);
    assert.equal(card.state.secret, 5n);
    assert.ok(card.state.seen.every((apdu) => !apdu.startsWith("0020")), "no PIN was tried");
  }
  // Nor one whose admin PIN somebody changed.
  const other = softCard();
  other.state.pins.admin = "87654321";
  await assert.rejects(on(other, (c) => c.make(PIN)), { code: "used" });
});

test("what the reader says, in words", async () => {
  delete globalThis.Capacitor;
  assert.equal(await cardReader(), "no");
  await assert.rejects(withCard("openpgp", () => {}), { code: "no-reader" });
  lay(null, { nfc: false, enabled: false });
  assert.equal(await cardReader(), "no");
  lay(null, { nfc: true, enabled: false });
  assert.equal(await cardReader(), "off");
  lay(softCard());
  assert.equal(await cardReader(), "yes");
  lay(null);
  await assert.rejects(withCard("openpgp", () => {}), { name: "AbortError" });
  lay("no-program");
  await assert.rejects(withCard("openpgp", () => {}), { code: "no-program" });
  lay("lost");
  await assert.rejects(withCard("openpgp", () => {}), { code: "unread" });
});

test("PINs a finder tries first are refused", () => {
  for (const pin of ["000000", "777777", "123456", "654321", "890123"]) assert.equal(weakPin(pin), true, pin);
  for (const pin of [PIN, "112233", "121212", "135790"]) assert.equal(weakPin(pin), false, pin);
});

test("TLV: long lengths, tags of two bytes, cut-off bytes", () => {
  const bytes = (t) => Uint8Array.from(t.match(/../g), (x) => parseInt(x, 16));
  assert.equal(hex(find(bytes("6e0773055f520101c4"), 0x5f52)), "01");
  assert.equal(hex(find(bytes("7f4981038601aa"), 0x86)), "aa");
  assert.equal(find(bytes("7f4981058601aa"), 0x86), null);
  assert.equal(find(bytes("c40107"), 0x86), null);
  assert.equal(find(new Uint8Array(0), 0x86), null);
});
