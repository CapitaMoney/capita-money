// SPDX-License-Identifier: AGPL-3.0-only
// Filling the shelf quickly (task 2.91, ADR 0187; rule 45): one screen with
// the camera. A photo makes a draft; a barcode makes one that waits for its
// photo; then all of them go through the form one after the other (sell.js
// `through`), where one only checks and taps. Everything is kept on the
// phone at once (drafts.js), so that a break loses nothing.
//
// Photos are looked at on this phone alone (eyes.js). Only the number of a
// barcode may ever leave it, and only when `app.market.lookup` is on
// (lookup.js).
import { kindOf, number } from "./codes.js";

/** What is known about a draft beside its form: the number on it, whose name it has, names that may fit, whether somebody chose the category, and whether the seller has looked it through. */
export const NOTHING = Object.freeze({ number: null, from: null, near: [], food: false, chosen: false, seen: false });
/** How many names are proposed: with six the right one is among them in 87 of 100 photos (ADR 0187). */
const PROPOSED = 6;
/** Fewer than this sure about the best kind of thing: it stays "Other things". */
const SURE = 0.4;
/** Longest wait for a collection or the model before one goes on; what comes later still comes in. */
const PATIENCE = 2500;

/** The kind of thing the names speak for together: [category, how sure]. */
export function kindFrom(near) {
  const sums = new Map();
  for (const [, category, sure] of near) sums.set(category, (sums.get(category) ?? 0) + sure);
  return [...sums].sort((a, b) => b[1] - a[1])[0] ?? [null, 0];
}
/**
 * A draft with what was found put in: only where nothing stands yet. `found`:
 * { number } · { title, category, source, food } · { near } · { photo, data }.
 */
export function add(draft, found, t, { photos }) {
  const form = { ...draft.form }, more = { ...NOTHING, ...draft.more }, data = [...draft.data];
  if (found.number && !more.number) {
    more.number = found.number;
    if (kindOf(found.number) === "book") {
      if (!form.text.trim()) form.text = `ISBN ${found.number}`;
      if (!more.chosen) { form.category = 23; more.chosen = true; }
    }
  }
  if (found.title && !form.title.trim()) {
    form.title = found.title;
    if (found.source) more.from = { title: found.title, source: found.source };
    if (!more.chosen || kindOf(more.number ?? "") === "book") { form.category = found.category; more.chosen = true; }
  }
  if (found.food) more.food = true;
  if (found.near?.length) {
    more.near = found.near.slice(0, PROPOSED);
    const [category, sure] = kindFrom(found.near);
    if (!more.chosen && sure >= SURE) form.category = category;
  }
  if (found.photo && form.photos.length < photos && !form.photos.some((p) => p.sha256 === found.photo.sha256)) {
    form.photos = [...form.photos, found.photo];
    data.push({ sha256: found.photo.sha256, bytes: found.data });
  }
  return { ...draft, form, more, data };
}
/** Two drafts of the same thing as one: the first with the photos of the second, and with what it lacked. */
export function together(a, b, t, rules) {
  let out = add(a, { number: b.more?.number, near: a.more?.near?.length ? [] : b.more?.near }, t, rules);
  if (!a.form.title.trim() && b.form.title.trim()) out = add(out, { title: b.form.title, category: b.form.category, source: b.more?.from?.source, food: b.more?.food }, t, rules);
  for (const photo of b.form.photos) out = add(out, { photo, data: b.data.find((d) => d.sha256 === photo.sha256)?.bytes }, t, rules);
  return out;
}

const newId = () => [...crypto.getRandomValues(new Uint8Array(32))].map((b) => b.toString(16).padStart(2, "0")).join("");

export function quick(ctx) {
  const { core, engine, look: L, drafts, rules } = ctx;
  const { go, toast, task, shows, words: W } = core;
  const t = W.t, $ = (sel) => document.querySelector(sel);
  const eyes = () => import("./eyes.js");

  /** The drafts of this round, in their order. */
  let ids = [];
  /** The one that has a number and waits for its photo. */
  let waits = null;
  /** The numbers of this round: the camera, which goes on seeing them, takes each once. Two of the same: typed. */
  const heard = new Set();
  /** Set when one number is asked for by the open form: what becomes of it. */
  let one = null;
  let eye = null;
  /** Steps on drafts, one after the other; and what is still being found out. */
  let line = Promise.resolve();
  /** One more when everything is forgotten: what was still under way then keeps nothing. */
  let life = 0;
  const finding = new Set();
  const say = (words) => { $("#quick-note").textContent = words; };
  /** Photos of this round that did not get here. The note goes on with the next photo; this stays until the round is through. */
  let lost = 0;
  const missing = (n) => { lost = n; const p = $("#quick-lost"); p.hidden = !n || !!one; p.textContent = n ? t("Photos that did not arrive: {n}. If a thing is not in the list, take it once more.", { n }) : ""; };

  /** `job(alive)`: `alive()` says whether what it does is still wanted. */
  const inLine = (job) => { const mine = life, alive = () => mine === life; return (line = line.then(() => alive() && job(alive)).catch((e) => say(L.plain(e) ?? ""))); };
  /** Puts what was found into a draft, or into the form if it is open there. `late`: by itself; what its seller has looked through stays as it is then. */
  async function put(id, found, late = true) {
    if (ctx.hear(id, found)) return;
    await drafts.change(id, (d) => (late && d.more?.seen ? d : add(d, found, t, rules)));
    if (shows("quick")) await paint();
  }
  const later = (job) => { const p = job.catch(() => null).finally(() => finding.delete(p)); finding.add(p); return p; };

  async function begin(more, alive) {
    const form = await ctx.blank("thing", false);
    if (!alive()) return null;
    const d = add({ id: newId(), at: Date.now(), form, data: [], more: { ...NOTHING } }, more, t, rules);
    await drafts.keep(d);
    ids.push(d.id);
    return d.id;
  }
  /** Asks the collections for the name; `then(found)` when one has it. */
  async function name(n, then) {
    const found = await ctx.lookup().find(n, W.lang);
    if (found) await then(found);
    return found;
  }

  function code(n, typed = false) {
    if (!typed && heard.has(n)) return;
    heard.add(n);
    navigator.vibrate?.(40);
    if (one) {
      const then = one;
      then({ number: n });
      later(name(n, then));
      return leave();
    }
    inLine(async (alive) => {
      const id = waits = await begin({ number: n }, alive);
      await paint();
      say(kindOf(n) === "own" ? t("This number counts only in the shop it comes from. Take a photo.") : t("Number read. Now a photo of it."));
      later(name(n, async (found) => { await put(id, found); if (waits === id && shows("quick")) say(t("{title}. Now a photo of it.", { title: found.title })); }));
    });
  }
  function picture(file) {
    say(t("One moment …"));
    return inLine(async (alive) => {
      let got;
      try { got = await (await engine()).addPhoto(file); } catch (e) {
        if (typeof e?.code === "string" && e.code !== "too-much") throw e;
        missing(lost + 1);
        return say(t("One of the photos could not be read."));
      }
      if (!alive()) return;
      let id;
      try {
        id = waits ?? await begin(got, alive);
        if (id && waits) await put(id, got, false);
      } catch (e) { missing(lost + 1); throw e; }
      if (!id) return;
      waits = null;
      await paint();
      say(t("Got it. The next thing?"));
      later(ctx.lookAt(file, (found) => (found.number ? numbered(id, found.number) : put(id, found))));
    });
  }
  /** A photo shows a number: the one of the thing just before, then it is another photo of that. */
  const numbered = (id, n) => inLine(async () => {
    heard.add(n);
    // Already going through the form: nothing is put together behind anybody's back.
    if (!shows("quick")) return put(id, { number: n });
    const all = await drafts.list(), of = (x) => all.find((d) => d.id === x), [before, d] = [of(ids[ids.indexOf(id) - 1]), of(id)];
    // Nor what somebody has looked through or written on.
    if (!d || !before || d.more.number || before.more?.number !== n || before.more.seen || d.more.seen || d.form.title.trim() || d.form.price) return put(id, { number: n });
    await drafts.keep(together(before, d, t, rules));
    await drafts.drop(id);
    await paint();
    say(t("That is the same thing as before."));
  });

  async function paint() {
    const all = await drafts.list().catch(() => []);
    ids = ids.filter((id) => all.some((d) => d.id === id));
    if (!ids.includes(waits)) waits = null;
    const mine = ids.map((id) => all.find((d) => d.id === id));
    // A name found later paints anew: whoever stands on a button stays there.
    const held = document.activeElement?.dataset.at;
    for (const img of $("#quick-list").querySelectorAll("img")) URL.revokeObjectURL(img.src);
    $("#quick-list").replaceChildren(...mine.map((d, i) => {
      const li = L.el("li"), top = L.el("div", "top"), words = L.el("span", "words"), row = L.el("div", "row"), box = L.el("span", "thumb");
      const first = d.data[0], title = d.form.title.trim(), near = d.more?.near?.[0];
      box.append(first ? L.make("img", { alt: "", src: URL.createObjectURL(new Blob([first.bytes])) }) : L.drawing(d.form));
      words.append(L.el("span", "name", title || (near ? t("Perhaps: {name}", { name: t(near[0]) }) : t("No name yet"))), L.el("span", "when", d.more?.number ?? L.category(d.form)));
      top.append(box, words);
      const act = (at, w, run) => { const b = L.make("button", { type: "button", className: "btn small", textContent: w }); b.dataset.at = `${at} ${d.id}`; b.setAttribute("aria-label", `${w}: ${title || t("Thing {n} of {all}", { n: i + 1, all: mine.length })}`); b.addEventListener("click", () => inLine(async () => { await run(); await paint(); $("#quick-title").focus(); })); row.append(b); };
      if (i > 0) act("same", t("Same thing as above"), async () => {
        // As they are now: a photo may have come since this was painted.
        const now = await drafts.list(), [a, b] = [mine[i - 1].id, d.id].map((id) => now.find((x) => x.id === id));
        if (a && b) { await drafts.keep(together(a, b, t, rules)); await drafts.drop(b.id); }
      });
      act("off", t("Remove"), async () => { await drafts.drop(d.id); heard.delete(d.more?.number); });
      li.append(top, row);
      return li;
    }));
    if (held) [...$("#quick-list").querySelectorAll("button")].find((b) => b.dataset.at === held)?.focus({ preventScroll: true });
    $("#quick-title").hidden = $("#quick-on").hidden = !mine.length || !!one;
    $("#quick-list").hidden = !!one;
    $("#quick-on").textContent = mine.length === 1 ? t("Go on with this thing") : t("Go on with these {n} things", { n: mine.length });
  }

  /** Back to where it was opened from. */
  function leave() { one = null; go("sell", true); }
  async function render() {
    const asked = one, signal = task.run("quick");
    one = asked;
    // Left without a number: the next one who opens the camera wants it for photos again.
    signal.addEventListener("abort", () => { if (one === asked) one = null; }, { once: true });
    eye = null;
    if (one) heard.clear(); else inLine(async () => { if (shows("quick")) try { await ctx.rest(); } finally { await paint(); } });
    $("#quick-list").hidden = !!one;
    missing(lost);
    $("#quick-title").tabIndex = -1;
    $("#quick-head").textContent = one ? t("Read its barcode") : t("With the camera");
    $("#quick-how").textContent = one ? t("Hold the stripes in front of the camera.") : t("One photo of each thing. If it has a barcode, hold that up first: it is read by itself.");
    $("#quick-word").textContent = ctx.asks() ? t("Your photos are looked at on this phone only. Only the number of a barcode goes to an open collection, to learn the name. It sees the address of your connection and nothing else about you.") : t("Your photos and numbers are looked at on this phone only.");
    $("#quick-shot").hidden = $("#quick-cam").hidden = true;
    say("");
    if (one) paint();
    try {
      const got = await (await eyes()).camera($("#quick-video"), code, signal);
      if (signal.aborted) return;
      eye = got;
      $("#quick-cam").hidden = false;
      $("#quick-shot").hidden = !!one;
    } catch (e) {
      if (signal.aborted) return;
      say(e?.name === "NotAllowedError" ? t("Without the camera: pick photos you have, or type the number.") : t("No camera here: pick photos you have, or type the number."));
    }
  }

  $("#quick-shot").addEventListener("click", async () => {
    const b = $("#quick-shot");
    if (!eye || b.disabled) return;
    b.disabled = true;
    try { picture(await eye.shot()); } catch { say(t("One of the photos could not be read.")); } finally { b.disabled = false; }
  });
  $("#quick-pick").addEventListener("change", async () => {
    const files = [...$("#quick-pick").files];
    $("#quick-pick").value = "";
    if (!one) { for (const f of files) picture(f); return; }
    // For the open form only the number on the photo is wanted.
    const asked = one;
    say(t("One moment …"));
    for (const f of files) { const n = await (await eyes()).seenOn(f, false).then((s) => s.number, () => null); if (one !== asked) return; if (n) return code(n, true); }
    say(t("There is no number to be read on it."));
  });
  $("#quick-type").addEventListener("submit", (e) => {
    e.preventDefault();
    const n = number($("#quick-number").value);
    if (!n) { say(t("That number does not fit. Look at it once more.")); return $("#quick-number").focus(); }
    $("#quick-number").value = "";
    code(n, true);
  });
  $("#quick-on").addEventListener("click", () => L.step($("#quick-on"), $("#quick-note"), async () => {
    await line;
    await Promise.race([Promise.all(finding), new Promise((r) => setTimeout(r, PATIENCE))]);
    // In line with the rest: nothing is put together while the form opens.
    const opens = line.then(() => ctx.through(ids));
    line = opens.catch(() => {});
    await opens;
  }));

  return {
    /** Opens the camera for one number: `then(found)` hears it, and its name if there is one. */
    readCode(then) { one = then; go("quick"); },
    /** The round is through. */
    taken() { ids = []; waits = null; heard.clear(); missing(0); },
    forget() { life++; ids = []; waits = one = null; heard.clear(); missing(0); $("#quick-list").replaceChildren(); eyes().then((m) => m.close()).catch(() => {}); },
    render: { quick: render },
  };
}

/** What a photo tells, bit by bit: `then({ number })`, `then({ title, … })`, `then({ near })`. */
export async function lookAt(file, then, { lookup, lang, look }) {
  const { number: n, near } = await (await import("./eyes.js")).seenOn(file, look);
  if (n) {
    await then({ number: n });
    const found = await lookup.find(n, lang).catch(() => null);
    if (found) return then(found);
  }
  const words = await near;
  if (words.length) await then({ near: words });
}
