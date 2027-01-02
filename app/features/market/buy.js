// SPDX-License-Identifier: AGPL-3.0-only
// Looking and buying (ADR 0182): the front of the room, the search, an
// offer, the purchase and what becomes of it. The engine (market.js, or
// play.js in the demo) does the work; here it is shown and asked for.
//
// Everybody may look, also without an account. While the market is closed
// everything is there and the button says „opens later" (the core's lock).
import { can, ESCROW, linkIn, parseCents, SURE } from "./logic.js";
import { DOORS, NONE, STAGES } from "./names.js";
import { shown } from "./shown.js";

/** Offers on the front of the room, and rows of one page of the search. */
const FRONT = 6, PAGE = 20;
const KINDS = ["thing", "work", "service"];

export function buying(ctx) {
  const { core, engine, look: L, home, changed } = ctx;
  const { go, toast, bus, ui, words: W, account } = core;
  const t = W.t;
  const $ = (sel) => document.querySelector(sel);
  /** What an answer is worth that comes when another screen is open: nothing. */
  const still = (name) => core.shows(name) !== "";
  const lockOf = (e) => (e.isOpen() ? "buy" : "closed");

  let found = null; // the offer that is open: { seller, hash, offer, way }
  let sale = null; // the purchase or sale that is open: { order, number, stage, mine, … }

  // ------------------------------------------------------------ the front of the room

  const doorTo = (what) => { ask = { ...EMPTY, kind: what }; go("search"); };
  $("#market-kinds").replaceChildren(...DOORS.map(([what, name]) => ui.button(t(name), false, () => doorTo(what))));
  for (const b of $("#market-kinds").children) b.classList.add("small");
  $("#market-find").addEventListener("submit", (e) => {
    e.preventDefault();
    ask = { ...EMPTY, words: $("#market-words").value.trim() };
    go("search");
  });
  $("#market-all").addEventListener("click", () => doorTo(""));

  /** Without what was reported from this phone. */
  const unreported = async (list) => {
    const gone = await ctx.hidden();
    return gone ? list.filter((f) => !gone.has(`offer:${f.seller}/${f.offer.id}`)) : list;
  };
  function drawFront(e, { total, found: list }, all = list) {
    $("#market-closed").hidden = e.isOpen();
    $("#market-demo").hidden = !e.isPlay;
    $("#market-new").replaceChildren(...list.map((f) => L.row(f, openOffer)));
    $("#market-all").hidden = total <= all.length;
    $("#market-title").hidden = !total;
    $("#market-note").textContent = total ? "" : e.isOpen() ? t("Nothing on the shelf yet. The first one could be yours.") : t("Nothing on the shelf yet.");
  }
  const newest = (e) => e.find({ sort: "newest", count: FRONT });
  let rounds = 0;
  async function front() {
    $("#market-note").textContent = $("#market-new").children.length ? "" : t("One moment …");
    try {
      const e = await engine();
      const first = await newest(e);
      const shownFirst = await unreported(first.found);
      if (still("market")) drawFront(e, { total: first.total, found: shownFirst }, first.found);
      changed(first.total);
      // What is new at the hosts, at most once a minute.
      if (Date.now() - rounds < 60000) return;
      rounds = Date.now();
      await e.round();
      const now = await newest(e);
      changed(now.total);
      const shownNow = await unreported(now.found);
      if (still("market")) drawFront(e, { total: now.total, found: shownNow }, now.found);
    } catch (err) {
      rounds = 0;
      if (!still("market")) return;
      $("#market-closed").hidden = ctx.open();
      $("#market-title").hidden = !$("#market-new").children.length;
      $("#market-note").textContent = L.plain(err) ?? "";
    }
  }

  // ------------------------------------------------------------ the search

  const EMPTY = Object.freeze({ words: "", kind: "", category: "", country: "", near: "", max: "", sort: "best", seller: null });
  let ask = { ...EMPTY }, shown = 0, turn = 0;
  const shuffle = crypto.getRandomValues(new Uint32Array(1))[0];
  function question(from, count) {
    const { words, kind, category, country, near, max, sort, seller } = ask;
    return {
      words, sort, shuffle, from, count,
      ...(KINDS.includes(kind) ? { kind } : kind ? { [kind]: true } : {}),
      ...(category ? { categories: [Number(category)] } : {}),
      ...(country ? { country } : {}), ...(near ? { near } : {}), ...(seller ? { seller } : {}),
      ...(parseCents(max) ? { max: parseCents(max) } : {}),
    };
  }
  async function form() {
    L.options($("#search-kind"), [["", t("Everything")], ...DOORS.map(([v, name]) => [v, t(name)])], ask.kind);
    const kind = KINDS.includes(ask.kind) ? ask.kind : ask.kind === "gifts" ? "thing" : ask.kind ? "work" : null;
    const all = (kind ? [kind] : KINDS).flatMap((k) => ctx.categories(k)).map(([v, name]) => [v, t(name)]);
    if (!all.some(([v]) => String(v) === ask.category)) ask.category = "";
    L.options($("#search-category"), [["", t("All categories")], ...all], ask.category);
    L.options($("#search-sort"), [["best", t("What fits best")], ["newest", t("Newest first")], ["cheapest", t("Cheapest first")], ["dearest", t("Dearest first")]], ask.sort);
    $("#search-words").value = ask.words;
    $("#search-near").value = ask.near;
    $("#search-max").value = ask.max;
    $("#search-seller").hidden = !ask.seller;
    L.options($("#search-country"), [["", t("Anywhere")], ...L.countries(await ctx.countries())], ask.country);
  }
  async function search(more = false) {
    const mine = ++turn;
    if (!more) shown = 0;
    try {
      const e = await engine();
      const { total, found: list } = await e.find(question(shown, PAGE));
      const showing = await unreported(list);
      if (mine !== turn) return;
      const rows = showing.map((f) => L.row(f, openOffer));
      if (more) $("#search-list").append(...rows); else $("#search-list").replaceChildren(...rows);
      shown += list.length;
      $("#search-count").textContent = !total ? t("Nothing found.") : total === 1 ? t("1 offer") : t("{n} offers", { n: total });
      $("#search-next").hidden = shown >= total;
      if (more) rows[0]?.firstElementChild.focus();
    } catch (err) {
      if (mine === turn) $("#search-count").textContent = L.plain(err) ?? "";
    }
  }
  const narrowed = () => {
    ask = { ...ask, words: $("#search-words").value.trim(), kind: $("#search-kind").value, category: $("#search-category").value, country: $("#search-country").value,
      near: $("#search-near").value.trim(), max: $("#search-max").value, sort: $("#search-sort").value };
    form();
    search();
  };
  $("#search-find").addEventListener("submit", (e) => { e.preventDefault(); narrowed(); });
  $("#search-more").addEventListener("change", narrowed);
  $("#search-next").addEventListener("click", () => search(true));
  $("#search-everybody").addEventListener("click", () => { ask.seller = null; form(); search(); });

  // ------------------------------------------------------------ an offer

  function openOffer(f) {
    found = f;
    if (core.shows("offer") === "on") paintOffer(); else go("offer");
  }
  const isMine = (f) => ctx.me() !== null && f.seller === ctx.me();
  const post = (offer, cc) => offer.post.find((p) => p.to === cc) ?? offer.post.find((p) => p.to === null);
  function ways(offer) {
    const out = [];
    if (offer.pickUp) out.push([t("Picked up"), [offer.place, L.country(offer.country)].filter(Boolean).join(", ")]);
    for (const p of offer.post) out.push([p.to ? t("By post to {country}", { country: L.country(p.to) }) : t("By post to every other country"), p.cash ? t("{amount} postage, straight to the seller", { amount: L.cash(p.cash, p.currency) }) : t("postage is on the seller")]);
    if (offer.kind === "work") out.push([t("On your phone"), offer.work || offer.parts.length ? t("The key comes from the seller’s phone, as soon as it is on.") : t("The seller sends you where to get it.")]);
    if (offer.kind === "service") out.push([t("Online"), ""]);
    return out;
  }
  async function paintOffer() {
    const f = found, { offer } = f;
    window.scrollTo(0, 0);
    $("#offer-title").textContent = offer.title;
    $("#offer-text").textContent = offer.text;
    $("#offer-text").lang = $("#offer-title").lang = offer.lang;
    $("#offer-text").hidden = !offer.text;
    $("#offer-photos").replaceChildren(...(offer.photos.length ? offer.photos : [null]).map((_, i) => L.picture(offer, i)));
    $("#offer-price").replaceChildren(L.el("span", "", offer.gift ? t("Free") : L.amount(offer.price)), L.el("small", "", offer.gift ? t("{units} are welcome") : W.units));
    $("#offer-line").textContent = L.line(offer);
    $("#offer-ways").replaceChildren(...ways(offer).map(([way, more]) => { const li = L.el("li"), words = L.el("span", "", way); if (more) words.append(L.el("span", "when", more)); li.append(words); return li; }));
    $("#offer-local").textContent = "";
    $("#offer-note").textContent = "";
    quiet();
    $("#offer-sample-note").textContent = "";
    $("#offer-had").hidden = true;
    $("#offer-sample").hidden = !offer.sample;
    $("#offer-parts").hidden = true;
    const own = isMine(f), buy = $("#offer-buy");
    $("#offer-who").textContent = own ? t("This is yours.") : offer.corner ? t("Somebody in the 1-cent corner. Sellers there may not have shown an ID yet; their earnings wait until they do.") : t("A verified person. Names are not shown in the market.");
    $("#offer-hide").hidden = own;
    $("#offer-reported").hidden = true;
    ctx.reportMenu("offer", null);
    ctx.hidden().then((gone) => {
      if (found !== f || !gone || own) return;
      const reported = gone.has(`offer:${f.seller}/${offer.id}`);
      $("#offer-reported").hidden = !reported;
      ctx.reportMenu("offer", reported ? null : () => ({ kind: "offer", seller: f.seller, id: offer.id, seen: f.hash, title: offer.title, then: "market" }));
    });
    buy.hidden = false;
    delete buy.dataset.go;
    buy.textContent = own ? t("Change it") : offer.gift ? t("Say thanks with {units}") : t("Buy for {amount} {units}", { amount: L.amount(offer.price) });
    if (own) ui.lock(buy, null);
    try {
      const e = await engine();
      if (found !== f) return;
      ui.lock(buy, own ? null : offer.gift ? "pay" : lockOf(e));
      if (offer.gift) $("#offer-note").textContent = t("Whoever comes by may simply take it. If you like, thank the giver: about {amount} {units} would be nice.", { amount: L.amount(offer.price) });
      ctx.local(offer.price).then((text) => { if (found === f && !offer.gift) $("#offer-local").textContent = text; });
      if (offer.parts.length) {
        const { works, alone } = await e.inside(f);
        if (found !== f) return;
        $("#offer-parts").hidden = !works.length;
        $("#offer-parts-title").textContent = alone > offer.price ? t("In the package (one by one: {amount} {units})", { amount: L.amount(alone) }) : t("In the package");
        $("#offer-parts-list").replaceChildren(...(await unreported(works)).map((w) => L.row(w, openOffer)));
      }
      if (offer.work && !offer.ticket || offer.parts.length) had(e, f);
      if (offer.ticket) $("#offer-note").textContent = t("The time starts with the first song and runs on by the clock, also in a pause.");
    } catch (err) { if (found === f) $("#offer-note").textContent = L.plain(err) ?? ""; }
  }
  /** What somebody has already they need not buy again. */
  async function had(e, f) {
    if (!account.exists() || isMine(f)) return;
    const { parts } = f.offer, mine = await e.has(parts.length ? parts : [f.offer.id]).catch(() => []);
    if (found !== f || !mine.length) return;
    $("#offer-had").textContent = !parts.length || mine.length === parts.length ? t("You have this already. It is in your library.") : mine.length === 1 ? t("You have one of these already.") : t("You have {n} of these already.", { n: mine.length });
    $("#offer-had").hidden = false;
  }
  // A free sample is a stranger's file: looked at by the safety check first
  // (engine.sample, ADR 0161), then shown as what it is, never as a page (shown.js).
  $("#offer-listen").addEventListener("click", async () => {
    const f = found;
    await L.step($("#offer-listen"), $("#offer-sample-note"), async () => {
      const now = await shown(L, t, await (await engine()).sample(f), { label: t("Free sample"), lang: f.offer.lang, store: core.store });
      if (found !== f || !still("offer")) return now.close();
      quiet();
      taste = now;
      $("#offer-shown").replaceChildren(now.el);
    }, t("Fetching the sample and looking whether it is safe …"));
  });
  /** Whoever leaves the offer hears no more of it. */
  let taste = null;
  function quiet() {
    taste?.close();
    taste = null;
  }
  addEventListener("hashchange", () => { if (location.hash !== "#offer") quiet(); });
  $("#offer-more").addEventListener("click", () => { ask = { ...EMPTY, seller: found.seller, sort: "newest" }; go("search"); });
  $("#offer-hide").addEventListener("click", async () => {
    try { (await engine()).hide(found.seller); } catch (e) { return void L.say(e); }
    toast(t("You do not see this seller any more."));
    go("market", true);
  });
  $("#offer-buy").addEventListener("click", async () => {
    if (!found) return;
    const f = found;
    if (isMine(found)) return ctx.edit(found.offer);
    if (!found.offer.gift) return go("buy");
    // What the law bans where the thing is, is not taken for nothing either (ADR 0194).
    if (ctx.rules.countries.length) {
      const no = await engine().then((e) => e.cost(f, "pick-up")).then(() => null, (e) => e);
      if (no?.code === "not-in-country") return void L.say(no);
      if (found !== f) return;
    }
    // Thanks are a payment like any other: kudos, no sale (rule 45).
    bus.emit("wallet.give", { name: t("the giver"), account: found.seller, kind: "kudos", cents: found.offer.price });
  });

  // ------------------------------------------------------------ buying

  let cost = null, paying = false;
  const wayNow = () => $("#buy-way").value;
  async function sums() {
    const f = found, way = wayNow(), { offer } = f, cc = $("#buy-country").value;
    $("#buy-post").hidden = way !== "shipping";
    cost = null;
    $("#buy-go").disabled = true;
    try {
      const e = await engine(), all = await e.cost(f, way, way === "shipping" ? cc : null);
      if (found !== f || way !== wayNow() || cc !== $("#buy-country").value) return;
      cost = all;
      const line = (text, n, cls = "") => { const li = L.el("li", cls); li.append(L.el("span", "", text), L.el("span", "c", L.amount(n))); return li; };
      const fee = all - offer.price;
      $("#buy-sums").replaceChildren(...(fee ? [line(offer.title, offer.price), line(t("For packing and posting"), fee)] : []), line(t("Together, in {units}"), all, "total"));
      const p = way === "shipping" ? post(offer, cc) : null;
      $("#buy-cash").hidden = way !== "shipping" || !(p?.cash || !p);
      $("#buy-cash").textContent = !p ? t("This seller does not send there.") : t("Besides that {amount} for the postage, in money: you pay it to the seller, not here.", { amount: L.cash(p.cash, p.currency) });
      $("#buy-until").textContent = way === "pick-up" ? t("Say „Received“ when it is in your hands.")
        : t("Not sent within {n} days: you can take your {units} back. Once it is sent you have {m} days to say that something is wrong; then the seller is paid.", { n: ESCROW.sendWithinDays, m: ESCROW.releaseDays[way] });
      $("#buy-go").textContent = t("Buy for {amount} {units}", { amount: L.amount(all) });
      $("#buy-go").disabled = paying || (way === "shipping" && !p);
      ui.lock($("#buy-go"), lockOf(e));
    } catch (e) {
      if (found !== f || way !== wayNow() || cc !== $("#buy-country").value) return;
      $("#buy-sums").replaceChildren();
      $("#buy-cash").hidden = true;
      $("#buy-until").textContent = "";
      $("#buy-note").textContent = L.plain(e) ?? "";
    }
  }
  async function paintBuy() {
    const f = found, { offer } = f;
    cost = null;
    $("#buy-go").disabled = true;
    $("#buy-sums").replaceChildren();
    $("#buy-title").textContent = offer.title;
    $("#buy-go").textContent = t("Buy");
    $("#buy-note").textContent = "";
    $("#buy-word").value = "";
    const can = [...(offer.kind === "thing" ? [] : [["digital", t("Online")]]), ...(offer.pickUp ? [["pick-up", t("I pick it up in {place}", { place: offer.place })]] : []), ...(offer.post.length ? [["shipping", t("By post")]] : [])];
    L.options($("#buy-way"), can);
    $("#buy-ways-box").hidden = can.length < 2;
    if (offer.post.length) {
      const all = offer.post.some((p) => p.to === null) ? await ctx.countries() : offer.post.map((p) => p.to);
      L.options($("#buy-country"), L.countries(all), await home());
    }
    if (found === f) sums();
  }
  // What was wrong with the last choice is not said of the new one.
  const chosen = () => { $("#buy-note").textContent = ""; sums(); };
  $("#buy-way").addEventListener("change", chosen);
  $("#buy-country").addEventListener("change", chosen);
  $("#buy-form").addEventListener("submit", async (ev) => {
    ev.preventDefault();
    const f = found, way = wayNow(), posted = way === "shipping", address = posted ? $("#buy-address").value.trim() : "";
    if (posted && !address) return $("#buy-address").focus();
    if (cost === null || paying) return;
    const price = cost;
    paying = true;
    const done = await L.step($("#buy-go"), $("#buy-note"), async () => {
      const e = await engine();
      if (await e.funds() < price) throw Object.assign(new Error("funds"), { code: "funds" });
      return e.buy(f, { delivery: way, address, note: $("#buy-word").value.trim(), cost: price, ...(posted ? { country: $("#buy-country").value } : {}) });
    });
    paying = false;
    if (!done) return sums();
    ctx.active();
    openSale({ ...done, mine: "bought", offer: f.offer });
    toast(done.again ? t("You had bought this already; nothing was paid twice.") : t("Bought. The seller knows."));
  });

  // ------------------------------------------------------------ what was bought, what was sold

  const titleOf = (s) => s.offer?.title ?? (s.mine === "sold" ? t("A sale") : t("Bought on another phone"));
  function openSale(s) { sale = s; go("order"); if (core.shows("order")) paintSale(); }
  /** Rows of purchases or sales, the ones that wait for somebody first. */
  function rows(list) {
    const waits = (s) => ((s.mine === "sold" ? ["waiting", "complained"] : ["sent"]).includes(s.stage) ? 0 : 1);
    return [...list].sort((a, b) => waits(a) - waits(b)).map((s) => {
      const words = L.el("span", "words");
      words.append(L.el("span", "name", titleOf(s)), L.el("span", "when", `${t(STAGES[s.stage] ?? STAGES.waiting)} · ${L.day(s.bought)}`));
      const li = ui.row(() => openSale(s), ...(s.offer ? [L.picture(s.offer)] : []), words, L.el("span", "c", L.amount(s.amount)));
      return li;
    });
  }
  /** Purchases of the ledger with what this phone knows of them; one the ledger has not shown yet is there too. */
  async function bought(e) {
    const [kept, all] = await Promise.all([e.bought(), e.sales()]);
    const ledger = all.filter((s) => s.mine === "bought");
    const known = new Map(kept.map((b) => [b.order, b]));
    const late = kept.filter((b) => !ledger.some((s) => s.order === b.order) && Date.now() / 1000 - b.at < 86400).map((b) => ({ ...b, mine: "bought", stage: "unseen", bought: b.at, number: null }));
    return [...late, ...ledger.map((s) => ({ ...s, offer: known.get(s.order)?.offer ?? null }))];
  }
  async function sold(e) {
    const offers = new Map((await e.own()).map((o) => [o.offer.id, o.offer]));
    return (await e.sales()).filter((s) => s.mine === "sold").map((s) => ({ ...s, offer: offers.get(s.item) ?? null }));
  }
  const lists = { orders: [bought, NONE.orders], sales: [sold, NONE.sales] };
  async function paintList(name) {
    const [read, none] = lists[name], note = $(`#${name}-note`);
    note.textContent = t("One moment …");
    try {
      const all = await read(await engine());
      if (!still(name)) return;
      $(`#${name}-list`).replaceChildren(...rows(all));
      note.textContent = all.length ? "" : t(none);
    } catch (e) { note.textContent = L.plain(e) ?? ""; }
  }

  // ------------------------------------------------------------ one purchase, for both sides

  const DOES = {
    received: () => t("Received, all fine"),
    complain: () => t("Something is wrong"),
    cancel: () => t("Not sent – take my {units} back"),
    sent: () => (sale.delivery !== "digital" ? t("It is on its way") : isLocked() ? t("Send the key") : t("It is ready")),
    giveBack: () => t("Give the {units} back"),
  };
  const isLocked = () => !!(sale.offer?.work || sale.offer?.parts?.length);
  function words(s) {
    const until = { day: L.day(s.due ?? 0) };
    if (s.mine === "sold") {
      switch (s.stage) {
        case "waiting": return s.delivery === "pick-up" ? [t("Bought and held for you."), t("The buyer says „Received“ when you hand it over. Wait for that before you let it go.")] : [t("Bought and held for you."), t("Send it by {day}; then say so here.", { day: L.day(s.bought + ESCROW.sendWithinDays * 86400) })];
        case "sent": return [t("Sent."), t("You get the {units} when the buyer says all is fine, on {day} at the latest.", until)];
        case "complained": return [t("The buyer says something is wrong."), t("Write to each other. You can give the {units} back at once; if you do not agree, the team decides.")];
        case "accepted": return [t("Accepted."), t("The {units} come to you on {day}.", until)];
        case "paid": return [t("Done: the {units} are yours."), ""];
        default: return [t("The buyer has the {units} back."), ""];
      }
    }
    switch (s.stage) {
      case "unseen": return [t("The ledger does not show this purchase yet."), t("If you stopped it, nothing was paid.")];
      case "waiting": return [t("Bought. Your {units} are held until you have it."), s.delivery === "pick-up" ? t("Say „Received“ when it is in your hands.") : ""];
      case "sent": return [s.delivery === "digital" ? t("The seller says it is ready.") : t("The seller says it is on its way."), t("If you say nothing, the seller is paid on {day}.", until)];
      case "complained": return [t("You said that something is wrong."), t("If nothing is decided by {day}, you have your {units} back.", until)];
      case "accepted": case "paid": return [t("Done. Thank you!"), ""];
      default: return [t("You have your {units} back."), ""];
    }
  }
  $("#order-open").addEventListener("click", () => { const of = sale; ctx.openBought(of, () => sale === of && still("order")); });
  function drawAnswers(list) {
    $("#order-open").hidden = !(sale.mine === "bought" && sale.stage !== "refunded" && list.some((a) => a.about === "key"));
    $("#order-answers").replaceChildren(...list.map((a) => {
      const li = L.el("li", "card note");
      const title = { sent: t("Number of the parcel"), download: t("Where to get it"), key: t("The key has come") }[a.about] ?? t("The seller writes");
      li.append(L.el("p", "label", `${title} · ${L.day(a.at)}`));
      if (a.about === "key") { li.append(L.el("p", "", t("It is unlocked and opens in your library."))); return li; }
      li.append(L.el("p", "long", a.text));
      // Written by a stranger: only a plain https address opens, and it is there in full before.
      const href = a.about === "download" ? linkIn(a.text) : null;
      if (href) {
        li.append(L.make("a", { className: "long", href, target: "_blank", rel: "noopener noreferrer nofollow", textContent: href }));
        li.append(L.el("p", "fine", t("This leads out of {app}, to an address the seller wrote. Nobody has checked it.")));
      }
      return li;
    }));
  }
  let fits = true;
  /** A thing is there once: sold, it should not stand on the shelf any more. */
  const canGoOff = async (e, s) => s.mine === "sold" && s.offer?.kind === "thing" && s.stage !== "refunded" && (await e.own()).some((o) => o.offer.id === s.item);
  $("#order-off").addEventListener("click", async () => {
    const of = sale;
    if (await L.step($("#order-off"), $("#order-note"), async () => (await engine()).end(of.item)) && sale === of) $("#order-off-card").hidden = true;
  });
  function drawSale() {
    const s = sale, [state, more] = words(s);
    $("#order-title").textContent = titleOf(s);
    $("#order-amount").textContent = L.amount(s.amount);
    $("#order-state").textContent = state;
    $("#order-more").textContent = more;
    // A seller's buttons wait until the buyer's letter was looked for: none may change under the finger.
    const { main, other } = s.number === null || fits === null ? {} : can(s, Date.now() / 1000);
    ctx.quarrel($("#order-case"), s.stage === "complained" ? { kind: "sale", id: s.number } : null, {
      title: titleOf(s), about: { order: s.order }, text: async () => (s.mine === "bought" ? (await engine()).complaint(s.order) : ""),
    }, () => sale === s && s.stage === "complained");
    const does = [main === "sent" && fits !== true ? null : main, other];
    [$("#order-main"), $("#order-other")].forEach((b, i) => { b.hidden = !does[i]; b.dataset.does = does[i] ?? ""; b.dataset.sure = ""; if (does[i]) b.textContent = DOES[does[i]](); });
    const seller = s.mine === "sold", under = ["waiting", "sent", "complained"].includes(s.stage);
    $("#order-say").hidden = !seller || !under;
    $("#order-text-label").textContent = s.stage !== "waiting" ? t("A word to the buyer") : s.delivery === "digital" ? (isLocked() ? t("A word to the buyer (if you like)") : t("Where to get it (a link), or the work itself as text")) : t("Number of the parcel (if you like)");
  }
  async function paintSale() {
    if (!sale) return go("orders", true);
    const of = sale;
    $("#order-note").textContent = "";
    $("#order-text").value = "";
    $("#order-answers").replaceChildren();
    $("#order-open").hidden = true;
    $("#order-address-card").hidden = $("#order-word-card").hidden = $("#order-off-card").hidden = true;
    fits = of.mine === "sold" ? null : true;
    drawSale();
    try {
      const e = await engine();
      const now = await e.sale(of);
      if (sale !== of) return;
      Object.assign(sale, now ?? {});
      if (of.mine === "bought") { drawSale(); drawAnswers(await e.answers(of.order).then((a) => (sale === of ? a : []), () => [])); return; }
      const got = await e.ordered(of.order);
      if (sale !== of) return;
      fits = got.fits;
      sale.offer ??= got.offer;
      $("#order-address-card").hidden = !got.address;
      $("#order-address-label").textContent = t("Send it to");
      $("#order-address").textContent = got.address;
      $("#order-word-card").hidden = !got.note;
      $("#order-word").textContent = got.note;
      if (fits !== true && of.stage === "waiting") $("#order-note").textContent = L.plain({ code: fits === "offer" ? "unknown-offer" : "other-purchase" });
      drawSale();
      const off = await canGoOff(e, of);
      if (sale === of) $("#order-off-card").hidden = !off;
    } catch (err) {
      if (sale !== of) return;
      fits ??= "unknown";
      drawSale();
      $("#order-note").textContent = of.mine === "sold" && err.code === "gone" ? t("The buyer’s letter has not arrived yet. Look again later.") : L.plain(err) ?? "";
    }
  }
  async function act(what) {
    const e = await engine(), s = sale, text = $("#order-text").value.trim();
    switch (what) {
      case "received": return e.received(s.order, s.number);
      case "cancel": return e.cancel(s.order, s.number);
      case "giveBack": return e.giveBack(s.number);
      case "sent": return e.sent(s.order, text);
    }
    return null;
  }
  for (const b of [$("#order-main"), $("#order-other")]) {
    b.addEventListener("click", async () => {
      const what = b.dataset.does, of = sale;
      if (what === "complain") return go("complaint");
      if (b.id === "order-other" && SURE[what] && !b.dataset.sure) {
        b.dataset.sure = "asked";
        $("#order-note").textContent = t(SURE[what]);
        return;
      }
      if (what === "sent" && of.delivery === "digital" && !isLocked() && !$("#order-text").value.trim()) return $("#order-text").focus();
      const other = b.id === "order-main" ? $("#order-other") : $("#order-main");
      other.disabled = true;
      const now = await L.step(b, $("#order-note"), () => act(what));
      other.disabled = false;
      if (!now || sale !== of) return;
      Object.assign(sale, typeof now === "object" ? now : {});
      ctx.lookNow();
      paintSale();
    });
  }
  $("#order-reply").addEventListener("click", async () => {
    const text = $("#order-text").value.trim(), of = sale;
    if (!text) return $("#order-text").focus();
    if (await L.step($("#order-reply"), $("#order-note"), async () => (await engine()).reply(of.order, text)) && sale === of) {
      $("#order-text").value = "";
      toast(t("Sent."));
    }
  });

  // ------------------------------------------------------------ something is wrong

  async function paintComplaint() {
    if (!sale || sale.mine !== "bought") return go("orders", true);
    $("#complaint-what").textContent = titleOf(sale);
    $("#complaint-note").textContent = "";
    $("#complaint-parts").hidden = true;
    const of = sale;
    if (!of.offer?.parts?.length) return;
    try {
      const { works } = await (await engine()).inside({ seller: of.seller, offer: of.offer });
      if (sale !== of) return;
      $("#complaint-works").replaceChildren(...works.map((w) => L.make("label", { className: "choice" }, L.make("input", { type: "checkbox", value: w.offer.id }), L.el("span", "", w.offer.title))));
      $("#complaint-parts").hidden = !works.length;
    } catch { /* the words will do */ }
  }
  $("#complaint-go").addEventListener("click", async () => {
    const text = $("#complaint-text").value.trim(), of = sale;
    if (!text) return $("#complaint-text").focus();
    const works = [...document.querySelectorAll("#complaint-works input:checked")].map((i) => i.value);
    const done = await L.step($("#complaint-go"), $("#complaint-note"), async () => {
      const e = await engine();
      const { text: _, ...now } = await e.complain(of.order, text, works, of.number);
      return now;
    });
    if (!done) return;
    $("#complaint-text").value = "";
    Object.assign(of, done);
    ctx.lookNow();
    go("order", true);
  });

  return {
    openSale,
    bought,
    sold,
    forget() {
      quiet();
      for (const id of ["#buy-address", "#buy-word", "#order-text", "#complaint-text", "#market-words", "#search-words", "#search-near"]) $(id).value = "";
      for (const id of ["#order-address", "#order-word"]) $(id).textContent = "";
      found = sale = null; ask = { ...EMPTY }; rounds = 0; for (const id of ["#market-new", "#search-list", "#orders-list", "#sales-list"]) $(id).replaceChildren(); },
    render: {
      market: front,
      search: () => { form(); search(); },
      offer: () => (found ? paintOffer() : go("market", true)),
      buy: () => (found && !found.offer.gift && !isMine(found) ? paintBuy() : go("market", true)),
      orders: () => paintList("orders"),
      sales: () => paintList("sales"),
      order: paintSale,
      complaint: paintComplaint,
    },
  };
}
