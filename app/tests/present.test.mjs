// SPDX-License-Identifier: AGPL-3.0-only
// After a claim was sent, the app says „verified“ only for what the chain
// did (core/device.js, present): the chain counts an action (the nonce) also
// when it refuses the call inside it.
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import * as C from "../chain/calls.js";
import * as K from "../chain/keys.js";
import * as D from "../core/device.js";

const mine = "11".repeat(32), key = { kind: "hardware", public: "02" + "22".repeat(32), raw: "0202" + "22".repeat(32) };
const claim = { issuer: 0, serial: "0x" + "01".repeat(16), subject: "0x" + mine, subjectRef: "0x" + "33".repeat(32), replaces: null, level: 2,
  residence: null, born: "1990-05-17", attributes: [], issuedAt: 1800000000, expiresAt: 1831536000 };
const answer = (call) => ({ call, from: null, claim, signature: "0x" + "44".repeat(64) });
const text = (bytes) => "0x" + K.hex(bytes);
// The entry of the service and the number of a person, as the runtime wrote them.
const V = JSON.parse(readFileSync(new URL("./card-vectors.json", import.meta.url)));
const service = { [text(C.at.issuer(0))]: V.service.value };
const personAt = (ref) => text(C.at.personAccount(C.personOf(V.service.realm, K.fromHex(ref))));

let sent = null; // the last transaction
/** A chain that counts every action and then holds `after` ({ address: value }); `before`: what it held all the time. */
function chain(after, before = {}) {
  let nonce = 7;
  sent = null;
  const kept = { node: "http://node", service: "http://service/", audience: "0x" + "c0".repeat(32), account: mine, opened: true, key };
  Object.defineProperty(globalThis, "localStorage", { configurable: true, value: { getItem: () => JSON.stringify(kept), setItem() {}, removeItem() {} } });
  // Any signature does: ASN.1 of two small numbers.
  globalThis.Capacitor = { Plugins: { CapitaKey: { sign: async () => ({ signature: btoa(String.fromCharCode(0x30, 6, 2, 1, 1, 2, 1, 1)) }) } } };
  globalThis.fetch = async (url, init) => {
    const { method, params } = JSON.parse(init.body);
    let result = null;
    if (method === "author_submitExtrinsic") { nonce++; sent = params[0]; result = "0x00"; }
    if (method === "state_getStorage") {
      const at = (address) => text(address) === params[0];
      if (at(C.at.nonce(K.fromHex(mine)))) result = `0x0${nonce}000000`;
      else if (at(C.at.capitaAccount(K.fromHex(mine)))) result = "0x01";
      else result = { ...service, ...before }[params[0]] ?? (nonce > 7 ? after[params[0]] ?? null : null);
    }
    return { ok: true, json: async () => ({ jsonrpc: "2.0", id: 1, result }) };
  };
  D.load();
}
const account = K.fromHex(mine);
/** `Credentials::<T>` with a claim issued at `at`: what decodeCredential reads. */
const held = (at) => { const b = new Uint8Array(4 + 16 + 32 + 32 + 1 + 1 + 1 + 1 + 1 + 8 + 1); b[85] = 2; new DataView(b.buffer).setBigUint64(89, BigInt(at), true); return text(b); };

test("a refused move does not read as verified; one that waits or came at once does", async () => {
  const theirs = { [personAt("33".repeat(32))]: "0x" + "55".repeat(32) };
  chain({}, theirs);
  await assert.rejects(D.present(answer("credential.requestMove")), /did not accept/);
  chain({ [text(C.at.moveOf(account))]: "0x" + "55".repeat(32) }, theirs);
  await D.present(answer("credential.requestMove"));
  chain({ [text(C.at.credential(account))]: held(claim.issuedAt) }, theirs);
  await D.present(answer("credential.requestMove"));
});

test("a person has the number the runtime gives them", () => {
  const entry = C.decodeIssuer(K.fromHex(V.service.value.replace(/^0x/, "")));
  assert.deepEqual([entry.realm, entry.active, entry.keys.length], [V.service.realm, true, 1]);
  assert.equal(personAt(V.person.subjectRef.replace(/^0x/, "")).replace(/^0x/, ""), V.person.key.replace(/^0x/, ""));
});

test("the ledger says whether an account moves here or a claim is presented, whatever the service believed", async () => {
  const of = (n) => K.fromHex(n.repeat(32)), at = (n) => personAt(n.repeat(32)), taken = { [text(C.at.credential(account))]: held(claim.issuedAt) };
  const call = (name) => K.hex(C.claimCall({ ...answer(name), claim: { ...claim, replaces: "0x" + "66".repeat(32) } }));
  const [present, move] = [call("credential.present"), call("credential.requestMove")];
  for (const [kept, right] of [
    [{}, present], // nobody holds the person: an earlier claim never arrived
    [{ [at("33")]: "0x" + "55".repeat(32) }, move],
    [{ [at("66")]: "0x" + "55".repeat(32) }, move], // known by the key of before
    [{ [at("33")]: "0x" + mine }, present],
    [{ [at("33")]: "0x" + "55".repeat(32), [text(C.at.movedTo(of("55")))]: "0x" + mine }, present], // it is here already
    [{ [at("33")]: "0x" + "55".repeat(32), [text(C.at.movedTo(of("55")))]: "0x" + "77".repeat(32) }, move],
  ]) for (const believed of ["credential.present", "credential.requestMove"]) {
    chain(taken, kept);
    await D.present({ ...answer(believed), claim: { ...claim, replaces: "0x" + "66".repeat(32) } });
    assert.ok(sent.includes(right), `${believed} with ${JSON.stringify(kept)}`);
  }
});

test("a claim counts when the chain holds this very claim for the account", async () => {
  chain({ [text(C.at.credential(account))]: held(claim.issuedAt) });
  await D.present(answer("credential.present"));
  chain({ [text(C.at.credential(account))]: held(claim.issuedAt - 1) });
  await assert.rejects(D.present(answer("credential.present")), /did not accept/);
  // Somebody's move that waits says nothing about a claim of one's own.
  chain({ [text(C.at.moveOf(account))]: "0x" + "55".repeat(32) });
  await assert.rejects(D.present(answer("credential.present")), /did not accept/);
});
