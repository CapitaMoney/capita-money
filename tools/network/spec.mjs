// SPDX-License-Identifier: AGPL-3.0-only
// The start of a small network for load tests (ADR 0082): the writers of
// `local` (Alice and Bob) with the fast rules of `dev`, and room for many new
// keys in one block, so that a crowd need not queue at the door.
//
//   node tools/network/spec.mjs <local raw spec> <dev raw spec> <new keys per block> <out>
import { readFileSync, writeFileSync } from "node:fs";
import { hex } from "../../app/chain/keys.js";
import { twox128 } from "../../app/chain/xxhash.js";

const [local, dev, keys, out] = process.argv.slice(2);
const read = (path) => JSON.parse(readFileSync(path, "utf8"));
const spec = read(local);
const top = spec.genesis.raw.top;
const key = (name) => "0x" + hex(twox128(new TextEncoder().encode(name)));
for (const pallet of ["Capita", "Credential"]) {
  for (const at of Object.keys(top)) if (at.startsWith(key(pallet))) delete top[at];
  for (const [at, value] of Object.entries(read(dev).genesis.raw.top)) if (at.startsWith(key(pallet))) top[at] = value;
}
const number = Buffer.alloc(4);
number.writeUInt32LE(Number(keys));
top[key(":NewKeysPerBlock:")] = "0x" + number.toString("hex");
spec.id = "capita_load";
spec.name = "Capita load test";
writeFileSync(out, JSON.stringify(spec));
