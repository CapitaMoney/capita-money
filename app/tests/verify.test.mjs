// SPDX-License-Identifier: AGPL-3.0-only
// The request digest the phone signs is the identity service's
// (services/issuer/tests/phone.rs checks the same vector), and the finish
// request carries what the service reads.

import { test } from "node:test";
import assert from "node:assert/strict";
import { requestDigest, b64, unb64 } from "../native/phone.js";
import { answerBefore, documentFinish, documentFinishPhone, documentMoves, DIDIT } from "../native/verify.js";

const enc = new TextEncoder();
const hex = (b) => Array.from(b, (x) => x.toString(16).padStart(2, "0")).join("");

test("the request digest is the identity service's", async () => {
  const nonce = Uint8Array.from({ length: 32 }, (_, i) => i + 1);
  const d = await requestDigest(nonce, "0123456789abcdef0123456789abcdef", {
    sod: enc.encode("sod"), dg1: enc.encode("dg1"), dg2: enc.encode("dg2"),
    dg14: undefined, dg15: enc.encode("dg15"), active: enc.encode("aa"),
    chipAuthenticated: true, frames: [enc.encode("f1"), enc.encode("f2")],
  });
  assert.equal(hex(d), "750324a761902b2b4af429a920946d9a85cd61d5dda2584cbd98968e30f825b0");
});

test("base64 both ways, data addresses too", () => {
  const b = Uint8Array.of(0, 1, 2, 250, 251, 255);
  assert.deepEqual(unb64(b64(b)), b);
  assert.deepEqual(unb64("data:image/jpeg;base64," + b64(b)), b);
});

test("the finish request carries chip proof and phone check", async () => {
  let sent;
  globalThis.fetch = async (url, init) => {
    sent = { url: String(url), body: JSON.parse(init.body) };
    return { ok: true, json: async () => ({ call: "0x00" }) };
  };
  const chip = { sod: "c29k", dg1: "ZGcx", dg2: "ZGcy", dg15: "ZGcxNQ==", active: "YWE=", chipAuthenticated: true };
  const phone = { kind: "android", chain: ["AAA=", "BBB="], signature: "CCC=" };
  await documentFinish("http://127.0.0.1:8787", "s1", chip, ["data:image/jpeg;base64,AA=="], phone);
  assert.equal(sent.url, "http://127.0.0.1:8787/v1/document/finish");
  assert.deepEqual(Object.keys(sent.body).sort(), ["active", "chipAuthenticated", "dg1", "dg15", "dg2", "frames", "phone", "session", "sod"]);
  assert.equal(sent.body.chipAuthenticated, true);
  assert.deepEqual(sent.body.phone, phone);
});

test("on the phone, the finish carries the hashes of the photo and the outcome, no pictures", async () => {
  let sent;
  globalThis.fetch = async (url, init) => {
    sent = { url: String(url), body: JSON.parse(init.body) };
    return { ok: true, json: async () => ({ call: "0x00" }) };
  };
  const chip = { sod: "c29k", dg1: "ZGcx", dg2: "ZGcy", dg14: "ZGcxNA==", chipAuthenticated: false };
  const phone = { kind: "apple", keyId: "a", attestation: "b", assertion: "c" };
  await documentFinishPhone("http://127.0.0.1:8787", "s1", chip, "RElHRVNUUw==", "AQ==", phone);
  assert.deepEqual(Object.keys(sent.body).sort(), ["chipAuthenticated", "dg1", "dg14", "dg2Digests", "outcome", "phone", "session", "sod"]);
  assert.equal(sent.body.dg2, undefined, "the photo stays on the phone");
  assert.equal(sent.body.frames, undefined, "the pictures too");
});

test("with face dedup, the finish on the phone adds the face print of the chip photo, still no photo", async () => {
  let sent;
  globalThis.fetch = async (url, init) => {
    sent = { url: String(url), body: JSON.parse(init.body) };
    return { ok: true, json: async () => ({ call: "0x00" }) };
  };
  const chip = { sod: "c29k", dg1: "ZGcx", dg2: "ZGcy", chipAuthenticated: false };
  const phone = { kind: "apple", keyId: "a", attestation: "b", assertion: "c" };
  await documentFinishPhone("http://127.0.0.1:8787", "s1", chip, "RElHRVNUUw==", "AQ==", phone, "UFJJTlQ=");
  assert.equal(sent.body.print, "UFJJTlQ=");
  assert.equal(sent.body.dg2, undefined, "the photo stays on the phone");
});

test("a refused try says whether it may be tried again or Didit is next", async () => {
  const answer = (status, body) => { globalThis.fetch = async () => ({ ok: false, status, json: async () => body }); };
  answer(422, { error: "face", message: "Not the same person.", retry: true, triesLeft: 1 });
  await assert.rejects(documentMoves("http://s", "s1"), (e) => e.code === "face" && e.retry && !e.didit && e.message === "Not the same person.");
  answer(429, { error: "tries", didit: true });
  await assert.rejects(documentMoves("http://s", "s1"), (e) => e.didit && !e.retry);
  assert.match(DIDIT, /Didit/);
});

test("a namesake question reaches the app with what answers it", async () => {
  let sent;
  globalThis.fetch = async (url, init) => {
    sent = { url: String(url), body: JSON.parse(init.body) };
    return { ok: false, status: 409, json: async () => ({ error: "ask-before", message: "…", question: "q1" }) };
  };
  const e = await documentFinish("http://127.0.0.1:8787", "s1", {}, [], {}).catch((x) => x);
  assert.deepEqual([e.code, e.question], ["ask-before", "q1"]);
  globalThis.fetch = async (url, init) => {
    sent = { url: String(url), body: JSON.parse(init.body) };
    return { ok: true, json: async () => ({ call: "credential.requestMove" }) };
  };
  assert.equal((await answerBefore("http://127.0.0.1:8787", e.question, true)).call, "credential.requestMove");
  assert.deepEqual(sent, { url: "http://127.0.0.1:8787/v1/before", body: { question: "q1", before: true } });
});
