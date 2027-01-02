// SPDX-License-Identifier: AGPL-3.0-only
// Selling one thing, and the own shelf (ADR 0182; rule 45: fill the shop
// first). For somebody who is not technical: what is it, a photo, a price,
// where – everything else has a careful answer already, and nothing typed is
// lost: it is kept on the phone before anybody is asked (drafts.js).
//
// The camera (quick.js, ADR 0187) makes a draft of each thing; they go
// through this form one after the other (`through`), and what it found later
// comes in at `hear`.
import { offerOf, formOf, parseCash, parseCents } from "./logic.js";
import { NOTHING, add } from "./quick.js";
import { SOURCES, signed } from "./lookup.js";
import { STATES_OF_THINGS, THINGS, categoryOf, like, stateIn, withState } from "./things.js";

const DAY = 86400;
/** Days before the end of the list from which the shelf asks to be shown longer. */
const SOON = 14;
/** Prices one tap away, in whole units; any other is typed. */
const USUAL = [1, 2, 3, 5, 10, 20];
/** What would be nice in thanks for a gift, to begin with, in cents. */
const THANKS = 100;

export function selling(ctx) {
  const { core, engine, look: L, home, drafts } = ctx;
  const { go, toast, words: W } = core;
  const t = W.t;
  const $ = (sel) => document.querySelector(sel);

  // ------------------------------------------------------------ the form

  /** { id, form, data, more } – `id`: of the offer or draft that is changed; `data`: its new photos; `more`: what the camera found (quick.js). */
  let work = null, next = null, sure = false;
  /** The one whose words stand in the fields: until it is painted, the fields still speak of another. */
  let shown = null;
  /** Many things one after the other: { ids, at, declared, sure (looked at twice), left (kept for later) }. */
  let series = null, moving = false;
  const states = () => STATES_OF_THINGS.map((x) => t(x));
  const EMPTY = { kind: "thing", category: null, title: "", text: "", lang: W.lang, price: null, age: null, photos: [], country: "", place: "", post: [], way: "pick-up", gift: false, declared: false, keep: {} };
  const currencyOf = async (cc) => (await ctx.currency(cc)) ?? "EUR";

  /** An empty form with what was said last time: country, place, way. */
  async function blank(kind, gift) {
    const last = L.json("last", {}), thing = kind === "thing";
    return { ...EMPTY, kind, gift, country: last.country || await home(), place: thing ? last.place ?? "" : "", way: gift ? "pick-up" : last.way ?? "pick-up", category: ctx.categories(kind).at(-1)[0] };
  }
  async function begin(kind) {
    series = shelfOf = null;
    work = { id: null, data: [], more: { ...NOTHING }, form: await blank(kind === "gift" ? "thing" : kind, kind === "gift") };
    await paintForm();
    $("#sell-name").focus();
  }
  /** What the camera or a collection found about the open thing; what somebody typed or chose stays. */
  function hear(id, found) {
    if (!work || (id !== null && work.id !== id)) return false;
    read();
    work = Object.assign(work, add(work, found, t, ctx.rules));
    if (shown !== work) return true; // painted in a moment
    // Nothing moves under somebody's fingers: only what changed is painted.
    if (!$("#sell-name").value) $("#sell-name").value = work.form.title;
    if (!$("#sell-text").value) $("#sell-text").value = work.form.text;
    $("#sell-category").value = work.form.category;
    if (found.photo) photos();
    paintNear();
    paintFound();
    return true;
  }
  async function paintForm() {
    const w = work, thing = w.form.kind === "thing", countries = thing ? L.countries(await ctx.countries()) : [];
    if (work !== w) return;
    // From here on without a wait: what is found meanwhile finds all of it painted, or nothing.
    const f = w.form;
    $("#sell-kinds").hidden = true;
    $("#sell-form").hidden = false;
    $("#sell-title").textContent = w.id && w.old ? t("Change it") : f.gift ? t("Give something away") : thing ? t("Sell a thing") : f.kind === "service" ? t("Offer online help") : t("Change it");
    $("#sell-name").value = f.title;
    L.options($("#sell-category"), ctx.categories(f.kind).map(([v, name]) => [v, t(name)]), f.category);
    $("#sell-price-label").textContent = f.gift ? t("What would be nice in thanks, in {units}? Nobody has to.") : t("Price, in {units}");
    $("#sell-price").value = f.price ? L.amount(f.price) : f.gift ? L.amount(THANKS) : "";
    $("#sell-local").value = "";
    $("#sell-hint").textContent = "";
    $("#sell-use").hidden = true;
    $("#sell-where").hidden = !thing;
    // Said before: one line, to be opened by whoever wants it otherwise.
    $("#sell-where").open = !(f.country && (f.way === "post" ? f.post.length : f.way === "pick-up" && f.place.trim()));
    $("#sell-code").hidden = !thing || !!w.old || !!w.more.number;
    $("#sell-gift").hidden = !thing || !!w.old;
    for (const b of $("#sell-gift").children) b.setAttribute("aria-pressed", String(!!b.dataset.gift === f.gift));
    $("#sell-prices").hidden = f.gift || !thing;
    $("#sell-state-box").hidden = !thing;
    $("#sell-drop").hidden = !!w.old || !w.id;
    paintTurn();
    $("#sell-way-box").hidden = f.gift;
    $("#sell-text").value = f.text;
    $("#sell-text-label").textContent = f.gift ? t("When and where can it be picked up? What else should people know?") : f.kind === "service" ? t("What do you do, and how does it go?") : t("Tell more (if you like)");
    $("#sell-true-word").textContent = f.gift ? t("It is mine to give, I describe it truly, and it is nothing forbidden.") : t("It is mine to sell, I describe it truly, and it is nothing forbidden.");
    if (series) $("#sell-true-word").textContent = t("All these things are mine to sell or give, I describe them truly, and nothing of it is forbidden.");
    $("#sell-true").checked = !!series?.declared;
    $("#sell-doubt").hidden = true;
    $("#sell-note").textContent = $("#sell-photo-note").textContent = "";
    $("#sell-other").hidden = !!w.old;
    L.options($("#sell-way"), [["pick-up", t("Picks it up")], ["post", t("I send it")], ["both", t("Either")]], f.way);
    $("#sell-place").value = f.place;
    sure = false;
    photos();
    paintNear();
    paintFound();
    const more = series && series.at < series.ids.length - 1;
    $("#sell-go").textContent = more ? t("Next thing") : series && ctx.open() ? t("Put all on the shelf") : ctx.open() ? (w.old ? t("Change it on the shelf") : t("Put it on the shelf")) : t("Keep it until the market opens");
    $("#sell-keep").hidden = (!ctx.open() && !more) || !!w.old;
    if (thing) L.options($("#sell-country"), countries, f.country);
    const to = (zone) => f.post.find((p) => p.to === zone)?.cash;
    const [own, world] = [to(f.country), to(null)];
    $("#sell-cash").value = own === undefined ? "" : L.amount(own);
    $("#sell-world").value = world === undefined ? "" : L.amount(world);
    shown = w;
    where();
  }
  function paintTurn() {
    $("#sell-turn").hidden = !series || series.ids.length < 2;
    if (series) $("#sell-turn").textContent = t("Thing {n} of {all}", { n: series.at + 1, all: series.ids.length });
  }
  const chip = (words, run, pressed = null) => {
    const b = L.make("button", { type: "button", className: "btn small", textContent: words });
    if (pressed !== null) b.setAttribute("aria-pressed", String(pressed));
    b.addEventListener("click", run);
    return b;
  };
  /** Lays buttons to tap into their row. The same ones again: they stay, and so does the finger; others: whoever stands there with the keyboard stays in the row. */
  function lay(box, chips) {
    const words = (all) => [...all].map((b) => `${b.textContent} ${b.getAttribute("aria-pressed")}`).join("|");
    if (words(box.children) === words(chips)) return;
    const held = [...box.children].find((b) => b === document.activeElement)?.textContent;
    box.replaceChildren(...chips);
    if (held !== undefined) (chips.find((b) => b.textContent === held) ?? chips[0] ?? $("#sell-name")).focus({ preventScroll: true });
  }
  /** The category whose things are shown to be tapped; null: the categories, or what the photo looks like. */
  let shelfOf = null;
  /** Names to tap: what the photo looks like, what begins like the typed word, else category by category. */
  function paintNear() {
    const { form: f, more } = work, box = $("#sell-near"), typed = $("#sell-name").value.trim();
    const names = (list) => list.map(({ name, category }) => chip(name, () => named(name, category)));
    let chips = [];
    if (f.kind === "thing" && !work.old) {
      if (typed) chips = names(like(typed, t));
      else if (shelfOf) chips = [...names(THINGS[shelfOf].map((en) => ({ name: t(en), category: shelfOf }))), chip(t("Other kinds"), () => { shelfOf = null; paintNear(); box.firstChild?.focus(); })];
      else if (more.near.length && shelfOf === null) chips = [...names(more.near.map(([en, category]) => ({ name: t(en), category }))), chip(t("Something else"), () => { shelfOf = 0; paintNear(); box.firstChild?.focus(); })];
      else chips = ctx.categories("thing").map(([code, name]) => chip(t(name), () => { shelfOf = code; $("#sell-category").value = code; more.chosen = true; paintNear(); box.firstChild?.focus(); }));
    }
    lay(box, chips);
    box.hidden = !chips.length;
  }
  function named(name, category) {
    $("#sell-name").value = name;
    $("#sell-category").value = category;
    work.more.chosen = true;
    shelfOf = null;
    paintNear();
    $("#sell-note").textContent = "";
    $("#sell-name").focus({ preventScroll: true });
  }
  /** The state, the usual prices, and where the name comes from. */
  function paintFound() {
    const { form: f, more } = work, from = SOURCES[more.from?.source], now = stateIn($("#sell-text").value, states());
    lay($("#sell-state"), states().map((s) => chip(s, (e) => {
      const off = stateIn($("#sell-text").value, states()) === s;
      $("#sell-text").value = withState($("#sell-text").value, off ? "" : s, states());
      for (const b of $("#sell-state").children) b.setAttribute("aria-pressed", String(!off && b === e.currentTarget));
    }, s === now)));
    lay($("#sell-prices"), USUAL.map((n) => { const b = chip(String(n), () => { $("#sell-price").value = L.amount(n * 100); $("#sell-note").textContent = ""; }); b.setAttribute("aria-label", t("{amount} {units}", { amount: n })); return b; }));
    $("#sell-food").hidden = !more.food || f.kind !== "thing";
    $("#sell-source").hidden = !from;
    if (from) $("#sell-source").replaceChildren(t("The name comes from this open collection, and the offer will say so:"), " ", L.make("a", { href: from.page, target: "_blank", rel: "noopener noreferrer", textContent: from.name }), from.licence && ` (${from.licence})`);
  }
  /** What depends on the country and the way. */
  async function where() {
    const w = work;
    if (!w) return;
    const cc = $("#sell-country").value, way = w.form.gift ? "pick-up" : $("#sell-way").value, thing = w.form.kind === "thing";
    $("#sell-place-box").hidden = way === "post";
    $("#sell-post-box").hidden = way === "pick-up";
    const currency = L.currency(await currencyOf(thing ? cc : await home()));
    if (work !== w) return;
    $("#sell-local-label").textContent = t("What would you ask in {currency}?", { currency });
    $("#sell-cash-label").textContent = t("Postage inside the country, in {currency} (empty: nothing)", { currency });
    $("#sell-world-label").textContent = t("Postage to every other country, in {currency} (empty: not sent there)", { currency });
    $("#sell-fee").textContent = t("The buyer pays the postage straight to you. For packing and posting you get {amount} {units} on top.", { amount: L.amount(ctx.effortFee) });
    const place = way === "post" ? "" : $("#sell-place").value.trim();
    $("#sell-where-line").textContent = cc && (place || way === "post")
      ? [place, L.country(cc), way === "pick-up" ? t("Picks it up") : way === "post" ? t("I send it") : t("Either")].filter(Boolean).join(" · ") : t("Where is it, and how does it get to the buyer?");
    $("#sell-advice").hidden = w.form.gift || !(await ctx.level(thing ? cc : await home()));
  }
  function photos() {
    const { form: f } = work, box = $("#sell-photos");
    box.replaceChildren(...f.photos.map((p, i) => {
      const data = work.data.find((d) => d.sha256 === p.sha256);
      const picture = data ? L.make("span", { className: "thumb" }, L.make("img", { alt: "", src: URL.createObjectURL(new Blob([data.bytes])) })) : L.picture(f, i);
      const off = L.make("button", { type: "button", className: "btn small", textContent: t("Remove") });
      off.setAttribute("aria-label", t("Remove photo {n}", { n: i + 1 }));
      off.addEventListener("click", () => { work.form.photos = work.form.photos.filter((x) => x.sha256 !== p.sha256); photos(); $("#sell-photo").focus(); });
      return L.make("div", { className: "one" }, picture, off);
    }));
    $("#sell-photo-word").textContent = f.photos.length ? t("Add another photo") : t("Add a photo");
    $("#sell-photo-button").hidden = f.photos.length >= ctx.rules.photos;
  }
  $("#sell-photo").addEventListener("change", async () => {
    const input = $("#sell-photo"), files = [...input.files], w = work;
    input.value = "";
    if (!w || !files.length) return;
    const note = $("#sell-photo-note");
    note.textContent = t("One moment …");
    let bad = false;
    for (const file of files) {
      if (w.form.photos.length >= ctx.rules.photos) break;
      try {
        const { photo, data } = await (await engine()).addPhoto(file);
        if (w.form.photos.some((p) => p.sha256 === photo.sha256)) continue;
        w.form.photos = [...w.form.photos, photo];
        w.data.push({ sha256: photo.sha256, bytes: data });
        if (w.form.kind === "thing" && !w.old && !$("#sell-name").value.trim()) ctx.lookAt(file, (found) => { if (work === w) hear(w.id, found); });
      } catch { bad = true; }
    }
    if (work !== w) return;
    photos();
    note.textContent = bad ? t("One of the photos could not be read.") : t("Where and when a photo was taken is not passed on.");
  });
  /** What stands on the screen, into the form. */
  function read() {
    if (shown !== work) return work.form;
    const f = work.form, cc = f.kind === "thing" ? $("#sell-country").value : "";
    const cash = [[cc, parseCash($("#sell-cash").value)], [null, $("#sell-world").value.trim() ? parseCash($("#sell-world").value) : undefined]];
    // Other countries an offer names stay as they are: this form asks for two.
    const others = f.post.filter((p) => p.to !== null && p.to !== cc && p.to !== f.country);
    Object.assign(f, {
      title: $("#sell-name").value, text: $("#sell-text").value, category: Number($("#sell-category").value), price: parseCents($("#sell-price").value),
      way: f.gift ? "pick-up" : $("#sell-way").value, place: $("#sell-place").value, country: cc, declared: $("#sell-true").checked,
      post: [...cash.filter(([, n]) => n !== undefined).map(([to, n]) => ({ to, cash: n, currency: ctx.currencyNow(cc) })), ...others],
    });
    return f;
  }
  /** The first thing missing: [its field, words], or null. */
  function lacks(f) {
    if (!f.title.trim()) return ["#sell-name", t("Say what it is.")];
    if (!f.price) return ["#sell-price", t("Say a price above zero.")];
    if (f.kind === "thing" && !f.country) return ["#sell-country", t("Say in which country it is.")];
    if (f.kind === "thing" && f.way !== "post" && !f.place.trim()) return ["#sell-place", t("Say where it can be picked up.")];
    if (f.kind === "thing" && f.way !== "pick-up" && f.post.some((p) => p.cash === null)) return ["#sell-cash", t("Look at the postage once more.")];
    if (!f.declared) return ["#sell-true", t("Say first that you may offer it and that you describe it truly.")];
    return null;
  }
  $("#sell-kinds").addEventListener("click", (e) => { const kind = e.target.closest("[data-kind]")?.dataset.kind; if (kind) begin(kind); });
  $("#sell-category").addEventListener("change", () => { if (work) work.more.chosen = true; });
  $("#sell-country").addEventListener("change", where);
  $("#sell-way").addEventListener("change", where);
  $("#sell-place").addEventListener("change", where);
  $("#sell-name").addEventListener("input", () => {
    if (!work) return;
    paintNear();
    const guess = work.form.kind === "thing" && !work.more.chosen ? categoryOf($("#sell-name").value, t) : null;
    if (guess) $("#sell-category").value = guess;
  });
  $("#sell-text").addEventListener("change", () => { if (work) paintFound(); });
  $("#sell-true").addEventListener("change", () => { if (series) series.declared = $("#sell-true").checked; });
  $("#sell-gift").addEventListener("click", (e) => {
    const to = e.target.closest("[data-gift]");
    if (!to || !work) return;
    const f = read(), gift = !!to.dataset.gift;
    if (gift === f.gift) return;
    // The thanks proposed for a gift are no price, and the other way round.
    Object.assign(f, { gift, way: gift ? "pick-up" : L.json("last", {}).way ?? "pick-up", price: gift ? null : f.price === THANKS ? null : f.price });
    paintForm().then(() => $("#sell-true").checked = f.declared);
  });
  $("#sell-code").addEventListener("click", () => { const w = work; read(); ctx.readCode((found) => { if (work === w) hear(w.id, found); }); });
  $("#sell-other").addEventListener("click", () => { work = series = null; chooser(); $("#sell-title").focus(); });
  $("#sell-local").addEventListener("input", async () => {
    const text = $("#sell-local").value, w = work;
    const cc = w.form.kind === "thing" ? $("#sell-country").value : await home();
    const n = text.trim() ? await (await engine()).recommend(cc, text).catch(() => null) : null;
    if (work !== w || text !== $("#sell-local").value) return;
    $("#sell-use").hidden = !n;
    $("#sell-use").dataset.cents = n ?? "";
    $("#sell-use").textContent = n ? t("Ask for {amount} {units}", { amount: L.amount(n) }) : "";
    $("#sell-hint").textContent = n ? t("Only a recommendation: people everywhere pay about the same share of what they have. The price is up to you.") : "";
  });
  $("#sell-use").addEventListener("click", () => { $("#sell-price").value = L.amount(Number($("#sell-use").dataset.cents)); $("#sell-price").focus(); });

  const newId = () => [...crypto.getRandomValues(new Uint8Array(32))].map((b) => b.toString(16).padStart(2, "0")).join("");
  /** What stands in the form as a draft. Whoever keeps the name of a collection names the collection. */
  function draftOf(w) {
    const f = read();
    f.text = signed(f.text, f.title, w.more.from, ctx.rules.textChars);
    return { id: w.id, at: w.at ?? Date.now(), more: w.more, form: f, data: w.data.filter((d) => f.photos.some((p) => p.sha256 === d.sha256)) };
  }
  /** Into the phone's own store first: whatever fails afterwards, nothing has to be typed again. */
  async function keep() {
    const w = work;
    w.id ??= newId();
    // Looked at by its seller: nothing found later changes it any more (quick.js `put`).
    w.more.seen = true;
    const d = draftOf(w), f = d.form;
    await drafts.keep(d);
    core.store.set("last", JSON.stringify({ ...L.json("last", {}), ...(f.kind === "thing" ? { country: f.country, place: f.place || L.json("last", {}).place, ...(f.gift ? {} : { way: f.way }) } : {}) }));
  }
  /** Done with `w`; whoever began the next thing meanwhile stays at it. */
  const leave = (words, w) => { toast(words); if (work === w) { work = null; go("shelf", true); } };
  // What was missing is said once; whoever goes on writing sees it gone.
  $("#sell-form").addEventListener("input", () => { $("#sell-note").textContent = ""; });
  $("#sell-keep").addEventListener("click", () => L.step($("#sell-keep"), $("#sell-note"), async () => {
    // A photo alone is worth keeping too.
    if (!$("#sell-name").value.trim() && !work.form.photos.length) { $("#sell-name").focus(); return false; }
    const w = work;
    await keep();
    if (series) { series.left.add(w.id); return onward(w); }
    leave(t("Kept on this phone."), w);
  }));
  let twice = null;
  $("#sell-drop").addEventListener("click", () => {
    const w = work;
    if (twice !== w) { twice = w; $("#sell-note").textContent = t("Its photo and words go, for good. Press once more."); return; }
    return L.step($("#sell-drop"), $("#sell-note"), async () => {
      await drafts.drop(w.id);
      if (series) { series.left.add(w.id); return onward(w); }
      leave(t("Thrown away."), w);
    });
  });
  /** Back at the camera: what stands in the form goes to its draft, which is the only one from then on. */
  async function rest() {
    const w = work, s = series;
    if (!w?.id || w.old) return;
    const now = draftOf(w);
    work = series = null;
    try { await drafts.change(w.id, () => now); } catch (e) {
      // No room on the phone: it stays in the form.
      if (!work) [work, series] = [w, s];
      throw e;
    }
    if (!work) chooser();
  }

  /** A draft as it goes into the form: where it is, as said for the thing before, if it was got ready without that. */
  function opened(d) {
    const { country = "", place = "", way } = L.json("last", {}), f = d.form, bare = f.kind === "thing" && !f.place && !f.post.length;
    return { more: { ...NOTHING }, ...d, form: bare ? { ...f, country: country || f.country, place, way: f.gift ? "pick-up" : way ?? f.way } : f };
  }
  /** The next thing of the series, or the end of it: one confirmation for all. */
  async function onward(w) {
    if (work !== w || !series || moving) return;
    moving = true;
    try { await following(); } finally { moving = false; }
  }
  async function following() {
    const all = await drafts.list();
    if (!series) return;
    for (series.at++; series.at < series.ids.length; series.at++) {
      const d = all.find((x) => x.id === series.ids[series.at]);
      if (!d) continue;
      work = opened(d);
      shelfOf = null;
      await paintForm();
      window.scrollTo(0, 0);
      $("#sell-title").tabIndex = -1;
      $("#sell-title").focus({ preventScroll: true });
      return;
    }
    const s = series, list = all.filter((d) => s.ids.includes(d.id) && !s.left.has(d.id));
    series = work = null;
    ctx.taken();
    if (!list.length || !ctx.open()) { toast(list.length ? t("Kept on this phone. They go on the shelf when the market is open.") : t("Kept on this phone.")); return go("shelf", true); }
    go("shelf", true);
    // The form is done with them: the next round may begin while they go.
    putAll(list, s.sure);
  }
  /** Goes through these drafts, beginning with the first that lacks something. */
  async function through(ids) {
    const all = await drafts.list(), there = ids.map((id) => all.find((d) => d.id === id)).filter(Boolean);
    if (!there.length) return;
    series = { ids: there.map((d) => d.id), at: 0, declared: false, sure: new Set(), left: new Set() };
    next = opened(there[0]);
    go("sell");
  }
  $("#sell-form").addEventListener("submit", async (ev) => {
    ev.preventDefault();
    const missing = lacks(read()), note = $("#sell-note");
    if (missing) {
      note.textContent = missing[1];
      const folded = $(missing[0]).closest("details");
      if (folded) folded.open = true;
      return $(missing[0]).focus();
    }
    await L.step($("#sell-go"), note, async () => {
      const w = work;
      await keep();
      if (!ctx.open()) return series ? onward(w) : leave(t("Kept on this phone. It goes on the shelf when the market is open."), w);
      // As it was confirmed, whatever is still found out about it.
      const e = await engine(), form = { ...w.form }, offer = offerOf(form, w.id);
      const doubt = await e.lookOver(offer);
      if (work !== w) return false;
      if (doubt && !sure) {
        sure = true;
        $("#sell-doubt").hidden = false;
        $("#sell-doubt").textContent = t("„{words}“ sounds like something that cannot be offered here. If it is something else, press the button once more.", { words: doubt.words });
        return false;
      }
      if (series) { if (doubt) series.sure.add(w.id); return onward(w); }
      await publish(e, [{ id: w.id, form, data: w.data }]);
      return leave(w.old ? t("Changed.") : w.form.gift ? t("On the shelf. Whoever comes by can take it.") : t("On the shelf."), w);
    });
  });
  /** Puts what was got ready on the shelf: one confirmation for all of it. */
  async function publish(e, list) {
    const how = await e.selling();
    if (how !== "freely") throw Object.assign(new Error(how), { code: how === "corner" ? "no-id" : how });
    const data = new Map(list.flatMap((d) => d.data.filter((p) => d.form.photos.some((x) => x.sha256 === p.sha256)).map((p) => [p.sha256, p.bytes])));
    await e.publish(list.map((d) => offerOf(d.form, d.id)), [...data.values()]);
    await drafts.drop(...list.map((d) => d.id));
    ctx.active();
  }
  function chooser() {
    $("#sell-kinds").hidden = false;
    $("#sell-form").hidden = true;
    $("#sell-title").textContent = t("Sell or give something");
  }

  // ------------------------------------------------------------ the shelf

  const button = (words, run) => { const b = L.make("button", { type: "button", className: "btn small", textContent: words }); b.addEventListener("click", () => run(b)); return b; };
  let turn = 0;
  function ownRow(o, { sold, corner, selling: how }) {
    const { offer, removed } = o, li = L.el("li"), words = L.el("span", "words"), tags = L.el("span", "when", L.line(offer));
    words.append(L.el("span", "name", offer.title), tags);
    if (removed) words.append(L.el("span", "when warn", removed === "board" ? t("Taken down by those who decide. Nobody sees it. You can change it.") : t("Taken down by the team. Nobody sees it.")));
    if (sold.has(offer.id) && offer.kind === "thing") words.append(L.el("span", "when", t("Sold")));
    const more = L.el("div", "row");
    const add = (w, run) => { const b = button(w, run); b.setAttribute("aria-label", `${w}: ${offer.title}`); more.append(b); };
    const note = $("#shelf-note"), run = (job, done) => async (b) => { if (await L.step(b, note, job)) { toast(done); shelf(); } };
    const end = async () => { const e = await engine(); await e.end([offer.id, ...(await e.packagesWith(offer.id)).map((p) => p.offer.id)]); };
    // A decision is about the offer as it was; a changed one is another.
    if (!removed || removed === "board") add(t("Change"), () => edit(offer));
    // Things may go to somebody for nothing any time: one tap, and it is off the shelf.
    if (offer.kind === "thing") add(t("Given away"), run(end, t("Taken down. Thank you for giving.")));
    add(t("Take down"), run(end, t("Taken down.")));
    if (offer.kind === "work" && offer.work && !offer.parts.length && !offer.ticket && how === "freely") {
      if (offer.corner) add(t("Out of the 1-cent corner"), run(async () => (await engine()).outOf([offer.id]), t("Out of the corner.")));
      else if (corner?.free && offer.price <= corner.free * corner.step) add(t("Into the 1-cent corner"), run(async () => (await engine()).enter([offer.id]), t("In the corner.")));
    }
    const top = L.el("div", "top");
    top.append(L.picture(offer), words, L.el("span", "c", L.price(offer)));
    li.append(top, more);
    li.lang = offer.lang;
    more.lang = W.lang;
    return li;
  }
  function draftRow(d) {
    const offer = offerOf(d.form, d.id), first = d.data[0];
    const li = L.row({ offer: { ...offer, photos: [], post: offer.post ?? [], parts: [] } }, () => { series = null; next = opened(d); go("sell"); }, d.form.price ? null : "–");
    if (first) li.querySelector(".thumb").replaceChildren(L.make("img", { alt: "", src: URL.createObjectURL(new Blob([first.bytes])) }));
    li.querySelector(".name").textContent = d.form.title.trim() || t("No name yet");
    return li;
  }
  const whole = (d) => !lacks({ ...d.form, title: d.form.title ?? "" });
  async function shelf() {
    const mine = ++turn, note = $("#shelf-note"), here = () => mine === turn;
    note.textContent = t("One moment …");
    const kept = await drafts.list().catch(() => []);
    if (!here()) return;
    const ready = kept.filter(whole);
    $("#shelf-drafts").hidden = !kept.length;
    $("#shelf-drafts-title").textContent = t("Got ready on this phone");
    $("#shelf-drafts-text").textContent = !ctx.open() ? t("They go on the shelf when the market is open.") : ready.length < kept.length ? t("Some still lack something: open them.") : "";
    $("#shelf-drafts-list").replaceChildren(...kept.map(draftRow));
    $("#shelf-publish").hidden = !ctx.open() || !ready.length;
    const lacking = kept.filter((d) => !whole(d)).map((d) => d.id).reverse();
    $("#shelf-through").hidden = !lacking.length;
    $("#shelf-through").onclick = () => through(lacking);
    try {
      const e = await engine();
      const [own, corner, until, all] = await Promise.all([e.own(), e.corner().catch(() => null), e.until().catch(() => undefined), e.sales().catch(() => [])]);
      if (!here()) return;
      const sold = new Set(all.filter((s) => s.mine === "sold" && s.stage !== "refunded").map((s) => s.item));
      $("#shelf-list").replaceChildren(...own.map((o) => ownRow(o, { sold, corner, selling: corner?.selling })));
      note.textContent = own.length || kept.length ? "" : t("Nothing here yet.");
      const end = until === undefined ? null : until * DAY, soon = own.length > 0 && end !== null && end - Date.now() / 1000 < SOON * DAY;
      $("#shelf-until").hidden = !soon;
      if (soon) $("#shelf-until-text").textContent = t("Your things are shown until {day}.", { day: L.day(end) });
      const w = corner?.waiting;
      $("#shelf-waiting").hidden = !w?.cents;
      if (w?.cents) {
        $("#shelf-waiting-title").textContent = t("{amount} {units} wait for you", { amount: L.amount(w.cents) });
        $("#shelf-waiting-text").textContent = w.until ? t("They come to you once you have shown an ID. From {day} on they go back to the buyers.", { day: L.day(w.until) }) : t("You have shown your ID: they are yours.");
        $("#shelf-collect").hidden = !!w.until;
      }
      $("#shelf-packages").hidden = own.filter((o) => o.offer.work && !o.offer.ticket && !o.offer.parts.length).length < 2;
    } catch (err) {
      if (here()) note.textContent = kept.length && !ctx.open() ? "" : L.plain(err) ?? "";
    }
  }
  /** All of these on the shelf at once. `sure`: those whose words were looked at twice already. */
  async function putAll(list, sure = new Set()) {
    const done = await L.step($("#shelf-publish"), $("#shelf-note"), async () => {
      const e = await engine();
      // One that needs a second look goes back to its form; the rest goes on.
      const [good, look] = [[], []];
      for (const d of list) {
        try { (await e.lookOver(offerOf(d.form, d.id)) && !sure.has(d.id) ? look : good).push(d); } catch (err) { if (!["field", "banned", "not-in-country", "not-declared"].includes(err.code)) throw err; look.push(d); }
      }
      if (good.length) await publish(e, good);
      return { good, look };
    });
    // The shelf painted meanwhile must not wipe away why it did not work.
    if (!done) { const why = $("#shelf-note").textContent; await shelf(); $("#shelf-note").textContent = why; return; }
    await shelf();
    $("#shelf-note").textContent = done.look.length ? t("Open these once more: {titles}", { titles: done.look.map((d) => d.form.title).join(", ") }) : "";
    if (done.good.length) toast(t("On the shelf."));
  }
  $("#shelf-publish").addEventListener("click", async () => putAll((await drafts.list().catch(() => [])).filter(whole)));
  $("#shelf-renew").addEventListener("click", async () => { if (await L.step($("#shelf-renew"), $("#shelf-note"), async () => (await engine()).renew())) { toast(t("Shown longer.")); shelf(); } });
  $("#shelf-collect").addEventListener("click", async () => {
    const got = await L.step($("#shelf-collect"), $("#shelf-note"), async () => (await engine()).collect());
    if (got) { toast(t("{amount} {units} are yours.", { amount: L.amount(got.cents) })); shelf(); }
  });

  /** Opens an own offer in the form. */
  function edit(offer) {
    series = null;
    next = { id: offer.id, old: true, form: { ...formOf(offer) }, data: [], more: { ...NOTHING } };
    go("sell");
  }
  return {
    edit,
    blank,
    hear,
    through,
    rest,
    forget() { work = next = series = null; turn++; $("#sell-form").reset(); $("#sell-photos").replaceChildren(); chooser(); $("#shelf-list").replaceChildren(); $("#shelf-drafts-list").replaceChildren(); },
    render: {
      sell() {
        if (next) { work = next; next = null; shelfOf = null; paintForm(); return; }
        if (work) return; // back from a step in between: as it was left
        chooser();
      },
      shelf,
    },
  };
}
