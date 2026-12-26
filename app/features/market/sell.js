// SPDX-License-Identifier: AGPL-3.0-only
// Selling one thing, and the own shelf (ADR 0182; rule 45: fill the shop
// first). For somebody who is not technical: what is it, a photo, a price,
// where – everything else has a careful answer already, and nothing typed is
// lost: it is kept on the phone before anybody is asked (drafts.js).
//
// Task 2.91 (photo, barcode → the form filled in) comes in at
// `fillIn(partial, photos)` and the empty place #sell-start.
import { offerOf, formOf, parseCash, parseCents } from "./logic.js";

const DAY = 86400;
/** Days before the end of the list from which the shelf asks to be shown longer. */
const SOON = 14;

export function selling(ctx) {
  const { core, engine, look: L, home, drafts } = ctx;
  const { go, toast, words: W } = core;
  const t = W.t;
  const $ = (sel) => document.querySelector(sel);

  // ------------------------------------------------------------ the form

  /** { id, form, data } – `id`: of the offer or draft that is changed; `data`: its new photos. */
  let work = null, next = null, sure = false;
  const EMPTY = { kind: "thing", category: null, title: "", text: "", lang: W.lang, price: null, age: null, photos: [], country: "", place: "", post: [], way: "pick-up", gift: false, declared: false, keep: {} };
  const currencyOf = async (cc) => (await ctx.currency(cc)) ?? "EUR";

  async function begin(kind) {
    const gift = kind === "gift", last = L.json("last", {});
    const country = last.country || await home();
    const real = gift ? "thing" : kind;
    work = { id: null, data: [], form: { ...EMPTY, kind: real, gift, country, place: real === "thing" ? last.place ?? "" : "", way: gift ? "pick-up" : last.way ?? "pick-up", category: ctx.categories(real).at(-1)[0] } };
    await paintForm();
    $("#sell-name").focus();
  }
  /** For the helpers of task 2.91: puts what they found into the open form; what somebody typed stays. */
  function fillIn(found, photos = []) {
    if (!work) return;
    read();
    for (const [k, v] of Object.entries(found)) if (v !== undefined && (!work.form[k] || (k === "category" && !work.chosen))) work.form[k] = v;
    for (const { photo, data } of photos) { work.form.photos = [...work.form.photos, photo]; work.data.push({ sha256: photo.sha256, bytes: data }); }
    paintForm();
  }
  async function paintForm() {
    const w = work, f = w.form, thing = f.kind === "thing";
    $("#sell-kinds").hidden = true;
    $("#sell-form").hidden = false;
    $("#sell-title").textContent = w.id && w.old ? t("Change it") : f.gift ? t("Give something away") : thing ? t("Sell a thing") : f.kind === "service" ? t("Offer online help") : t("Change it");
    $("#sell-name").value = f.title;
    L.options($("#sell-category"), ctx.categories(f.kind).map(([v, name]) => [v, t(name)]), f.category);
    $("#sell-price-label").textContent = f.gift ? t("What would be nice in thanks, in {units}? Nobody has to.") : t("Price, in {units}");
    $("#sell-price").value = f.price ? L.amount(f.price) : f.gift ? "1" + W.decimal + "00" : "";
    $("#sell-local").value = "";
    $("#sell-hint").textContent = "";
    $("#sell-use").hidden = true;
    $("#sell-where").hidden = !thing;
    $("#sell-way-box").hidden = f.gift;
    $("#sell-text").value = f.text;
    $("#sell-text-label").textContent = f.gift ? t("When and where can it be picked up? What else should people know?") : f.kind === "service" ? t("What do you do, and how does it go?") : t("Tell more (if you like)");
    $("#sell-true-word").textContent = f.gift ? t("It is mine to give, I describe it truly, and it is nothing forbidden.") : t("It is mine to sell, I describe it truly, and it is nothing forbidden.");
    $("#sell-true").checked = false;
    $("#sell-doubt").hidden = true;
    $("#sell-note").textContent = $("#sell-photo-note").textContent = "";
    $("#sell-other").hidden = !!w.old;
    L.options($("#sell-way"), [["pick-up", t("Picks it up")], ["post", t("I send it")], ["both", t("Either")]], f.way);
    $("#sell-place").value = f.place;
    sure = false;
    photos();
    $("#sell-go").textContent = ctx.open() ? (w.old ? t("Change it on the shelf") : t("Put it on the shelf")) : t("Keep it until the market opens");
    $("#sell-keep").hidden = !ctx.open() || !!w.old;
    if (thing) L.options($("#sell-country"), L.countries(await ctx.countries()), f.country);
    if (work !== w) return;
    const to = (zone) => f.post.find((p) => p.to === zone)?.cash;
    const [own, world] = [to(f.country), to(null)];
    $("#sell-cash").value = own === undefined ? "" : L.amount(own);
    $("#sell-world").value = world === undefined ? "" : L.amount(world);
    where();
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
    $("#sell-advice").hidden = w.form.gift || !(await ctx.level(thing ? cc : await home()));
  }
  function photos() {
    const { form: f } = work, box = $("#sell-photos");
    box.replaceChildren(...f.photos.map((p, i) => {
      const data = work.data.find((d) => d.sha256 === p.sha256);
      const picture = data ? L.make("span", { className: "thumb" }, L.make("img", { alt: "", src: URL.createObjectURL(new Blob([data.bytes])) })) : L.picture(f, i);
      const off = L.make("button", { type: "button", className: "btn small", textContent: t("Remove") });
      off.setAttribute("aria-label", t("Remove photo {n}", { n: i + 1 }));
      off.addEventListener("click", () => { f.photos = f.photos.filter((x) => x !== p); photos(); $("#sell-photo").focus(); });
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
      } catch { bad = true; }
    }
    if (work !== w) return;
    photos();
    note.textContent = bad ? t("One of the photos could not be read.") : t("Where and when a photo was taken is not passed on.");
  });
  /** What stands on the screen, into the form. */
  function read() {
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
  $("#sell-category").addEventListener("change", () => { if (work) work.chosen = true; });
  $("#sell-country").addEventListener("change", where);
  $("#sell-way").addEventListener("change", where);
  $("#sell-other").addEventListener("click", () => { work = null; chooser(); $("#sell-title").focus(); });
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
  /** Into the phone's own store first: whatever fails afterwards, nothing has to be typed again. */
  async function keep() {
    const f = read(), w = work;
    w.id ??= newId();
    await drafts.keep({ id: w.id, at: Date.now(), form: f, data: w.data.filter((d) => f.photos.some((p) => p.sha256 === d.sha256)) });
    core.store.set("last", JSON.stringify({ ...L.json("last", {}), ...(f.kind === "thing" ? { country: f.country, place: f.place, ...(f.gift ? {} : { way: f.way }) } : {}) }));
  }
  /** Done with `w`; whoever began the next thing meanwhile stays at it. */
  const leave = (words, w) => { toast(words); if (work === w) { work = null; go("shelf", true); } };
  // What was missing is said once; whoever goes on writing sees it gone.
  $("#sell-form").addEventListener("input", () => { $("#sell-note").textContent = ""; });
  $("#sell-keep").addEventListener("click", () => L.step($("#sell-keep"), $("#sell-note"), async () => {
    if (!$("#sell-name").value.trim()) { $("#sell-name").focus(); return false; }
    const w = work;
    await keep();
    leave(t("Kept on this phone."), w);
  }));
  $("#sell-form").addEventListener("submit", async (ev) => {
    ev.preventDefault();
    const missing = lacks(read()), note = $("#sell-note");
    if (missing) { note.textContent = missing[1]; return $(missing[0]).focus(); }
    await L.step($("#sell-go"), note, async () => {
      const w = work;
      await keep();
      if (!ctx.open()) return leave(t("Kept on this phone. It goes on the shelf when the market is open."), w);
      const e = await engine(), offer = offerOf(w.form, w.id);
      const doubt = await e.lookOver(offer);
      if (doubt && !sure) {
        sure = true;
        $("#sell-doubt").hidden = false;
        $("#sell-doubt").textContent = t("„{words}“ sounds like something that cannot be offered here. If it is something else, press the button once more.", { words: doubt.words });
        return false;
      }
      await publish(e, [{ id: w.id, form: w.form, data: w.data }]);
      return leave(w.old ? t("Changed.") : w.form.gift ? t("On the shelf. Whoever comes by can take it.") : t("On the shelf."), w);
    });
  });
  /** Puts what was got ready on the shelf: one confirmation for all of it. */
  async function publish(e, list) {
    const how = await e.selling();
    if (how !== "freely") throw Object.assign(new Error(how), { code: how === "corner" ? "no-id" : how });
    const data = new Map(list.flatMap((d) => d.data.map((p) => [p.sha256, p.bytes])));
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
    if (removed) words.append(L.el("span", "when warn", t("Taken down by the team. Nobody sees it.")));
    if (sold.has(offer.id) && offer.kind === "thing") words.append(L.el("span", "when", t("Sold")));
    const more = L.el("div", "row");
    const add = (w, run) => { const b = button(w, run); b.setAttribute("aria-label", `${w}: ${offer.title}`); more.append(b); };
    const note = $("#shelf-note"), run = (job, done) => async (b) => { if (await L.step(b, note, job)) { toast(done); shelf(); } };
    const end = async () => { const e = await engine(); await e.end([offer.id, ...(await e.packagesWith(offer.id)).map((p) => p.offer.id)]); };
    if (!removed) add(t("Change"), () => edit(offer));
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
    const li = L.row({ offer: { ...offer, photos: [], post: offer.post ?? [], parts: [] } }, () => { next = { id: d.id, form: d.form, data: d.data }; go("sell"); }, d.form.price ? null : "–");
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
  $("#shelf-publish").addEventListener("click", async () => {
    const done = await L.step($("#shelf-publish"), $("#shelf-note"), async () => {
      const list = (await drafts.list()).filter(whole), e = await engine();
      // One that needs a second look goes back to its form; the rest goes on.
      const [good, look] = [[], []];
      for (const d of list) {
        try { (await e.lookOver(offerOf(d.form, d.id)) ? look : good).push(d); } catch (err) { if (!["field", "banned", "not-declared"].includes(err.code)) throw err; look.push(d); }
      }
      if (good.length) await publish(e, good);
      return { good, look };
    });
    if (!done) return;
    await shelf();
    $("#shelf-note").textContent = done.look.length ? t("Open these once more: {titles}", { titles: done.look.map((d) => d.form.title).join(", ") }) : "";
    if (done.good.length) toast(t("On the shelf."));
  });
  $("#shelf-renew").addEventListener("click", async () => { if (await L.step($("#shelf-renew"), $("#shelf-note"), async () => (await engine()).renew())) { toast(t("Shown longer.")); shelf(); } });
  $("#shelf-collect").addEventListener("click", async () => {
    const got = await L.step($("#shelf-collect"), $("#shelf-note"), async () => (await engine()).collect());
    if (got) { toast(t("{amount} {units} are yours.", { amount: L.amount(got.cents) })); shelf(); }
  });

  /** Opens an own offer in the form. */
  function edit(offer) {
    next = { id: offer.id, old: true, form: { ...formOf(offer) }, data: [] };
    go("sell");
  }
  return {
    edit,
    fillIn,
    forget() { work = next = null; turn++; $("#sell-form").reset(); $("#sell-photos").replaceChildren(); chooser(); $("#shelf-list").replaceChildren(); $("#shelf-drafts-list").replaceChildren(); },
    render: {
      sell() {
        if (next) { work = next; next = null; paintForm(); return; }
        if (work) return; // back from a step in between: as it was left
        chooser();
      },
      shelf,
    },
  };
}
