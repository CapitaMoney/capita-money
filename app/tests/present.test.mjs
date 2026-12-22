// SPDX-License-Identifier: AGPL-3.0-only
// After a claim was sent, the app says „verified“ only for what the chain
// did (core/device.js, present): the chain counts an action (the nonce) also
// when it refuses the call inside it.
import { test } from "node:test";
import assert from "node:assert/strict";
import * as C from "../chain/calls.js";
import * as K from "../chain/keys.js";
import * as D from "../core/device.js";

const mine = "11".repeat(32), key = { kind: "hardware", public: "02" + "22".repeat(32), raw: "0202" + "22".repeat(32) };
const claim = { issuer: 0, serial: "0x" + "01".repeat(16), subject: "0x" + mine, subjectRef: "0x" + "33".repeat(32), replaces: null, level: 2,
  residence: null, born: "1990-05-17", attributes: [], issuedAt: 1800000000, expiresAt: 1831536000 };
const answer = (call) => ({ call, from: null, claim, signature: "0x" + "44".repeat(64) });
const text = (bytes) => "0x" + K.hex(bytes);

/** A chain that counts every action and then holds `after` ({ address: value }). */
function chain(after) {
  let nonce = 7;
  const kept = { node: "http://node", service: "http://service/", audience: "0x" + "c0".repeat(32), account: mine, opened: true, key };
  Object.defineProperty(globalThis, "localStorage", { configurable: true, value: { getItem: () => JSON.stringify(kept), setItem() {}, removeItem() {} } });
  // Any signature does: ASN.1 of two small numbers.
  globalThis.Capacitor = { Plugins: { CapitaKey: { sign: async () => ({ signature: btoa(String.fromCharCode(0x30, 6, 2, 1, 1, 2, 1, 1)) }) } } };
  globalThis.fetch = async (url, init) => {
    const { method, params } = JSON.parse(init.body);
    let result = null;
    if (method === "author_submitExtrinsic") { nonce++; result = "0x00"; }
    if (method === "state_getStorage") {
      const at = (address) => text(address) === params[0];
      if (at(C.at.nonce(K.fromHex(mine)))) result = `0x0${nonce}000000`;
      else if (at(C.at.capitaAccount(K.fromHex(mine)))) result = "0x01";
      else if (nonce > 7) result = after[params[0]] ?? null;
    }
    return { ok: true, json: async () => ({ jsonrpc: "2.0", id: 1, result }) };
  };
  D.load();
}
const account = K.fromHex(mine);
/** `Credentials::<T>` with a claim issued at `at`: what decodeCredential reads. */
const held = (at) => { const b = new Uint8Array(4 + 16 + 32 + 32 + 1 + 1 + 1 + 1 + 1 + 8 + 1); b[85] = 2; new DataView(b.buffer).setBigUint64(89, BigInt(at), true); return text(b); };

test("a refused move does not read as verified; one that waits or came at once does", async () => {
  chain({});
  await assert.rejects(D.present(answer("credential.requestMove")), /did not accept/);
  chain({ [text(C.at.moveOf(account))]: "0x" + "55".repeat(32) });
  await D.present(answer("credential.requestMove"));
  chain({ [text(C.at.credential(account))]: held(claim.issuedAt) });
  await D.present(answer("credential.requestMove"));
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
