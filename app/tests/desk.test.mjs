// SPDX-License-Identifier: AGPL-3.0-only
// The front desk from the app's side (ADR 0056): the packet, its answer, the
// identity service's signed word, and the whole way of a check. The vectors
// are opened by the identity service's own test (services/issuer/tests/desk.rs).
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync, writeFileSync } from "node:fs";
import { askHash, faceHolds, hex, openAnswer, packet, readWord, unhex } from "../native/desk.js";
import { b64 } from "../native/phone.js";
import { atDesk, verifyWithDocument } from "../native/verify.js";
import { decodeIssuerKeys } from "../chain/calls.js";

const FILE = new URL("desk-vectors.json", import.meta.url);
const enc = new TextEncoder();
const curve = { name: "ECDH", namedCurve: "P-256" };

/** The one-time key of the vector: public test values, never used elsewhere. */
async function fixedPair({ d, x, y }) {
  const jwk = { kty: "EC", crv: "P-256", d, x, y, ext: true };
  const { d: _, ...open } = jwk;
  return {
    privateKey: await crypto.subtle.importKey("jwk", jwk, curve, true, ["deriveBits"]),
    publicKey: await crypto.subtle.importKey("jwk", open, curve, true, []),
  };
}

async function sealAnswer(key, session, answer, iv = crypto.getRandomValues(new Uint8Array(12))) {
  const k = await crypto.subtle.importKey("raw", unhex(key), "AES-GCM", false, ["encrypt"]);
  const text = enc.encode(JSON.stringify(answer).padEnd(2048));
  const sealed = new Uint8Array(await crypto.subtle.encrypt({ name: "AES-GCM", iv, additionalData: enc.encode(session) }, k, text));
  return b64(Uint8Array.from([...iv, ...sealed]));
}

if (process.env.CAPITA_WRITE_VECTORS) {
  // sealKey: what `capita-issuer … desk` prints for the seed 44…44.
  const sealKey = process.env.SEAL_KEY ?? JSON.parse(readFileSync(FILE, "utf8")).sealKey;
  const pair = await crypto.subtle.generateKey(curve, true, ["deriveBits"]);
  const { d, x, y } = await crypto.subtle.exportKey("jwk", pair.privateKey);
  const v = {
    note: "public test values", sealKey, once: { d, x, y }, session: "00112233445566778899aabbccddeeff",
    ticket: '{"session":"00112233445566778899aabbccddeeff"}', blind: "33".repeat(32), ask: '{"account":"' + "01".repeat(32) + '"}',
    plain: JSON.stringify({ hello: "Grüße" }),
  };
  const p = await packet(sealKey, v.ticket, JSON.parse(v.plain), pair);
  Object.assign(v, { sealed: p.sealed, answerKey: p.key, askHash: await askHash(v.blind, v.ask) });
  v.answer = await sealAnswer(p.key, v.session, { status: 200, body: { call: "credential.present" } }, new Uint8Array(12).fill(5));
  writeFileSync(FILE, JSON.stringify(v, null, 1) + "\n");
}
const V = JSON.parse(readFileSync(FILE, "utf8"));

test("a packet is sealed as the identity service opens it, its answer opens here", async () => {
  const p = await packet(V.sealKey, V.ticket, JSON.parse(V.plain), await fixedPair(V.once));
  assert.equal(p.sealed, V.sealed);
  assert.equal(p.key, V.answerKey);
  assert.equal(await askHash(V.blind, V.ask), V.askHash);
  assert.deepEqual(await openAnswer(V.answerKey, V.session, V.answer), { status: 200, body: { call: "credential.present" } });
  await assert.rejects(openAnswer(V.answerKey, "ff".repeat(16), V.answer), "an answer to another check does not open");
  const again = await packet(V.sealKey, V.ticket, JSON.parse(V.plain));
  assert.notEqual(again.sealed, V.sealed, "a fresh key each time");
  assert.equal(again.sealed.length, V.sealed.length);
});

// An identity service of the test: its Ed25519 key, and its word.
const service = await crypto.subtle.generateKey({ name: "Ed25519" }, true, ["sign", "verify"]);
const serviceKey = new Uint8Array(await crypto.subtle.exportKey("raw", service.publicKey));
const FACE = { policy: "phone", samePerson: 0.363, blink: true, depthMin: 0.04, tries: 3, models: [] };
async function word(change = {}) {
  const w = {
    audience: "0x07", issuer: 0, checks: ["document"], faceCheck: FACE,
    queue: { key: V.sealKey, until: Math.floor(Date.now() / 1000) + 600 }, ...change,
  };
  const text = JSON.stringify(w);
  const signature = hex(new Uint8Array(await crypto.subtle.sign({ name: "Ed25519" }, service.privateKey, enc.encode(`capita/desk/word/v1\n${text}`))));
  return { ...w, signed: { text, signature } };
}

test("the desk's word counts only with the signature of the service on the ledger", async () => {
  const good = await word();
  assert.equal((await readWord(good, [serviceKey])).queue.key, V.sealKey);
  // a desk that puts a key of its own in front is not believed
  const forged = { ...good, queue: { ...good.queue, key: "04" + "00".repeat(64) } };
  assert.equal((await readWord(forged, [serviceKey])).queue.key, V.sealKey, "only the signed text counts");
  const text = good.signed.text.replace(V.sealKey, "04" + "00".repeat(64));
  assert.equal(await readWord({ ...good, signed: { ...good.signed, text } }, [serviceKey]), null);
  assert.equal(await readWord(good, [new Uint8Array(32).fill(1)]).catch(() => null), null);
  assert.equal(await readWord(good, []), null);
  assert.equal(await readWord({ ...good, signed: undefined }, [serviceKey]), null);
  assert.equal(await readWord(await word({ queue: { key: V.sealKey, until: 1 } }), [serviceKey]), null, "too old");
});

test("the keys of an identity service on the ledger", () => {
  const did = enc.encode("did:key:z6");
  const entry = (status) => Uint8Array.from([did.length << 2, ...did, 2 << 2, 1, ...new Uint8Array(32).fill(8), 0, ...serviceKey, 0, 0, 0, 0, 2, 0, 0, 0, status]);
  assert.deepEqual(decodeIssuerKeys(entry(0)), [serviceKey], "its Ed25519 keys");
  assert.deepEqual(decodeIssuerKeys(entry(1)), [], "suspended: not trusted now");
  assert.deepEqual(decodeIssuerKeys(null), []);
});

test("a weak try is seen on the phone, by the service's own values", () => {
  const good = { fault: 0, likeness: 0.5, depth: 0.1, blinkSeen: true };
  assert.equal(faceHolds(good, FACE), true);
  for (const bad of [{ fault: 1 }, { likeness: 0.3 }, { likeness: null }, { depth: 0.01 }, { depth: null }, { blinkSeen: false }]) {
    assert.equal(faceHolds({ ...good, ...bad }, FACE), false, JSON.stringify(bad));
  }
  assert.equal(faceHolds({ ...good, depth: null }, { ...FACE, depthMin: null }), true);
});

test("a check at the desk: asked first, weak tries stay here, the packet names nobody", async () => {
  const sent = [];
  globalThis.fetch = async (url, init) => {
    const path = new URL(url).pathname, body = JSON.parse(init.body);
    sent.push({ path, body });
    const answer = {
      "/v1/desk/start": { session: V.session, nonce: "bm8=", chipNonce: "bm8=", ticket: { text: "ticket", signature: "00" } },
      "/v1/desk/moves": { steps: ["left", "blink", "up"], signed: { text: "steps", signature: "00" } },
      "/v1/desk/put": { at: 1 },
    }[path];
    return { ok: true, json: async () => answer };
  };
  const account = new Uint8Array(32).fill(0xab);
  const kept = [];
  const way = () => atDesk({ keep: (w) => kept.push(w), service: "https://desk.example", account, rules: FACE, queue: { key: V.sealKey }, before: async () => { sent.push("asked"); return true; } });
  const desk = way();
  await desk.start();
  assert.equal(sent[0], "asked");
  const good = { fault: 0, likeness: 0.5, depth: 0.1, blinkSeen: true, outcome: "AQ==" };
  const chip = { sod: "c29k", dg1: "ZGcx", dg2: "UEhPVE8=", chipAuthenticated: true };
  await desk.moves();
  await assert.rejects(desk.finish(V.session, chip, "aGFzaA==", { ...good, likeness: 0.1 }, {}), (e) => e.retry && !e.didit);
  await desk.moves();
  const { waiting } = await desk.finish(V.session, chip, "aGFzaA==", good, { kind: "android" });
  assert.equal(waiting.session, V.session);
  assert.match(waiting.key, /^[0-9a-f]{64}$/);
  const put = sent.at(-1);
  assert.equal(put.path, "/v1/desk/put");
  assert.deepEqual(Object.keys(put.body).sort(), ["sealed", "steps", "ticket"]);
  assert.ok(!JSON.stringify(sent).includes("ab".repeat(32)), "no account number leaves unsealed");
  assert.deepEqual(kept, [waiting]);
  // three weak tries, then another way is offered
  const weak = way();
  await weak.start();
  for (const last of [false, false, true]) {
    await weak.moves();
    await assert.rejects(weak.finish(V.session, chip, "", { ...good, depth: 0 }, {}), (e) => e.didit === last && e.retry === !last);
  }
  await assert.rejects(weak.moves(), (e) => e.didit);
});

test("a desk that takes no signed word gets nothing", async () => {
  const asked = [];
  globalThis.fetch = async (url) => { asked.push(new URL(url).pathname); return { ok: true, json: async () => await word() }; };
  const no = verifyWithDocument({ service: "https://desk.example", account: new Uint8Array(32), key: {}, say() {}, trusted: async () => { throw new Error("not proven"); } });
  await assert.rejects(no, /not proven/);
  assert.deepEqual(asked, ["/v1/info"]);
});

test("a lost reply loses no check: the key is kept before the packet leaves", async () => {
  const good = { fault: 0, likeness: 0.5, depth: 0.1, blinkSeen: true, outcome: "AQ==" };
  const chip = { sod: "c29k", dg1: "ZGcx", dg2: "UEhPVE8=", chipAuthenticated: true };
  for (const [state, lost] of [["waiting", false], ["done", false], ["gone", true], [null, true]]) {
    const kept = [];
    globalThis.fetch = async (url) => {
      const path = new URL(url).pathname;
      if (path === "/v1/desk/put" || (path === "/v1/desk/answer" && !state)) throw new TypeError("network");
      return { ok: true, json: async () => ({ session: V.session, ticket: { text: "ticket", signature: "00" }, state }) };
    };
    const desk = atDesk({ keep: (w) => kept.push(w), service: "https://desk.example", account: new Uint8Array(32), rules: FACE, queue: { key: V.sealKey }, before: async () => false });
    await desk.start();
    await desk.moves();
    const sent = desk.finish(V.session, chip, "aGFzaA==", good, { kind: "android" });
    if (lost) await assert.rejects(sent, /network/); else assert.equal((await sent).waiting.session, V.session);
    assert.equal(kept[0].session, V.session);
    assert.equal(kept.length, state === "gone" ? 2 : 1, "forgotten only if it surely never arrived");
  }
});
