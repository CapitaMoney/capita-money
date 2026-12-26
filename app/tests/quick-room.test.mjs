// SPDX-License-Identifier: AGPL-3.0-only
// Selling quickly when answers come late or somebody goes back and forth
// (task 2.91, ADR 0187): no photo and no word gets lost, none lands on
// another thing, and nothing is on sale that its seller did not see so.
import { test } from "node:test";
import assert from "node:assert/strict";
import { room, wait } from "./pretend-page.mjs";

const JAM = "4006381333931", BOOK = "9783161484100";
const photosOf = (r) => r.all().map((d) => d.form.photos.map((p) => p.sha256));

test("back from the form to the camera: what was typed and the photo taken then are kept", async () => {
  const r = await room();
  r.go("quick"); await wait();
  await r.number(JAM);
  await r.on();
  assert.equal(r.screen(), "sell");
  r.$("#sell-name").value = "My lamp";
  r.$("#sell-price").value = "5";
  r.go("quick"); await wait(20);
  await r.photo({ name: "P1" }); await wait(40);
  assert.deepEqual(photosOf(r), [["P1"]]);
  await r.on();
  assert.equal(r.$("#sell-photos").children.length, 1);
  assert.equal(r.$("#sell-name").value, "My lamp");
  assert.equal(r.$("#sell-price").value, "5.00");
});

test("a number read late from the second photo joins nothing while the form is open", async () => {
  const r = await room({ lookAt: async (f, then) => { await wait(f.wait); await then(f.found); } });
  r.go("quick"); await wait();
  await r.number(JAM);
  await r.photo({ name: "P1", wait: 1, found: { near: [] } }); await wait(30);
  await r.photo({ name: "P2", wait: 2700, found: { number: JAM } }); await wait(20);
  await r.on(); await wait(400); // `on` waits 2.5 s for the camera's answers
  await r.$("#sell-keep").does("click"); await wait(60);
  assert.deepEqual(photosOf(r), [["P1"], ["P2"]]);
});

test("a number read late changes nothing its seller wrote or looked through", async () => {
  const r = await room({ lookAt: async (f, then) => { await wait(f.wait); await then(f.found); } });
  r.go("quick"); await wait();
  await r.number(JAM);
  await r.photo({ name: "P1", wait: 1, found: { near: [] } }); await wait(30);
  await r.photo({ name: "P2", wait: 3000, found: { number: JAM } }); await wait(20);
  await r.on();
  await r.$("#sell-keep").does("click"); await wait(20);
  r.$("#sell-name").value = "Honey"; r.$("#sell-price").value = "9";
  r.go("quick"); await wait(700);
  assert.deepEqual(photosOf(r), [["P1"], ["P2"]]);
  assert.deepEqual(r.all().map((d) => [d.form.title, d.form.price]), [["", null], ["Honey", 900]]);
});

test("no room on the phone: what was typed stays in the form", async () => {
  const r = await room();
  r.go("quick"); await wait();
  await r.photo({ name: "P1" }); await wait(20);
  await r.on();
  r.$("#sell-name").value = "My lamp";
  const change = r.store.change;
  r.store.change = async () => { throw Object.assign(new Error("full"), { code: "not-kept" }); };
  r.go("quick"); await wait(20);
  assert.ok(r.$("#quick-note").textContent);
  r.store.change = change;
  r.go("sell"); await wait();
  await r.$("#sell-keep").does("click"); await wait(20);
  assert.equal(r.all()[0].form.title, "My lamp");
});

test("a draft opened while photos are still under way stays open, and shows its photo", async () => {
  const r = await room();
  r.go("quick"); await wait();
  await r.number(JAM);
  r.photo({ name: "P1", ms: 60 }); await wait(5);
  r.go("shelf"); r.go("quick"); r.go("shelf"); await wait(5);
  r.sell.through(r.all().map((d) => d.id)); await wait(20);
  r.$("#sell-name").value = "Jam";
  await wait(90);
  assert.equal(r.$("#sell-form").hidden, false);
  assert.equal(r.$("#sell-name").value, "Jam");
  assert.equal(r.$("#sell-photos").children.length, 1);
});

test("the next round goes on while the last one is still being put on the shelf", async () => {
  const r = await room({ open: true, publishing: 300 });
  r.go("quick"); await wait();
  await r.photo({ name: "P1" }); await wait(20);
  await r.on();
  r.$("#sell-name").value = "Lamp"; r.$("#sell-price").value = "2"; r.$("#sell-true").checked = true;
  await r.$("#sell-form").does("submit"); await wait(10);
  r.go("quick"); await wait();
  await r.photo({ name: "P2" }, { name: "P3" }); await wait(30);
  await r.on();
  await r.$("#sell-keep").does("click"); await wait(20);
  assert.equal(r.published.length, 0);
  assert.match(r.$("#sell-turn").textContent, /2 of 2/);
});

test("two things put together as they are, not as they were painted", async () => {
  const r = await room();
  r.go("quick"); await wait();
  await r.number(JAM);
  await r.number(BOOK);
  r.photo({ name: "P1", ms: 50 }); await wait(5);
  r.$("#quick-list").children[1].children[1].children[0].does("click"); await wait(120);
  assert.deepEqual(photosOf(r), [["P1"]]);
});

test("words found while the form is being opened leave the country alone", async () => {
  const r = await room({ countries: async () => { await wait(50); return ["AF", "DE"]; } });
  r.go("quick"); await wait();
  await r.photo({ name: "P1" }); await wait(20);
  const [{ id }] = r.all();
  await r.$("#quick-on").does("click"); await wait(5);
  r.sell.hear(id, { near: [["Kettle", 20, 0.9]] }); await wait(80);
  assert.equal(r.$("#sell-country").value, "DE");
  assert.equal(r.$("#sell-near").children[0].textContent, "Kettle");
});

test("a name that comes late does not land on the next thing, nor on one already looked through", async () => {
  const r = await room({ find: async () => { await wait(100); return { title: "Raspberry jam", category: 39, source: "food", food: true }; } });
  r.go("quick"); await wait();
  await r.photo({ name: "P1" }, { name: "P2" }); await wait(30);
  await r.on();
  await r.$("#sell-code").does("click"); await wait();
  r.$("#quick-number").value = JAM; await r.$("#quick-type").does("submit"); await wait();
  assert.equal(r.screen(), "sell");
  await r.$("#sell-keep").does("click"); await wait(20);
  await wait(120);
  assert.match(r.$("#sell-turn").textContent, /2 of 2/);
  assert.equal(r.$("#sell-name").value, "");
  assert.deepEqual(r.all().map((d) => d.form.title), ["", ""]);
});

test("whoever stands on a button to tap is not thrown out of the row when names arrive", async () => {
  const r = await room();
  await r.sellOne();
  const row = r.$("#sell-near"), state = r.$("#sell-state").children[1];
  state.focus();
  r.sell.hear(null, { near: [["Kettle", 20, 0.9]] });
  assert.equal(document.activeElement, state);
  row.children[0].focus();
  r.sell.hear(null, { near: [["Lamp", 20, 0.9]] });
  assert.equal(document.activeElement, row.children[0]);
  assert.equal(row.children[0].textContent, "Lamp");
});

test("a photo taken off is off, also after something was found", async () => {
  let found = null;
  const r = await room({ open: true, lookAt: async (f, then) => { found = then; } });
  await r.sellOne();
  r.$("#sell-photo").files = [{ name: "P1" }]; await r.$("#sell-photo").does("change");
  found({ near: [["Kettle", 20, 0.9]] });
  await r.$("#sell-photos").children[0].children[1].does("click");
  assert.equal(r.$("#sell-photos").children.length, 0);
  Object.assign(r.$("#sell-name"), { value: "Kettle" }); r.$("#sell-price").value = "2"; r.$("#sell-true").checked = true;
  await r.$("#sell-form").does("submit"); await wait(20);
  assert.equal(r.published[0].offers[0].photos.length, 0);
  assert.equal(r.published[0].bytes.length, 0);
});

test("what cannot go on the shelf is said there, and stays on the phone", async () => {
  const r = await room({ open: true, selling: async () => "corner" });
  r.go("quick"); await wait();
  await r.photo({ name: "P1" }); await wait(30);
  await r.on();
  r.$("#sell-name").value = "Lamp"; r.$("#sell-price").value = "2"; r.$("#sell-true").checked = true;
  await r.$("#sell-form").does("submit"); await wait(80);
  assert.equal(r.screen(), "shelf");
  assert.equal(r.$("#shelf-note").textContent, "To sell this, verify first: free, about two minutes.");
  assert.equal(r.drafts.size, 1);
});

test("the camera opened for one number and left again takes photos the next time", async () => {
  const r = await room();
  await r.sellOne();
  await r.$("#sell-code").does("click"); await wait();
  assert.equal(r.$("#quick-head").textContent, "Read its barcode");
  r.go("sell");
  await r.$("#sell-other").does("click");
  r.go("quick"); await wait(10);
  assert.equal(r.$("#quick-head").textContent, "With the camera");
  await r.photo({ name: "P1" }); await wait(20);
  assert.equal(r.drafts.size, 1);
});

test("many taps at once go one thing on", async () => {
  const r = await room();
  r.go("quick"); await wait();
  await r.photo({ name: "P1" }, { name: "P2" }, { name: "P3" }); await wait(40);
  await r.on();
  for (let k = 0; k < 3; k++) r.$("#sell-drop").does("click");
  await wait(40);
  assert.match(r.$("#sell-turn").textContent, /2 of 3/);
  assert.deepEqual(photosOf(r), [["P2"], ["P3"]]);
});

test("a photo under way when the account goes is not kept", async () => {
  const r = await room();
  r.go("quick"); await wait();
  r.photo({ name: "P1", ms: 40 }); await wait(10);
  r.sell.forget(); r.camera.forget(); r.drafts.clear(); await wait(80);
  assert.equal(r.drafts.size, 0);
});

test("the camera is off when it is refused, when nobody looks, and when the screen is left", async () => {
  await room();
  let running = 0, refused = true, hides = null;
  document.addEventListener = (name, run) => { hides = run; };
  Object.defineProperty(navigator, "mediaDevices", { configurable: true, value: { getUserMedia: async () => { running++; return { getTracks: () => [{ stop() { running--; } }] }; } } });
  const { camera } = await import("../features/market/eyes.js"), video = { videoWidth: 0, play: async () => { if (refused) throw new DOMException("no", "NotAllowedError"); } };
  await assert.rejects(camera(video, () => {}, new AbortController().signal), { name: "NotAllowedError" });
  assert.equal(running, 0);
  assert.equal(hides, null);
  refused = false;
  const left = new AbortController();
  await camera(video, () => {}, left.signal);
  assert.equal(running, 1);
  document.hidden = true; hides();
  assert.equal(running, 0);
  document.hidden = false; hides(); await wait();
  assert.equal(running, 1);
  left.abort();
  assert.equal(running, 0);
});
