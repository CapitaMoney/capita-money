// SPDX-License-Identifier: AGPL-3.0-only
// The market in the app (task 2.56, ADR 0090, 0182): the room where members
// find, buy and sell. This file puts it together: the screens (html.js), what
// they do (buy.js, own.js, bring.js, sell.js, quick.js, files.js), and the engine behind them – market.js
// on a network, play.js with made-up offers in the demo. Both are loaded when
// the room is opened first, and the module for the network (a few MB) with
// the first look on a network.
//
// `market.open` of the rules is off: everything is there to be seen, and
// what one could buy says „opens later".
import { html as screens } from "./html.js";
import { look } from "./look.js";
import { buying } from "./buy.js";
import { selling } from "./sell.js";
import { owning } from "./own.js";
import { files } from "./files.js";
import { lookAt, quick } from "./quick.js";
import { lookup, played as madeUp, silent } from "./lookup.js";
import { drafts, dropDrafts } from "./drafts.js";
import { categoriesOf } from "./logic.js";
import { CASE } from "./names.js";
import { LOOK, LOOKUP, PLAY, RULES, SHARE } from "./rules.js";
import * as P from "../../chain/price.js";

const anybody = (id, more = {}) => ({ id, account: "any", ...more });

export const manifest = Object.freeze({
  id: "market",
  title: "Market",
  room: "market",
  screens: [anybody("market", { front: true }), anybody("search"), anybody("offer"), "buy", "orders", "order", "library", "viewer", "player", "ticket", "bring", "passing", "complaint", "sell", "quick", "upload", "shelf", "sales", "packages"],
  entries: [
    { room: "market", label: "Your library", go: "library" },
    { room: "market", label: "What you bought", go: "orders" },
    { room: "market", label: "Your shelf", go: "shelf" },
    { room: "market", label: "What you sold", go: "sales" },
  ],
  parts: [],
  rules: ["market"],
  uses: [
    "go", "toast", "words", "store", "bus", "news", "shows", "scan", "task.run", "task.stop", "account.exists", "ui.plain", "ui.button", "ui.row", "ui.lock", "ui.drawQr",
    "device.on", "device.ready", "device.current", "device.keyRaw", "device.read", "device.under", "device.prove", "device.act",
    "device.waitFor", "device.newBox", "device.put", "device.take", "device.libraryCode", "device.serviceInfo", "device.onForget",
  ],
  events: { on: ["market.hearing", "core.look", "core.account.gone", "core.network.left"], emit: ["wallet.give", "wallet.country", "report.about", "report.hidden", "cases.state", "cases.open"] },
  styles: ["market.css"],
});

export const html = screens;
export const parts = {};

export function install(core) {
  const { store, device: D, bus, words: W, account, news } = core;
  const t = W.t;
  /** Whether this app lets anybody buy and sell here: the rules on a network, the demo's own switch in the demo. */
  const open = () => RULES.open || (!D.on() && PLAY);

  // ------------------------------------------------------------ the engine
  let real = null, played = null;
  async function engine() {
    if (D.on()) {
      real ??= import("./market.js").then((m) => m.market({ D, store, home })).catch((e) => { real = null; throw e; });
      return real;
    }
    played ??= import("./play.js").then((m) => m.play({ store, lang: () => W.lang, open: open() })).catch((e) => { played = null; throw e; });
    return played;
  }

  // ------------------------------------------------------------ where the person lives, and their money
  let table = null;
  const prices = async () => (table ??= await P.levels().catch(() => null));
  /** The country said in the wallet's settings, else as the phone's language tells ("" = unknown). */
  const home = async () => {
    const [said] = await bus.emit("wallet.country").catch(() => []);
    return said || P.guessCountry(await prices(), navigator.languages ?? [navigator.language]);
  };
  const level = async (cc) => { await prices(); return (await engine()).level(cc); };

  /** What was reported and is not shown (features/report), or null without that feature. */
  const hidden = async () => (await bus.emit("report.hidden").catch(() => []))[0] ?? null;
  /** A „…" beside a thing: shows where reports can be made, and says what is meant. */
  function reportMenu(id, subject) {
    const menu = document.querySelector(`#${id}-menu`);
    menu.hidden = !subject;
    menu.open = false;
    document.querySelector(`#${id}-report`).onclick = subject && (() => { menu.open = false; bus.emit("report.about", subject()).catch(() => {}); });
  }
  /**
   * Beside a quarrel, a button that lets others decide (features/cases): it
   * stays hidden while nobody can. `what`: { title, about, text() }, for the
   * module that seals the words; `still()`: whether it is this thing still.
   */
  async function quarrel(button, subject, what, still) {
    button.hidden = true;
    if (!subject) return;
    const [state] = await bus.emit("cases.state", subject).catch(() => []);
    if (!state || !still()) return;
    button.textContent = t(CASE[state]);
    button.hidden = false;
    button.onclick = async () => { const { title, about, text } = what; bus.emit("cases.open", { subject, title, about, text: await text?.().catch(() => "") ?? "" }).catch(() => {}); };
  }
  // The words about a quarrel, sealed to those who decide (ADR 0196): the module does it, features/cases asks.
  // So it is with reports for the board (features/report).
  bus.on("market.hearing", async () => { const e = await engine(); return { ...e.hearing, reports: e.reports, plain: ctx.look.plain }; });
  const ctx = {
    hidden, reportMenu, quarrel,
    core, engine, home, open, level,
    rules: RULES,
    effortFee: RULES.effortFee,
    categories: categoriesOf,
    look: look({ ...core, engine }),
    drafts: drafts(() => (D.on() ? D.current().account ?? "visitor" : "demo")),
    me: () => (D.on() ? D.current().account ?? null : "demo"),
    countries: async () => Object.keys((await prices())?.countries ?? {}),
    currency: async (cc) => (await prices())?.countries[cc]?.[0] ?? null,
    currencyNow: (cc) => table?.countries[cc]?.[0] ?? "EUR",
    /** "≈ 12,50 € where you live", or "". */
    async local(cents) {
      const l = await level(await home()).catch(() => null);
      return l ? t("≈ {price} where you live", { price: P.money(P.toLocal(l, cents), l.currency, W.locale) }) : "";
    },
    /** Something is bought or on the shelf: from now on the app looks what became of it. */
    active: () => { store.set("active", "1"); },
    /** How many offers this phone knows; only real ones fill the room (core `filled`). */
    changed(total) { if (D.on()) store.set("filled", total ? "1" : ""); },
  };
  // Who knows the name to a number: the demo's made-up answers, the open collections (off), or nobody.
  const collections = LOOKUP ? lookup({ titleChars: RULES.titleChars }) : silent;
  ctx.lookup = () => (D.on() ? collections : madeUp);
  ctx.asks = () => D.on() && LOOKUP;
  ctx.lookAt = (file, then) => lookAt(file, then, { lookup: ctx.lookup(), lang: W.lang, look: LOOK });
  const sell = selling({ ...ctx, readCode: (then) => fast.readCode(then), taken: () => fast.taken() });
  const fast = quick({ ...ctx, blank: sell.blank, hear: sell.hear, through: sell.through, rest: sell.rest });
  const buy = buying({ ...ctx, edit: sell.edit, lookNow: () => lookNow(), openBought: (s, here) => own.openBought(s, here) }), file = files(ctx);
  const own = owning({ ...ctx, openSale: (s) => buy.openSale(s) });
  // The two screens beside the library, with the first look at one of them.
  let bring = null;
  const beside = (screen) => async () => {
    bring ??= import("./bring.js").then((m) => m.bringing({ ...ctx, share: SHARE }));
    const { render } = await bring.catch((e) => { bring = null; throw e; });
    if (core.shows(screen)) render[screen]();
  };

  // ------------------------------------------------------------ what is new
  // Read from the ledger alone: the module is not loaded for it, unless a
  // seller has sent something whose key is not here yet.
  async function lookNow() {
    if (!account.exists() || !store.get("active")) return;
    try {
      const e = await engine(), all = await e.sales();
      const waits = (mine, ...stages) => all.filter((s) => s.mine === mine && stages.includes(s.stage));
      const [sold, wrong, sent] = [waits("sold", "waiting"), waits("sold", "complained"), waits("bought", "sent")];
      const tag = (list) => list.map((s) => s.number).join();
      news("sold", sold.length ? {
        kind: "person", tag: tag(sold), title: sold.length === 1 ? t("Somebody bought from you") : t("{n} people bought from you", { n: sold.length }),
        text: t("The {units} are held until it is there."), do: [{ label: t("Look at it"), go: "sales" }],
      } : null);
      news("wrong", wrong.length ? { kind: "person", tag: tag(wrong), title: t("A buyer says something is wrong"), text: t("A word from you often settles it."), do: [{ label: t("Look at it"), go: "sales" }] } : null);
      news("sent", sent.length ? {
        kind: "person", tag: tag(sent), title: t("Something you bought is on its way"),
        text: t("Say when you have it, then the seller is paid."), do: [{ label: t("Look at it"), go: "orders" }],
      } : null);
      const lacks = e.lacksKeys?.() ?? [];
      if (all.some((s) => lacks.includes(s.order) && s.stage !== "waiting")) await e.fetchKeys();
    } catch { /* the next look tells */ }
  }
  bus.on("core.look", lookNow);

  function forget() {
    // Everything the room kept in the small store, of this feature and of its engine (market.js, tickets.js).
    for (const n of ["active", "filled", "last", "hidden", "hosts", "untold", "unseen", "copies", "opened", "ring", "keyed", "lacks", "paid", "places", "rate", "ruler", "again"]) store.del(n);
    for (const n of ["sold", "wrong", "sent"]) news(n, null);
    ctx.drafts.close().then(dropDrafts).catch(() => {});
    for (const s of [buy, own, sell, fast, file]) s.forget();
    bring?.then((b) => b.forget(), () => {});
  }
  const leavePlay = async () => { const was = played; played = null; await (await was?.catch(() => null))?.leave(); };
  bus.on("core.account.gone", async () => { forget(); await leavePlay(); });
  bus.on("core.network.left", forget);
  D.onForget(async () => {
    forget();
    const was = real;
    real = null;
    // Also when the market was not opened this time: its databases go with the account.
    const { dropMarkets } = await import("./store.js");
    await (await was?.catch(() => null))?.leave();
    await dropMarkets();
  });

  return {
    filled: { market: () => D.on() && store.get("filled") === "1" },
    render: { ...buy.render, ...own.render, bring: beside("bring"), passing: beside("passing"), ...sell.render, ...fast.render, ...file.render },
  };
}
