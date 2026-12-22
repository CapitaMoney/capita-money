// SPDX-License-Identifier: AGPL-3.0-only
// The play network lays its values out by hand: the app must be able to read
// them (it could not after ADR 0044, and nobody noticed – task 2.67).
import test from "node:test";
import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { fileURLToPath } from "node:url";
import * as C from "../chain/calls.js";
import * as K from "../chain/keys.js";

test("the app reads what the play network serves", async () => {
  const port = 20000 + (process.pid % 20000);
  const child = spawn(process.execPath, [fileURLToPath(new URL("./play-network.mjs", import.meta.url)), String(port)], { stdio: ["ignore", "pipe", "inherit"] });
  try {
    await new Promise((ready, broke) => { child.stdout.once("data", ready); child.once("exit", () => broke(new Error("did not start"))); });
    const read = async (address) => {
      const r = await fetch(`http://localhost:${port}/rpc`, { method: "POST", body: JSON.stringify({ id: 1, method: "state_getStorage", params: ["0x" + K.hex(address)] }) });
      const { result } = await r.json();
      return result ? K.fromHex(result) : null;
    };
    const ben = Uint8Array.from({ length: 32 }, () => 0x42);
    const account = C.decodeAccount(await read(C.at.capitaAccount(ben)));
    assert.equal(account.status, "active");
    assert.equal(account.moves, 1);
    assert.equal(C.decodeBalance(await read(C.at.balance(ben))), 0);
    const count = C.decodeRulesCount(await read(C.at.rulesCount()));
    assert.ok(C.decodeVersion(await read(C.at.rulesVersion(count - 1))));
    assert.ok(C.decodeDay(await read(C.at.dayRecord(C.decodeClosedUntil(await read(C.at.closedUntil()))))));
  } finally { child.kill(); }
});
