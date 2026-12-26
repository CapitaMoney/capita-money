// SPDX-License-Identifier: AGPL-3.0-only
// Books and PDFs to read (task 2.92, ADR 0188): the worker that holds an open
// file (goods.js `reading`), the document of the closed-off frame, and the
// real module with the works of the demo. What is written anew of a book:
// crates/capita-formats/tests/reader.rs; what a browser shows and holds back:
// tests/access/library.mjs.
import { test } from "node:test";
import assert from "node:assert/strict";
import { existsSync, readFileSync } from "node:fs";
import { reading, run } from "../features/market/goods.js";
import { pageOf } from "../features/market/reader.js";
import { contentOf } from "../features/market/played.js";

const enc = new TextEncoder();
/** Workers that answer what `does(head, nr)` says; `made`: all that were started. */
function workers(does) {
  const made = [];
  return { made, worker() {
    const w = { gone: false, asked: [], terminate() { w.gone = true; }, postMessage({ head }) {
      w.asked.push(head.op);
      const says = does(head, made.length);
      setTimeout(() => { if (says === "dies") w.onerror({}); else if (says) { w.onmessage({ data: { begun: true } }); w.onmessage({ data: says }); } });
    } };
    made.push(w);
    return w;
  } };
}
const pages = { head: { leaves: [{ wide: 10, high: 10 }, { wide: 10, high: 10 }] }, files: [] };
const dots = (nr) => ({ head: { leaf: { wide: 1, high: 1, words: `page ${nr}` } }, files: [new Uint8Array(4)] });

test("a page that stops the module costs that page alone", async () => {
  const { made, worker } = workers((head) => (head.op === "read" ? pages : head.nr === 1 ? "dies" : dots(head.nr)));
  const file = reading(new Blob(["x"]), { worker });
  assert.equal((await file.open()).leaves.length, 2);
  await assert.rejects(file.leaf(1, 100));
  assert.equal(made[0].gone, true);
  assert.equal((await file.leaf(0, 100)).words, "page 0");
  assert.deepEqual(made.map((w) => w.asked), [["read", "leaf"], ["read", "leaf"]]);
  file.close();
  assert.equal(made[1].gone, true);
  await assert.rejects(file.leaf(0, 100), { code: "aborted" });
  assert.equal(made.length, 2, "nothing starts after it was closed");
});

test("a page that is only refused keeps the file open; one that takes too long does not", async () => {
  let slow = false;
  const { made, worker } = workers((head) => (head.op === "read" ? pages : slow ? null : { head: { refused: { code: "damaged", words: "no size" } }, files: [] }));
  const file = reading(new Blob(["x"]), { worker, page: 0.02 });
  await file.open();
  await assert.rejects(file.leaf(0, 100), { code: "damaged" });
  assert.equal(made[0].gone, false);
  slow = true;
  await assert.rejects(file.leaf(0, 100), { code: "too-slow" });
  assert.equal(made[0].gone, true);
});

test("who closes the book while it opens starts nothing any more", async () => {
  const { made, worker } = workers(() => null);
  const file = reading(new Blob(["x"]), { worker }), first = file.open(), second = file.leaf(0, 1);
  const both = Promise.all([assert.rejects(first, { code: "aborted" }), assert.rejects(second, { code: "aborted" })]);
  await new Promise((ok) => setTimeout(ok));
  file.close();
  await both;
  assert.deepEqual([made.length, made[0].gone], [1, true]);
});

test("who leaves while a book opens leaves no worker behind", async () => {
  const { reader } = await import("../features/market/reader.js");
  const was = globalThis.Worker;
  let ended = 0;
  globalThis.Worker = class { postMessage() {} terminate() { ended++; } };
  try {
    const stop = new AbortController(), L = {};
    const opening = reader(L, (s) => s, new Blob(["x"]), { label: "A", signal: stop.signal });
    await new Promise((r) => setTimeout(r, 5));
    stop.abort();
    await assert.rejects(opening, { code: "aborted" });
    assert.ok(ended >= 1);
  } finally { globalThis.Worker = was; }
});

test("the document of a book lets nothing in, and only names what is a language", () => {
  const html = '<p>&lt;img data-n="0" x&gt;</p><img data-n="0" alt="a"><img data-n="1" alt="b">';
  const made = pageOf(html, { lang: 'en"><script>', rtl: false, urlOf: (n) => `blob:${n}` });
  assert.match(made, /<html lang="" dir="ltr">/);
  assert.match(made, /content="default-src 'none'; img-src blob:; style-src 'unsafe-inline'"/);
  assert.ok(made.indexOf("Content-Security-Policy") < made.indexOf("<style>"), "the policy comes first");
  assert.ok(made.endsWith('<p>&lt;img data-n="0" x&gt;</p><img src="blob:0" alt="a"><img src="blob:1" alt="b"></body></html>'));
  const way = (lang, rtl) => /dir="(\w+)"/.exec(pageOf("", { lang, rtl, urlOf: String }))[1];
  // A Japanese book turns its pages the other way, its letters run from left to right.
  assert.deepEqual([way("ar", false), way("he-IL", true), way("ja", true), way("", true), way(null, false)], ["rtl", "rtl", "ltr", "rtl", "ltr"]);
});

const built = new URL("../features/market/goods-module_bg.wasm", import.meta.url);
test("the real module opens the works of the demo, checked like a stranger's", { skip: !existsSync(built) && "goods module not built here" }, async () => {
  const { initSync } = await import("../features/market/goods-module.js");
  const w = initSync({ module: readFileSync(built) }), id = (n) => n.toString(16).padStart(64, "0");
  for (const lang of ["en", "de"]) {
    const { head: { book }, files } = run(w, { op: "read" }, [contentOf(id(34), lang).bytes]);
    assert.deepEqual([book.lang, book.parts.length, book.contents.length, book.pictures[0].mime, files.length], [lang, 3, 3, "image/svg+xml", 4]);
    assert.match(new TextDecoder().decode(files[0]), /^<h1>[^<]+<\/h1><p><img data-n="0" alt="/);
    const pdf = contentOf(id(7), lang).bytes;
    assert.deepEqual(run(w, { op: "read" }, [pdf]).head.leaves.map((l) => Math.round(l.wide)), [595, 595]);
    const { head: { leaf }, files: [seen] } = run(w, { op: "leaf", nr: 1, wide: 300 }, []);
    assert.equal(seen.length, 4 * leaf.wide * leaf.high);
    assert.match(leaf.words, /Notizen|notes/);
    // One letter behind it, and it is not the PDF of our maker any more.
    assert.ok(run(w, { op: "read" }, [new Uint8Array([...pdf, 10])]).head.refused);
  }
  assert.ok(run(w, { op: "leaf", nr: 99, wide: 300 }, []).head.refused);
  assert.ok(run(w, { op: "read" }, [enc.encode("<html>")]).head.refused);
});
