// SPDX-License-Identifier: AGPL-3.0-only
// Adds the vectors of a card with a PIN to the shared key vectors (ADR 0195):
//   node app/tests/make-card-vectors.mjs
// Reads crates/capita-keys/tests/vectors.json, writes its "card" part anew
// and keeps every other part. Run once; the key is random. The carrier is the
// phone of the "hardware" part.

import { readFileSync, writeFileSync } from "node:fs";
import { webcrypto as crypto } from "node:crypto";
import * as K from "../chain/keys.js";

const file = new URL("../../crates/capita-keys/tests/vectors.json", import.meta.url);
const V = JSON.parse(readFileSync(file, "utf8"));
const pair = await crypto.subtle.generateKey({ name: "ECDSA", namedCurve: "P-256" }, true, ["sign", "verify"]);
const key = { kind: "card", public: K.compressP256(new Uint8Array(await crypto.subtle.exportKey("raw", pair.publicKey))) };
const account = K.accountOf(key);
const call = K.fromHex(V.remark_call);
const challenge = K.carryChallenge(K.fromHex(V.audience), account, K.fromHex(V.hardware.account), 0, K.fromHex(V.audience), call); // seen: the first block
const signature = new Uint8Array(await crypto.subtle.sign({ name: "ECDSA", hash: "SHA-256" }, pair.privateKey, challenge));

V.card = {
  public: K.hex(key.public),
  account: K.hex(account),
  carrier: V.hardware.account,
  challenge: K.hex(challenge),
  signature: K.hex(signature),
  carry_call: K.hex(K.carryCall(account, key, call, 0, 0, { kind: "card", signature }, V.mock_keys_pallet)),
};
writeFileSync(file, JSON.stringify(V, null, 2) + "\n");
