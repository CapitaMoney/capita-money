// SPDX-License-Identifier: AGPL-3.0-only
// The dress rehearsal of selling with the camera (task 2.86, ADR 0190): a
// seller with 30 things in one go, while the collection that knows the names
// is slow, silent or lies, a photo cannot be read, the phone is full for a
// while, and the app is closed in the middle. Nobody is asked for real.
import { test } from "node:test";
import assert from "node:assert/strict";
import { room, wait } from "./pretend-page.mjs";
import { lookup } from "../features/market/lookup.js";
import { RULES } from "../features/market/rules.js";

/** An EAN-13 of the numbers kept free for examples. */
const ean = (n) => {
  const d = `952${String(n).padStart(9, "0")}`;
  const sum = [...d].reduce((s, c, i) => s + Number(c) * (i % 2 ? 3 : 1), 0);
  return d + ((10 - (sum % 10)) % 10);
};
const says = (body, ms = 0) => async (_, { signal }) => {
  await new Promise((r, no) => { const w = setTimeout(r, ms); signal.addEventListener("abort", () => { clearTimeout(w); no(signal.reason); }); });
  return { status: 200, ok: true, json: async () => body };
};
const doors = {
  "it answers": says({ product: { product_name: "Raspberry jam", quantity: "340 g" } }),
  slow: says({ product: { product_name: "Raspberry jam" } }, 400),
  silent: says({}, 1e6),
  "an error": async () => ({ status: 503, ok: false }),
  "lies: a page": async () => ({ status: 200, ok: true, json: async () => JSON.parse("<html>") }),
  "lies: other kinds": says({ product: { product_name: { a: 1 }, brands: [7], quantity: 3 } }),
  "lies: signs and length": says({ product: { product_name: `\u202e<img src=x onerror=alert(1)>\n${"x".repeat(100_000)}`, brands: "\u0000\u0007," } }),
};

for (const [name, get] of Object.entries(doors)) test(`30 things in one go – the collection: ${name}`, async () => {
  const { find } = lookup({ titleChars: RULES.titleChars, get, patience: 600 });
  const r = await room({ find });
  r.go("quick"); await wait();
  for (let i = 0; i < 30; i++) {
    if (i % 3 === 0) await r.number(ean(i));
    await r.photo({ name: `P${i}`, ms: i % 4 });
  }
  await r.on(); await wait(100);
  const all = r.all();
  assert.deepEqual(all.map((d) => d.form.photos.map((p) => p.sha256)), Array.from({ length: 30 }, (_, i) => [`P${i}`]));
  assert.deepEqual(all.map((d) => d.more.number), Array.from({ length: 30 }, (_, i) => (i % 3 ? null : ean(i))));
  for (const { form } of all) {
    assert.ok([...form.title].length <= RULES.titleChars);
    assert.doesNotMatch(form.title, /[\p{Cc}\p{Cf}]/u);
    assert.equal(form.price, null);
  }
  assert.equal(all[0].form.title.startsWith("Raspberry jam"), ["it answers", "slow"].includes(name), all[0].form.title);
  assert.equal(r.screen(), "sell");
  assert.equal(r.published.length, 0);
});

test("30 photos picked at once, some unreadable, the phone full for a while: what is missing is said and stays said", async () => {
  const r = await room();
  const { addPhoto } = await r.engine(), keep = r.store.keep;
  r.engineIs({ addPhoto: async (f) => { if (f.name === "P7") throw new Error("not a photo"); return addPhoto(f); } });
  let n = 0;
  r.store.keep = async (d) => { n++; if (n >= 20 && n < 23) throw Object.assign(new Error("full"), { code: "not-kept" }); return keep(d); };
  r.go("quick"); await wait();
  await r.photo(...Array.from({ length: 30 }, (_, i) => ({ name: `P${i}` })));
  await wait(400);
  assert.equal(r.all().length, 26);
  assert.match(r.$("#quick-lost").textContent, /4/);
  assert.equal(r.$("#quick-lost").hidden, false);
  // Another round begins without it.
  r.camera.taken(); r.go("quick"); await wait(20);
  assert.equal(r.$("#quick-lost").hidden, true);
});

test("the app closed in the middle: what was photographed waits on the shelf", async () => {
  const r = await room();
  r.go("quick"); await wait();
  for (let i = 0; i < 12; i++) await r.photo({ name: `P${i}` });
  r.photo({ name: "P12", ms: 600 }); await wait(150);
  // The app is gone; another one opens over the same drafts.
  const kept = r.all().length, next = await room({ drafts: r.drafts });
  assert.equal(kept, 12);
  next.go("quick"); await wait();
  await next.photo({ name: "Q" }); await wait(20);
  await next.on();
  assert.equal(next.all().length, kept + 1);
});
