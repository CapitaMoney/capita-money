// SPDX-License-Identifier: AGPL-3.0-only
// The check of a signature for browsers without Ed25519 (chain/ed25519.js)
// must say what the built-in one says.
import test from "node:test";
import assert from "node:assert/strict";
import { oneTime, reckon, reckonKey, verify } from "../chain/ed25519.js";

const un = (h) => Uint8Array.from(h.match(/../g) ?? [], (x) => parseInt(x, 16));
const L = 2n ** 252n + 27742317777372353535851937790883648493n, P = 2n ** 255n - 19n;
const bytes = (n) => Uint8Array.from({ length: 32 }, (_, i) => Number((n >> BigInt(8 * i)) & 255n));
const number = (b) => b.reduceRight((n, x) => (n << 8n) | BigInt(x), 0n);

test("the examples of RFC 8032 hold", async () => {
  for (const [key, message, signature] of [
    ["d75a980182b10ab7d54bfed3c964073a0ee172f3daa62325af021a68f707511a", "",
      "e5564300c360ac729086e2cc806e828a84877f1eb8e5d974d873e065224901555fb8821590a33bacc61e39701cf9b46bd25bf5f0595bbe24655141438e7a100b"],
    ["3d4017c3e843895a92b70aa74d1b7ebc9c982ccf2ec4968cc0cd55f12af4660c", "72",
      "92a009a9f0d4cab8720e820b5f642540a2b27b5416503f8fb3762223ebdb69da085ac1e43e15996e458f3613d0f11d8c387b2eaeb4302aeeb00d291612bb0c00"],
  ]) assert.equal(await reckon(un(key), un(signature), un(message)), true);
});

test("it says what the built-in check says", async () => {
  for (let i = 0; i < 25; i++) {
    const pair = await crypto.subtle.generateKey({ name: "Ed25519" }, true, ["sign", "verify"]);
    const key = new Uint8Array(await crypto.subtle.exportKey("raw", pair.publicKey));
    const message = crypto.getRandomValues(new Uint8Array(i * 7));
    const good = new Uint8Array(await crypto.subtle.sign({ name: "Ed25519" }, pair.privateKey, message));
    assert.equal(await reckon(key, good, message), true);
    const bit = (b) => { const o = b.slice(); o[(i * 5) % o.length] ^= 1 << (i % 8); return o; };
    for (const [k, s, m] of [[key, bit(good), message], [bit(key), good, message], [key, good, Uint8Array.of(...message, 0)]]) {
      const known = await crypto.subtle.importKey("raw", k, { name: "Ed25519" }, false, ["verify"])
        .then((q) => crypto.subtle.verify({ name: "Ed25519" }, q, s, m)).catch(() => false);
      assert.equal(known, false);
      assert.equal(await reckon(k, s, m), false);
    }
    // The same signature written another way is none.
    const twin = good.slice();
    twin.set(bytes(number(good.slice(32)) + L), 32);
    assert.equal(await reckon(key, twin, message), false);
  }
});

test("numbers that are no point, and wrong lengths, are no key", async () => {
  const s = new Uint8Array(64), m = new Uint8Array(3);
  for (const key of [bytes(P), bytes(P + 1n), bytes(2n), bytes(1n | (1n << 255n)), new Uint8Array(31)]) assert.equal(await reckon(key, s, m), false);
  assert.equal(await reckon(bytes(9n), new Uint8Array(63), m), false);
});

test("a key of small order fits no signature", async () => {
  // Under y = 1 (the zero point) R = 0, S = 0 would hold for every message.
  const zero = bytes(1n), forged = new Uint8Array(64);
  forged[0] = 1;
  for (const key of [zero, bytes(P - 1n), bytes(0n), bytes(1n << 255n)]) {
    for (let i = 0; i < 20; i++) assert.equal(await reckon(key, forged, Uint8Array.of(i)), false);
  }
});

test("a browser that does not know Ed25519 takes the other way", async (t) => {
  const key = un("3d4017c3e843895a92b70aa74d1b7ebc9c982ccf2ec4968cc0cd55f12af4660c");
  const signature = un("92a009a9f0d4cab8720e820b5f642540a2b27b5416503f8fb3762223ebdb69da085ac1e43e15996e458f3613d0f11d8c387b2eaeb4302aeeb00d291612bb0c00");
  t.mock.method(crypto.subtle, "importKey", async () => { throw new DOMException("Unrecognized name.", "NotSupportedError"); });
  assert.equal(await verify(key, signature, Uint8Array.of(0x72)), true);
  assert.equal(await verify(key, signature, Uint8Array.of(0x73)), false);
});

test("reserved kudos: the key and the signatures are those of RFC 8032", async () => {
  for (const [seed, key, message, signature] of [
    ["9d61b19deffd5a60ba844af492ec2cc44449c5697b326919703bac031cae7f60", "d75a980182b10ab7d54bfed3c964073a0ee172f3daa62325af021a68f707511a", "",
      "e5564300c360ac729086e2cc806e828a84877f1eb8e5d974d873e065224901555fb8821590a33bacc61e39701cf9b46bd25bf5f0595bbe24655141438e7a100b"],
    ["4ccd089b28ff96da9db6c346ec114e0f5b8a319f35aba624da8cf6ed4fb8a6fb", "3d4017c3e843895a92b70aa74d1b7ebc9c982ccf2ec4968cc0cd55f12af4660c", "72",
      "92a009a9f0d4cab8720e820b5f642540a2b27b5416503f8fb3762223ebdb69da085ac1e43e15996e458f3613d0f11d8c387b2eaeb4302aeeb00d291612bb0c00"],
  ]) {
    const one = await reckonKey(un(seed));
    assert.deepEqual(one.key, un(key));
    assert.deepEqual(await one.sign(un(message)), un(signature));
  }
});

test("reserved kudos: reckoned or built in, the same key and the same signature", async () => {
  for (let i = 0; i < 12; i++) {
    const seed = crypto.getRandomValues(new Uint8Array(32)), message = crypto.getRandomValues(new Uint8Array(i * 11));
    const [own, built] = [await reckonKey(seed), await oneTime(seed)];
    assert.deepEqual(own.key, built.key);
    assert.deepEqual(await own.sign(message), await built.sign(message));
    assert.deepEqual(await own.sign(message), await own.sign(message));
  }
  await assert.rejects(oneTime(new Uint8Array(31)), /32 bytes/);
});

test("reserved kudos on a phone that does not know Ed25519", async (t) => {
  const seed = un("4ccd089b28ff96da9db6c346ec114e0f5b8a319f35aba624da8cf6ed4fb8a6fb");
  t.mock.method(crypto.subtle, "importKey", async () => { throw new DOMException("Unrecognized name.", "NotSupportedError"); });
  const one = await oneTime(seed);
  assert.deepEqual(one.key, un("3d4017c3e843895a92b70aa74d1b7ebc9c982ccf2ec4968cc0cd55f12af4660c"));
  assert.equal(await verify(one.key, await one.sign(Uint8Array.of(1, 2)), Uint8Array.of(1, 2)), true);
});
