// SPDX-License-Identifier: AGPL-3.0-only
// What Node cannot show of the upload tool (ADR 0151): the worker with the
// real module, the files in IndexedDB, and a file sent to a service at
// another address, in a Chrome. Skipped where the module is not built
// (app/scripts/build-goods-wasm.sh) or no Chrome is there.
import { test } from "node:test";
import assert from "node:assert/strict";
import { createServer } from "node:http";
import { existsSync, readFileSync } from "node:fs";
import { chrome } from "./access/chrome.mjs";

const app = new URL("..", import.meta.url);
const built = existsSync(new URL("features/market/goods-module_bg.wasm", app));
const TYPES = { js: "text/javascript", wasm: "application/wasm" };
const listen = (answer) => new Promise((ok) => {
  const s = createServer(answer).listen(0, "127.0.0.1", () => ok([s, `http://127.0.0.1:${s.address().port}`]));
});

/** Runs in the page. */
async function trial(here, works) {
  const from = (name) => import(`${here}/features/market/${name}.js`);
  const [{ goods }, { RULES }, { openStore }] = [await from("goods"), await from("rules"), await from("store")];
  const rules = { ...RULES.formats, taste: 2, file_bytes: 1e8, sample_bytes: 5e6 };
  const enc = new TextEncoder(), rate = 44100, long = rate * 10;
  const wav = new Uint8Array(44 + 2 * long), v = new DataView(wav.buffer);
  wav.set(enc.encode("RIFF")); wav.set(enc.encode("WAVEfmt "), 8); wav.set(enc.encode("data"), 36);
  [[4, wav.length - 8], [16, 16], [24, rate], [28, 2 * rate], [40, 2 * long]].forEach(([at, n]) => v.setUint32(at, n, true));
  [[20, 1], [22, 1], [32, 2], [34, 16]].forEach(([at, n]) => v.setUint16(at, n, true));
  for (let i = 0; i < long; i++) v.setInt16(44 + 2 * i, (i * 7919) % 6000 - 3000, true);
  const g = goods(), song = () => g.ready(new Blob([wav]), "Lied.wav", { rules });
  const good = await song();
  const bad = await g.ready(new Blob(["MZ"]), "x.mp3", { rules }).catch((e) => e.code);
  const running = song().catch((e) => e.code);
  g.stop();
  const stopped = await running;
  const again = await song(); // the next file has a worker of its own

  // A phone that had the market of an earlier version keeps what it knew.
  const account = "ab".repeat(32), chain = "0x" + "cd".repeat(32);
  await new Promise((ok, no) => {
    const old = indexedDB.open(`capita-market-${account.slice(0, 32)}-${chain.slice(2, 18)}`, 1);
    old.onupgradeneeded = () => { old.result.createObjectStore("key"); old.result.createObjectStore("entries"); };
    old.onsuccess = () => { old.result.close(); ok(); };
    old.onerror = no;
  });
  const db = await openStore(account, chain);
  await db.keepFiles({ put: [["q-1/work", new Blob([good.files[0].data])]] });
  await db.step({ put: [["q-1", enc.encode("hi")]], drop: [] });
  db.close();
  const later = await openStore(account, chain);
  const back = await later.file("q-1/work"), entries = (await later.entries()).map(([n]) => n);
  await later.keepFiles({ drop: ["q-1/work"] });
  const told = await fetch(`${works}/v1/check/7`, { method: "POST", body: new Blob([back]), credentials: "omit", referrerPolicy: "no-referrer", redirect: "error" }).then((r) => r.json());
  return {
    kinds: good.files.map((f) => [f.role, f.ending]), same: again.files[0].sha256 === good.files[0].sha256, bad, stopped,
    size: good.files[0].bytes, back: back.size, entries, left: await later.files(), told,
  };
}

test("the worker, the store and the way to the check, in a browser", { skip: !built && "goods module not built here" }, async (t) => {
  let c;
  try { c = await chrome(); } catch (e) { t.skip(e.message); return; }
  const asked = [];
  const [one, here] = await listen((q, a) => {
    if (q.url === "/") { a.writeHead(200, { "content-type": "text/html" }).end("<title>x</title>"); return; }
    const file = new URL(`.${q.url}`, app);
    if (!existsSync(file)) { a.writeHead(404).end(); return; }
    a.writeHead(200, { "content-type": TYPES[q.url.split(".").pop()] ?? "text/plain" }).end(readFileSync(file));
  });
  const [two, works] = await listen((q, a) => {
    let n = 0;
    q.on("data", (d) => { n += d.length; }).on("end", () => {
      asked.push([q.method, q.headers["content-type"] ?? null, n]);
      a.writeHead(200, { "access-control-allow-origin": "*", "content-type": "application/json" }).end('{"found":"new"}');
    });
  });
  try {
    const page = await c.tab();
    const there = new Promise((ok) => { page.on("Page.loadEventFired", ok); });
    await page.open(`${here}/`);
    await there;
    const got = await page.js(`(${trial})(${JSON.stringify(here)}, ${JSON.stringify(works)})`);
    assert.deepEqual(got.kinds, [["work", "mp3"], ["taste", "mp3"], ["original", "wav"]]);
    assert.deepEqual([got.same, got.bad, got.stopped], [true, "program", "aborted"]);
    assert.deepEqual([got.back, got.entries, got.left, got.told], [got.size, ["q-1"], [], { found: "new" }]);
    assert.deepEqual(asked, [["POST", null, got.size]], "the browser sends the file and asks nothing before it");
    assert.deepEqual(page.errors, []);
  } finally {
    await c.stop();
    one.close(); two.close();
  }
});
