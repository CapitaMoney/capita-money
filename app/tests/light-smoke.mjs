// SPDX-License-Identifier: AGPL-3.0-only
// The app's light client against a running node (CI, job "node", ADR 0033):
//   node app/tests/light-smoke.mjs chain-spec.json http://127.0.0.1:9988
// The chain spec names the node as bootnode (`/ws`, as a browser reaches
// it). smoldot joins it, follows the finality of the writers that the
// session pallet gave GRANDPA, and reads values with their storage proofs;
// they must equal what the node itself answers.

import { readFileSync } from "node:fs";
import * as smoldot from "smoldot";
import * as K from "../chain/keys.js";
import * as L from "../chain/light.js";
import { twox128 } from "../chain/xxhash.js";

const [specPath, nodeUrl] = process.argv.slice(2);
const enc = new TextEncoder();
const address = (pallet, item) => "0x" + K.hex(K.concat(twox128(enc.encode(pallet)), twox128(enc.encode(item))));

async function node(method, params = []) {
  const r = await fetch(nodeUrl, {
    method: "POST", headers: { "content-type": "application/json" },
    body: JSON.stringify({ jsonrpc: "2.0", id: 1, method, params }),
  });
  const j = await r.json();
  if (j.error) throw new Error(`node ${method}: ${JSON.stringify(j.error)}`);
  return j.result;
}
async function light(method, params = []) {
  const j = await L.request(method, params);
  if (j.error) throw new Error(`light ${method}: ${JSON.stringify(j.error)}`);
  return j.result;
}
function fail(text) {
  console.error(`light client: ${text}`);
  process.exit(1);
}
setTimeout(() => fail("no answer within 4 minutes"), 240_000).unref();

await L.start(readFileSync(specPath, "utf8"), smoldot);

// the same chain
const genesis = await light("chain_getBlockHash", [0]);
if (genesis !== (await node("chain_getBlockHash", [0]))) fail(`genesis ${genesis} is not the node's`);
console.log(`genesis ${genesis}`);

// a final block, checked by GRANDPA proofs of the writers
let finalized = null;
let number = 0;
for (let i = 0; i < 60 && number < 2; i++) {
  finalized = await light("chain_getFinalizedHead");
  number = parseInt((await light("chain_getHeader", [finalized])).number, 16);
  if (number < 2) await new Promise((r) => setTimeout(r, 3000));
}
if (number < 2) fail(`no final block beyond ${number}`);
console.log(`final block ${number} ${finalized}`);

// values read with their proofs equal the node's
for (const [pallet, item] of [["Sudo", "Key"], ["Aura", "Authorities"], ["Session", "Validators"], ["Writers", "Anchors"], ["Capita", "Nothing"]]) {
  const key = address(pallet, item);
  const seen = await light("state_getStorage", [key, finalized]);
  const told = await node("state_getStorage", [key, finalized]);
  if (seen !== told) fail(`${pallet}.${item}: light ${seen}, node ${told}`);
  if (item !== "Nothing" && !seen) fail(`${pallet}.${item} is empty`);
  console.log(`${pallet}.${item}: ${seen ? seen.slice(0, 20) + "…" : "none"} – same`);
}

await L.stop();
console.log("light client: ok");
process.exit(0);
