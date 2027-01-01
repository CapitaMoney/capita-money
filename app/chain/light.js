// SPDX-License-Identifier: AGPL-3.0-only
// The light client (ADR 0033, stage 2): the app checks the chain itself.
// smoldot – the Polkadot light client, Rust compiled to WebAssembly
// (GPL-3.0-or-later WITH Classpath-exception-2.0) – downloads block headers
// and GRANDPA finality proofs, follows the writer shifts, and checks every
// storage value against the proof the full node sends with it. A node that
// lies can keep silent, not invent a balance.
//
// The same JSON-RPC methods the app sends to a trusted node
// (`chain_getBlockHash`, `state_getStorage`, `author_submitExtrinsic`, and
// `chain_getHeader` for a card, ADR 0195) go to smoldot instead. The smoldot module is handed in: the browser loads the
// copy `npm run web` puts into `vendor/smoldot/`, Node the npm package.

let client = null;
let chain = null;
let nextId = 1;
const pending = new Map();

/** Whether the light client runs. */
export const running = () => chain !== null;

/**
 * Starts the light client on `chainSpec` (the chain spec JSON as text, with
 * bootnodes the device can reach: `/ws` for a browser) with the module
 * `smoldot` (its `start`).
 */
export async function start(chainSpec, smoldot) {
  if (chain) return;
  client = smoldot.start({ maxLogLevel: 2, forbidTcp: false, forbidWs: false });
  try {
    chain = await client.addChain({ chainSpec });
  } catch (e) {
    await client.terminate().catch(() => {});
    client = null;
    throw new Error("The light client does not take this chain description.", { cause: e });
  }
  pump(chain);
}

// Hands every answer to the request that waits for it.
async function pump(own) {
  for (;;) {
    let text;
    try {
      text = await own.nextJsonRpcResponse();
    } catch (e) {
      for (const p of pending.values()) p.reject(new Error("The light client stopped.", { cause: e }));
      pending.clear();
      return;
    }
    let answer;
    try { answer = JSON.parse(text); } catch { continue; }
    const p = pending.get(answer.id);
    if (!p) continue; // a notification, or an answer nobody waits for any more
    pending.delete(answer.id);
    p.resolve(answer);
  }
}

/**
 * Sends one JSON-RPC request; answers the whole response object, `{ result }`
 * or `{ error }`, as a node over HTTP would.
 */
export function request(method, params = []) {
  if (!chain) return Promise.reject(new Error("The light client does not run."));
  const id = nextId++;
  return new Promise((resolve, reject) => {
    pending.set(id, { resolve, reject });
    try {
      chain.sendJsonRpc(JSON.stringify({ jsonrpc: "2.0", id, method, params }));
    } catch (e) {
      pending.delete(id);
      reject(e);
    }
  });
}

/** Stops the light client. */
export async function stop() {
  const c = client;
  client = null;
  chain = null;
  await c?.terminate().catch(() => {});
}
