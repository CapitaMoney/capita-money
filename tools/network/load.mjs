// SPDX-License-Identifier: AGPL-3.0-only
// People at work on a local test network (ADR 0082): each opens an account,
// is verified by the identity service of the test chains (its key is public)
// and pays others, as fast as the nodes take it. Then the blocks are looked
// at: how full, how far apart, what they claimed to weigh.
//
//   node tools/network/load.mjs <people> <payments each> <rpc> [<rpc> …]
//
// Only for chains on this computer: it refuses any other address.
import { webcrypto as crypto, createPrivateKey, sign as signWith } from "node:crypto";
import * as K from "../../app/chain/keys.js";
import * as C from "../../app/chain/calls.js";
import { twox128 } from "../../app/chain/xxhash.js";

const [people, rounds, ...nodes] = process.argv.slice(2);
if (!nodes.length || nodes.some((n) => !["127.0.0.1", "localhost"].includes(new URL(n).hostname))) {
  console.error("usage: load.mjs <people> <payments each> http://127.0.0.1:<port> …");
  process.exit(2);
}
const enc = new TextEncoder();
const subtle = crypto.subtle;
let turn = 0;
async function call(method, params, node = nodes[0]) {
  const r = await fetch(node, {
    method: "POST", headers: { "content-type": "application/json" },
    body: JSON.stringify({ jsonrpc: "2.0", id: 1, method, params }),
  });
  return r.json();
}
const read = async (address, at, node = nodes[0]) => {
  const j = await call("state_getStorage", ["0x" + K.hex(address), ...(at ? [at] : [])], node);
  return j.result ? K.fromHex(j.result) : null;
};
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const item = (pallet, name) => K.concat(twox128(enc.encode(pallet)), twox128(enc.encode(name)));
const height = async (node = nodes[0]) => parseInt((await call("chain_getHeader", [], node)).result.number, 16);

const audience = K.fromHex((await call("chain_getBlockHash", [0])).result);
const now = Number(new DataView((await read(item("Timestamp", "Now"))).buffer).getBigUint64(0, true) / 1000n);
const day = new Date(now * 1000);
const born = new Date(Date.UTC(day.getUTCFullYear() - 30, day.getUTCMonth() + 6, 15)).toISOString().slice(0, 10);
const issuer = createPrivateKey({
  key: Buffer.concat([Buffer.from("302e020100300506032b657004220420", "hex"), Buffer.from("capita-money development issuer!")]),
  format: "der", type: "pkcs8",
});
const be = (n, bytes) => { const out = new Uint8Array(bytes); let v = BigInt(n); for (let k = bytes - 1; k >= 0; k--) { out[k] = Number(v & 255n); v >>= 8n; } return out; };
const signedBytes = (c) => K.concat(
  enc.encode("capita-claim-v3"), audience, be(c.issuer, 4), K.fromHex(c.serial), K.fromHex(c.subject), K.fromHex(c.subjectRef),
  Uint8Array.of(0), Uint8Array.of(c.level), Uint8Array.of(0),
  Uint8Array.of(1), be(Number(c.born.slice(0, 4)), 2), Uint8Array.of(Number(c.born.slice(5, 7)), Number(c.born.slice(8, 10))),
  be(0, 2), be(c.issuedAt, 8), Uint8Array.of(1), be(c.expiresAt, 8),
);

async function person() {
  const pair = await subtle.generateKey({ name: "Ed25519" }, true, ["sign", "verify"]);
  const key = { kind: "ed25519", public: new Uint8Array(await subtle.exportKey("raw", pair.publicKey)) };
  const sign = async (challenge) => ({ kind: "ed25519", signature: new Uint8Array(await subtle.sign("Ed25519", pair.privateKey, challenge)) });
  // Everybody stays with one node, as the app does: another may be a
  // moment behind and not know the key yet.
  return { key, sign, account: K.accountOf(key), n: 0, node: nodes[turn++ % nodes.length] };
}
const refused = new Map();
async function send(extrinsic, node) {
  for (let tries = 0; ; tries++) {
    const j = await call("author_submitExtrinsic", ["0x" + K.hex(extrinsic)], node);
    if (typeof j.result === "string") return true;
    const why = `${j.error?.message} ${j.error?.data ?? ""}`;
    if (tries > 40 || !/Priority|ready|future|full|limit|temporarily|exhaust/i.test(why)) {
      refused.set(why, (refused.get(why) ?? 0) + 1);
      return false;
    }
    await sleep(1500);
  }
}
/** `who` acts; waits until the chain counted it. */
async function act(who, inner) {
  const proof = await who.sign(K.actChallenge(audience, who.account, who.n, inner));
  if (!await send(K.bareExtrinsic(K.actCall(who.account, who.key, inner, who.n, proof)), who.node)) return false;
  for (let i = 0; i < 240; i++) {
    const n = C.decodeNonce(await read(C.at.nonce(who.account), undefined, who.node));
    if (n > who.n) { who.n = n; return true; }
    await sleep(1000);
  }
  refused.set("never counted", (refused.get("never counted") ?? 0) + 1);
  return false;
}

const first = await height();
const all = await Promise.all(Array.from({ length: Number(people) }, person));
const open = C.openAccount();
let done = { opened: 0, verified: 0, paid: 0 };
const progress = setInterval(async () => console.log(`${await height()}: ${JSON.stringify(done)}`), 15000);
await Promise.all(all.map(async (who) => {
  if (!await send(K.bareExtrinsic(K.openCall(who.key, open, await who.sign(K.actChallenge(audience, who.account, 0, open)))), who.node)) return;
  for (let i = 0; i < 240 && !(await read(C.at.capitaAccount(who.account), undefined, who.node)); i++) await sleep(1000);
  who.n = C.decodeNonce(await read(C.at.nonce(who.account), undefined, who.node));
  done.opened++;
  const claim = {
    issuer: 0, serial: "0x" + K.hex(crypto.getRandomValues(new Uint8Array(16))), subject: "0x" + K.hex(who.account),
    subjectRef: "0x" + K.hex(crypto.getRandomValues(new Uint8Array(32))), replaces: null, level: 1, residence: null, born,
    attributes: [], issuedAt: now - 30, expiresAt: now + 300 * 86400,
  };
  const answer = { call: "credential.present", claim, signature: "0x" + K.hex(new Uint8Array(signWith(null, signedBytes(claim), issuer))) };
  if (!await act(who, C.claimCall(answer))) return;
  done.verified++;
  for (let r = 0; r < Number(rounds); r++) {
    const to = all[Math.floor(Math.random() * all.length)];
    if (to !== who && await act(who, C.transfer(to.account, 1))) done.paid++;
  }
}));
clearInterval(progress);
const last = await height();
console.log(JSON.stringify(done), "refused:", Object.fromEntries(refused));

// What the blocks say: transactions, claimed weight, time to the one before.
const compact = (b, at) => {
  const mode = b[at] & 3;
  if (mode === 0) return [b[at] >> 2, at + 1];
  if (mode === 1) return [(b[at] | (b[at + 1] << 8)) >> 2, at + 2];
  if (mode === 2) return [((b[at] | (b[at + 1] << 8) | (b[at + 2] << 16) | (b[at + 3] << 24)) >>> 0) >>> 2, at + 4];
  let v = 0n; const len = (b[at] >> 2) + 4;
  for (let k = len; k > 0; k--) v = (v << 8n) | BigInt(b[at + k]);
  return [Number(v), at + 1 + len];
};
const rows = [];
let before = null;
for (let number = first; number <= last; number++) {
  const hash = (await call("chain_getBlockHash", [number], nodes[0])).result;
  const block = (await call("chain_getBlock", [hash], nodes[0])).result.block;
  const weight = await read(item("System", "BlockWeight"), hash);
  const at = Number(new DataView((await read(item("Timestamp", "Now"), hash)).buffer).getBigUint64(0, true));
  // normal, operational, mandatory: each (ref time, proof size)
  let p = 0; const sums = [];
  for (let k = 0; weight && k < 6; k++) { const [v, next] = compact(weight, p); sums.push(v); p = next; }
  rows.push({ number, n: block.extrinsics.length, normal: (sums[0] ?? 0) / 1e9, all: ((sums[0] ?? 0) + (sums[2] ?? 0) + (sums[4] ?? 0)) / 1e9, gap: before === null ? 0 : at - before });
  before = at;
}
const fullest = [...rows].sort((a, b) => b.n - a.n).slice(0, 8);
console.log("fullest blocks (claimed weight in ms; normal calls may use 1500 of 2000):");
for (const r of fullest) console.log(`  #${r.number}: ${r.n} transactions, normal ${r.normal.toFixed(0)} ms, all ${r.all.toFixed(0)} ms, ${r.gap} ms after the last`);
const gaps = rows.slice(1).map((r) => r.gap).sort((a, b) => a - b);
console.log(`blocks ${first}–${last}: ${rows.reduce((s, r) => s + r.n, 0)} transactions; time between blocks: middle ${gaps[gaps.length >> 1]} ms, longest ${gaps.at(-1)} ms`);
process.exit(refused.size ? 1 : 0);
