// SPDX-License-Identifier: AGPL-3.0-only
// chain/light.js with a stand-in for smoldot: requests and answers are
// matched by id, notifications are left out, a stop ends waiting requests.
// The real smoldot against a real node: tests/light-smoke.mjs (CI, job node).
import { test } from "node:test";
import assert from "node:assert/strict";
import * as L from "../chain/light.js";

/** A smoldot that answers each request with `answer(request)`, last first. */
function fakeSmoldot(answer) {
  const sent = [];
  let wake = null;
  const queue = [];
  let ended = false;
  const chain = {
    sendJsonRpc(text) {
      sent.push(JSON.parse(text));
      // a notification first, then the answers in reverse order of sending
      queue.push(JSON.stringify({ jsonrpc: "2.0", method: "chain_newHead", params: {} }));
      if (sent.length === 2) for (const r of [...sent].reverse()) queue.push(JSON.stringify({ jsonrpc: "2.0", id: r.id, ...answer(r) }));
      wake?.();
    },
    async nextJsonRpcResponse() {
      for (;;) {
        if (ended) throw new Error("removed");
        if (queue.length) return queue.shift();
        await new Promise((r) => { wake = r; });
      }
    },
  };
  return {
    sent,
    module: {
      start: () => ({
        addChain: async ({ chainSpec }) => {
          if (chainSpec !== "{}") throw new Error("bad spec");
          return chain;
        },
        terminate: async () => { ended = true; wake?.(); },
      }),
    },
  };
}

test("answers find the request they belong to", async () => {
  const fake = fakeSmoldot((r) => (r.method === "chain_getBlockHash" ? { result: "0xgenesis" } : { error: { code: 1010, message: "Invalid" } }));
  await L.start("{}", fake.module);
  assert.equal(L.running(), true);
  const [hash, refused] = await Promise.all([
    L.request("chain_getBlockHash", [0]),
    L.request("author_submitExtrinsic", ["0x00"]),
  ]);
  assert.deepEqual(hash.result, "0xgenesis");
  assert.equal(refused.error.code, 1010);
  assert.deepEqual(fake.sent.map((r) => r.method), ["chain_getBlockHash", "author_submitExtrinsic"]);
  assert.deepEqual(fake.sent[0].params, [0]);
  await L.stop();
  assert.equal(L.running(), false);
});

test("a stop ends the requests that wait", async () => {
  const fake = fakeSmoldot(() => ({ result: null }));
  await L.start("{}", fake.module);
  const waiting = L.request("state_getStorage", ["0x00"]);
  await L.stop();
  await assert.rejects(waiting, /stopped/);
  await assert.rejects(L.request("state_getStorage", ["0x00"]), /does not run/);
});

test("a chain description smoldot does not take is refused in words", async () => {
  const fake = fakeSmoldot(() => ({ result: null }));
  await assert.rejects(L.start("not json", fake.module), /does not take this chain description/);
  assert.equal(L.running(), false);
});
