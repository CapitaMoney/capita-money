// SPDX-License-Identifier: AGPL-3.0-only
// The market of this phone (task 2.56, ADR 0090): everything a screen has to
// call. The work is done by the Rust module (crates/capita-market behind
// chain/peers.js): what an offer must look like, what is banned, who may
// sell, what a purchase must say. Here it meets the ledger, the money key,
// the camera's pictures and the phone's store.
//
// An error carries `code` (and `about`): the codes of crates/capita-market
// (lib.rs `Fault`), "net", "not-kept", and here "no-module", "no-browser",
// "unknown-offer" (another phone of the seller made it), "no-key" (another phone of the seller has the key of the work), "elsewhere" (another window has the market open), "no-place" (nobody says
// where the offers are), "no-id" and "no-email" (what the seller has to show first), "in-corner" (only who has shown an ID takes a work out of the corner) and "refused" (the ledger did not do it).
import * as C from "../../chain/calls.js";
import { concat, fromHex, hex, proofBytes } from "../../chain/keys.js";
import * as P from "../../chain/price.js";
import { alone, module as load } from "../../chain/peers.js";
import * as M from "../../chain/market.js";
import * as Q from "../../chain/deciders.js";
import { RULES } from "./rules.js";
import { dropMarkets, openStore } from "./store.js";
import { small } from "./photo.js";
import { goods as makeGoods } from "./goods.js";
import { PREFIX, upload } from "./upload.js";
import { ageFor, mostly, suggest } from "./packages.js";
import { tickets } from "./tickets.js";
import { library } from "./library.js";
import { moving } from "./move.js";
import { shownAs } from "./logic.js";

const enc = new TextEncoder();
const fail = (code, about = "") => Object.assign(new Error(`market: ${code}`), { code, about });
/** Who only looks around has no account yet: the market of this phone has a place of its own for that. */
const VISITOR = "visitor";
/** What a complaint said, by order, in the phone's store beside what the module keeps. */
const WORDS = "app-words-";
const sha256 = async (bytes) => new Uint8Array(await crypto.subtle.digest("SHA-256", bytes));

/**
 * `D`: the device services of the core; `store`: the feature's small storage.
 * The rest is for tests.
 */
export function market({ D, store, home = async () => "", module = load, db: openDb = openStore, lock = alone, rules = RULES, draw, wait = D.waitFor, goods = makeGoods(), copies = makeGoods(), tastes = makeGoods(), opened = makeGoods(), send, room }) {
  let turns = 0, opening = null, whose = null, phone = null, db = null, release = null;

  const kept = (k, other) => { try { return JSON.parse(store.get(k) ?? "null") ?? other; } catch { return other; } };
  const keep = (k, v) => store.set(k, JSON.stringify(v));
  const me = () => D.current().account ?? VISITOR;

  /** The hosts of offers, [{ key, relays }]: those the identity service names, else the chat's mailbox, which can be one; without a connection as last time. */
  async function hosts() {
    try {
      const info = await D.serviceInfo();
      const said = info.market ?? (info.chat?.mailbox ? [info.chat.mailbox] : []);
      keep("hosts", said);
      return said;
    } catch { return kept("hosts", []); }
  }

  async function open() {
    if (!globalThis.isSecureContext || !globalThis.indexedDB || !globalThis.navigator?.locks) throw fail("no-browser");
    const { audience } = D.current(), account = me();
    whose = account;
    const turn = ++turns;
    // The account can change while this one still opens: then nothing of it may take the other's place.
    const still = (undo) => { if (turn !== turns) { undo?.(); throw fail("other-account"); } };
    const [m, at] = [await module(), await hosts()];
    still();
    if (!at.length) throw fail("no-place");
    const free = await lock(`capita-market-${account}`);
    if (!free) throw fail("elsewhere");
    still(free);
    release = free;
    const mine = await openDb(account, audience);
    still(() => mine.close());
    db = mine;
    const save = async (step) => {
      try { await mine.step(step); return true; } catch (e) { console.warn("market: not kept", e); return false; }
    };
    const fresh = await m.MarketPhone.open(audience, JSON.stringify(rules), JSON.stringify(at), (await mine.entries()).filter(([name]) => !name.startsWith(PREFIX) && !name.startsWith("app-")), (address) => D.read(address), save);
    still(() => fresh?.close?.()?.catch?.(() => {}));
    phone = fresh;
    return phone;
  }
  function shut() {
    turns++;
    db?.close();
    release?.();
    opening = whose = phone = db = release = null;
  }
  function ready() {
    // The device joined another account since: that one has a market of its own.
    if (whose && whose !== me()) {
      const old = phone;
      queue.leaveBehind();
      shut();
      old?.close().catch(() => {});
    }
    if (!opening) {
      const now = opening = open().catch((e) => { if (opening === now) shut(); throw e; });
    }
    return opening;
  }
  const ask = async (what, ...args) => {
    const m = await ready();
    // Where the person lives stays in this phone: it is only compared with what the law there bans.
    if (rules.countries.length) m.liveIn(await home());
    return m[what](...args);
  };
  const read = async (what, ...args) => JSON.parse(await ask(what, ...args));

  /**
   * Sends a call and waits until the ledger shows what it was to do.
   * `shown()` answers something once it does. The ledger counts an action
   * also when it refuses what was asked, so only its state tells.
   */
  async function act(call, title, shown, last) {
    await D.act(call, title, last);
    const v = await wait(shown, 30);
    if (!v) throw fail("refused");
    return v;
  }
  const purchase = async (number) => M.decodePurchase(await D.read(M.at.purchase(number)));
  const until = (number, stages) => async () => {
    const p = await purchase(number);
    return p && stages.includes(p.stage) ? { number, ...p } : null;
  };

  // ---------------------------------------------------------------- selling

  /** Publishes a change of the own offers: one confirmation with the money key. */
  async function change({ put = [], end = [] }, photos = []) {
    const challenge = await ask("draft", me(), D.keyRaw(), JSON.stringify({ put, end }));
    const proof = await D.prove(challenge, "Change your offers");
    const hosts = told(await read("publish", proofBytes(proof), photos));
    // Listening tickets open what is on the shelf now. The list stands
    // without it; `round` tries again.
    await listen.giveRings().catch(() => {});
    return hosts;
  }
  /** One host is enough: they hand offers on to each other, and `renew` repeats it. */
  function told(hosts) {
    if (hosts.some((h) => !h.code)) return hosts;
    throw fail(hosts[0]?.code ?? "net", hosts[0]?.about);
  }

  /** The first key of the own account: under it stand its works. */
  const first = async () => await D.read(M.at.first(fromHex(me()))) ?? fromHex(me());
  /**
   * Where the ledger has a work: { where, number, due, like }. `where`:
   * "yours", "taken" (somebody else's), "no", or the stage of the seller's
   * case (M.CASE_STAGES) with its number and when it ends by itself.
   * "missed": it went against the seller without a word of theirs, and until
   * `due` they may object once more (ADR 0192).
   */
  async function standing(item) {
    const [id, mine] = [fromHex(item), await first()];
    const known = await D.read(M.at.caseOf(mine, id)) ?? await D.read(M.at.missedOf(mine, id));
    if (known) {
      const number = M.decodeNumber(known);
      const { stage: where, due, like } = M.decodeCase(await D.read(M.at.works(number))) ?? { stage: "checking", due: null, like: null };
      return { where, number, due, like };
    }
    const work = M.decodeWork(await D.read(M.at.work(id)));
    if (!work) return { where: "no" };
    return { where: work.seller === hex(mine) && !work.stolen ? "yours" : "taken" };
  }
  /** "yours", "checking" (or held), "taken" (somebody else's) or "no". */
  async function registered(item) {
    const { where } = await standing(item);
    if (where === "missed") return "taken";
    return M.CASE_STAGES.includes(where) ? "checking" : where;
  }
  async function lookOver(offer) {
    const doubt = await ask("lookOver", JSON.stringify(offer));
    return doubt ? JSON.parse(doubt) : null;
  }

  // ------------------------------------------------ the 1-cent corner

  /**
   * How the account may sell (`Sellers::selling`, runtime/src/market.rs):
   * "freely" – a verified person –, "corner" – in the 1-cent corner alone
   * (ADR 0153) –, "no-id" or "no-email": not before that is shown, "no-longer":
   * the verification ran out, and hosts show nothing until it is renewed,
   * "no-member-yet": the hold of a new member, until the claim that ends it. A ban or a locked account is
   * another matter; the ledger says so.
   */
  async function selling() {
    const a = await account(), now = Date.now() / 1000;
    if (a?.person) {
      if (!a.level || (a.levelUntil !== null && now >= a.levelUntil)) return "no-longer";
      if (a.heldUntil === null) return "freely";
      return rules.corner.withoutId ? "corner" : "no-member-yet";
    }
    if (!rules.corner.withoutId) return "no-id";
    return !rules.corner.needsEmail || a?.years.proven.includes("email") ? "corner" : "no-email";
  }
  const account = async () => C.decodeAccount(await D.read(C.at.capitaAccount(fromHex(me()))));
  /** Until when the earnings of a work are held (seconds); of a package as long as those of its newest work. */
  async function heldUntil(item) {
    const works = M.decodePackage(await D.read(M.at.packed(fromHex(item))))?.works ?? [item];
    const all = await Promise.all(works.map(async (w) => M.decodeWork(await D.read(M.at.work(fromHex(w))))?.registered ?? 0));
    return Math.max(...all) + rules.earningsHoldDays * 86400;
  }
  /** Of these sales the ones the ledger would pay now if their seller were known, the oldest first. */
  async function payable(sales) {
    const items = new Map(await Promise.all([...new Set(sales.map((s) => s.item))].map(async (i) => [i, await heldUntil(i)])));
    return sales.filter((s) => items.get(s.item) <= Date.now() / 1000).sort((a, b) => a.number - b.number);
  }
  /** The own places: { places (open now), taken, free (the lowest free one, or null), buyers }. */
  async function shop() {
    const { taken, free, buyers } = M.decodeShop(await D.read(M.at.shop(await first())));
    const places = Math.min(rules.corner.places + buyers, rules.corner.most);
    return { places, taken, free: free <= places ? free : null, buyers };
  }
  /** The place of an own work, or null. */
  const placeOf = async (item) => M.decodePlace(await D.read(M.at.place(await first(), fromHex(item))));
  /** What a work on `place` costs: what the seller asks, at most what the place allows. */
  const inCorner = (place, price) => ({ corner: place, price: Math.min(price, place * rules.corner.step) });

  const queue = upload({ D, rules, ready, db: () => db, read, lookOver, act, change, told, first, standing, goods, me, selling, shop, placeOf, inCorner, same: () => whose === me(), send, wait, room });

  /** Whether a buyer of this offer needs keys: of the work, or of all works of a package. */
  const isLocked = (offer) => !!(offer?.work || offer?.parts?.length);
  /** The own works a package can hold: on sale alone, with their file, not taken down. */
  const single = async () => (await read("own", me())).filter((o) => !o.removed && o.offer.kind === "work" && o.offer.work && !o.offer.parts?.length && !o.offer.ticket).map((o) => o.offer);

  /** What the account can pay with, as the ledger counts it (`Capita::spendable`), but for a ban. */
  const free = async () => {
    const own = fromHex(me()), now = Math.floor(Date.now() / 1000);
    const [a, has, held, reserved] = await Promise.all([account(), ...[C.at.balance, M.at.held, C.at.reserved].map((at) => D.read(at(own)))]);
    const lapsed = a?.person && (!a.level || (a.levelUntil !== null && now >= a.levelUntil));
    if (a?.status !== "active" || a.heldUntil !== null || lapsed) return 0;
    const locked = Math.max(0, a.years.lockedCents - a.carriedCents);
    return C.decodeBalance(has) - C.decodeBalance(held) - C.decodeReserved(reserved, now) - locked;
  };
  const listen = tickets({ rules, ask, read, lookOver, change, single, kept, keep, goods: copies, me, selling, free, engine: () => engine });

  /** Whether the ledger has it as a work or a package: a service, a ticket and a thing are none. */
  const isFile = async (item) => !!(await D.read(M.at.work(fromHex(item))) || await D.read(M.at.packed(fromHex(item))));
  const lib = library({ ask, read, ready, db: () => db, kept, keep, goods: opened, engine: () => engine, unseen: () => kept("unseen", []), isFile });
  const move = moving({ D, ask, read, kept, keep, me, wait, standing: lib.standing, beside: lib.beside, arrived: lib.arrived, missing: lib.missing, fetchKeys: lib.takeKeys });

  // ---------------------------------------------------------------- buying

  /** Orders whose letter reached no host yet. */
  const untold = () => kept("untold", []);
  /** Orders the ledger was asked for and nobody saw there yet. */
  const unseen = () => kept("unseen", []);
  const flag = (list, order, open) => {
    keep(list, [...kept(list, []).filter((o) => o !== order), ...(open ? [order] : [])]);
  };
  const mark = (order, open) => flag("untold", order, open);
  /**
   * An unseen purchase of the same thing that did reach the ledger, or null.
   * What cannot be asked just now is no "no": then this throws.
   */
  async function late({ seller, item }, look = false) {
    const open = unseen();
    if (!open.length) return null;
    for (const b of await read("bought")) {
      if (!open.includes(b.order) || b.seller !== seller || b.offer.id !== item) continue;
      try {
        const sale = await read("stands", b.order);
        if (!look) flag("unseen", b.order, false);
        if (sale.stage !== "refunded") await lib.paid(b.order);
        return sale;
      } catch (e) {
        if (!["not-bought", "other-purchase"].includes(e.code)) throw e;
      }
    }
    return null;
  }
  async function numberOf(order, known) {
    if (known === null) return (await read("stands", order)).number;
    await ready();
    const p = await purchase(known);
    if (p?.order !== order || !(await mine()).includes(p.buyer)) throw fail("not-bought");
    return known;
  }
  async function letter(order) {
    told(await read("deliver", order));
    mark(order, false);
  }

  /** The account and the keys it had before: older sales are under them. */
  async function mine() {
    const all = [me()];
    while (all.length < 16) {
      const before = await D.read(M.at.before(fromHex(all.at(-1))));
      if (!before || all.includes(hex(before))) break;
      all.push(hex(before));
    }
    return all;
  }

  const engine = Object.freeze({
    /** Whether the rules let anybody buy and sell (`market.open`). */
    isOpen: () => rules.open,
    rules,
    /** Opens the market of this phone; every call below does it when needed. */
    open: async () => { await ready(); },
    /** Off the network; the offers stay on the phone. */
    async close() {
      await queue.forget();
      const p = phone;
      shut();
      await p?.close();
    },
    /** This device leaves its account: the market of this phone is deleted. */
    async leave() {
      await queue.forget(true).catch(() => {});
      await this.close().catch(() => {});
      await dropMarkets();
    },

    // ------------------------------------------------------------ looking

    /** [{ code, name, kind }] */
    categories: async () => JSON.parse((await module()).marketCategories()),
    /** What a digital work may be called beside its category: [{ code, name }]. */
    labels: async () => JSON.parse((await module()).marketLabels()),
    /** Takes what is new from the hosts: [{ host, changed } | { host, code }]. */
    sync: () => read("sync"),
    /**
     * Offers on this phone: { total, found: [{ seller, hash, offer, way }],
     * tiers }. `query`: words, kind, categories, lang, country, near, min,
     * max, seller, sort (best, newest, cheapest, dearest), shuffle, count,
     * from, tiers. Sellers hidden here do not show.
     */
    find: (query = {}) => read("find", JSON.stringify({ ...query, hidden: kept("hidden", []) })),
    /** A photo of an offer, checked against its hash. */
    photo: async (sha256) => new Blob([await ask("photo", sha256)]),
    /**
     * The free sample of an offer somebody looks at: { kind: "picture" |
     * "sound" | "film" | "text", blob, subtitles }. A stranger's file: what it
     * is says the safety check (ADR 0161), in a worker of its own, and it is
     * shown only once that let it through. Throws „reader" for what the app
     * cannot show yet, else the check's reason.
     */
    async sample({ seller, hash }) {
      const data = await ask("sample", seller, hash), { ending, subtitles } = await tastes.inside(new Blob([data]));
      const as = shownAs(ending);
      if (as.kind === "other") throw fail("reader");
      return { kind: as.kind, blob: new Blob([data], { type: as.mime }), subtitles };
    },
    /** Rule 13: the member does not want to see a seller (any more, or again). */
    hide(seller, yes = true) {
      keep("hidden", [...kept("hidden", []).filter((s) => s !== seller), ...(yes ? [seller] : [])]);
    },
    hidden: () => kept("hidden", []),

    // ------------------------------------------------------------ prices

    /**
     * Rule 2: what a price in the seller's money would be in cents of a
     * Capita, or null. Only a recommendation; any price above zero may be
     * asked. `text`: "12,50".
     */
    async recommend(country, text) {
      const price = P.parsePrice(text);
      const level = price ? await this.level(country) : null;
      return level && (P.toCapita(level, price) || null);
    },
    /** The price level of a country (chain/price.js), or null. */
    async level(country) {
      try { return P.level(await P.levels(), await P.rates(store), country); } catch { return null; }
    },

    // ------------------------------------------------------------ selling

    /** How this account may sell: "freely", "corner", or what is missing first („no-id" …, above). */
    selling,
    /** The cents this account can pay with now. */
    funds: () => free(),
    /** An id for a new offer; a digital work has the hash of its file. */
    newId: async (file) => hex(file ? await sha256(await file.arrayBuffer()) : crypto.getRandomValues(new Uint8Array(32))),
    /** Makes a picture small: { photo: { sha256, bytes }, data } – `photo` for the offer, `data` for `publish`. */
    async addPhoto(file) {
      const data = await small(file, rules.photoBytes, draw);
      return { photo: { sha256: hex(await sha256(data)), bytes: data.length }, data };
    },
    /** null, or { reason, words } to look at once more; throws what does not hold. */
    lookOver,
    /** [{ hash, offer, removed }] */
    own: () => read("own", me()),
    /** The last day (since 1970-01-01) the own offers are shown, or undefined. */
    until: () => ask("until", me()),
    /** Creates or changes offers; `photos`: the `data` of new ones. */
    publish: (offers, photos = []) => change({ put: [].concat(offers) }, photos),
    end: (ids) => change({ end: [].concat(ids) }),
    /** Shows the own offers for `rules.days` more. */
    renew: () => change({}),

    /** Hands a work in for the registry; `item`: hash of its file (`newId`). */
    async register(item) {
      const known = await this.registered(item);
      if (known !== "no") return known;
      return act(M.register(fromHex(item)), "Offer your work", async () => {
        const now = await this.registered(item);
        return now === "no" ? null : now;
      });
    },
    /** "yours", "checking" (or held), "taken" (somebody else's) or "no". */
    registered,
    /**
     * The 1-cent corner for a screen: { selling (above), step (cents per
     * place), places, taken, free, buyers, days, waiting }. The work that
     * goes there next costs at most `free` steps; `free: null`: no place
     * until one more person buys. `waiting`: the own earnings that wait for
     * the ID: { cents, sales: [number], until } – `until` (seconds): when
     * the first of them goes back to its buyer. Once the ID is shown: those
     * `collect` brings, and `until` is null.
     */
    async corner() {
      const [how, there, all] = [await selling(), await shop(), await this.sales()];
      const known = !!(await account())?.person, mine = all.filter((s) => s.mine === "sold" && s.stage === "accepted");
      const wait = known ? await payable(mine) : mine.reverse(), end = (s) => Math.max(s.due, s.bought + rules.corner.showIdWithinDays * 86400);
      return {
        selling: how, step: rules.corner.step, days: rules.corner.showIdWithinDays, ...there,
        waiting: { cents: wait.reduce((n, s) => n + s.amount, 0), sales: wait.map((s) => s.number), until: known || !wait.length ? null : Math.min(...wait.map(end)) },
      };
    },
    /**
     * The ID is shown: asks the ledger for the earnings that waited, 20 with
     * one confirmation, the oldest first. Those of a new work are held a while
     * for everybody; they are not asked for. Answers { cents: what was paid,
     * left: the sales that still wait }. What is not collected the ledger
     * pays by itself, later.
     */
    async collect() {
      const waiting = async () => (await this.sales()).filter((s) => s.mine === "sold" && s.stage === "accepted");
      const a = await account();
      if (!a?.person) throw fail("no-id");
      // By the clock, as the ledger pays (`receives`, runtime/src/market.rs).
      if (a.heldUntil !== null && Date.now() / 1000 < a.heldUntil) throw fail("no-member-yet");
      const all = await payable(await waiting());
      for (let i = 0; i < all.length; i += M.MOST_AT_ONCE) {
        const some = all.slice(i, i + M.MOST_AT_ONCE);
        const moved = async () => (await Promise.all(some.map((s) => purchase(s.number)))).some((p) => p?.stage !== "accepted") || null;
        // Nothing of these: the next ones may be paid all the same.
        await act(M.settleMany(some.map((s) => s.number)), "Collect your earnings", moved).catch((e) => { if (e.code !== "refused") throw e; });
      }
      const [then, left] = [await Promise.all(all.map((s) => purchase(s.number))), (await waiting()).map((s) => s.number)];
      return { cents: then.reduce((n, p) => n + (p?.stage === "paid" ? p.amount : 0), 0), left };
    },
    /**
     * Own works on sale into the corner, at most 20: the ledger gives each
     * the lowest free place, in this order, then their offers say so (second
     * confirmation). A price above what the place allows comes down to it:
     * the answer names them, [{ id, place, price }]. After a break the same
     * call goes on.
     */
    async enter(ids) {
      const works = new Map((await single()).map((o) => [o.id, o])), all = [].concat(ids);
      if (!all.length || all.length > M.MOST_AT_ONCE || new Set(all).size !== all.length || all.some((id) => !works.has(id))) throw fail("field", "works");
      const places = () => Promise.all(all.map(placeOf));
      const open = (await places()).flatMap((p, i) => (p === null ? [all[i]] : []));
      if (open.length) {
        const { places: most, taken } = await shop();
        if (most - taken < open.length) throw fail("corner-full", Math.max(0, most - taken));
        await act(M.enter(open.map(fromHex)), "Into the 1-cent corner", async () => (await places()).every((p) => p !== null) || null);
      }
      const put = (await places()).map((place, i) => ({ ...works.get(all[i]), ...inCorner(place, works.get(all[i]).price) }));
      await change({ put });
      return put.map((o) => ({ id: o.id, place: o.corner, price: o.price }));
    },
    /**
     * Out of the corner again, at most 20; for who has shown an ID. The
     * offers first: hosts take none that names a place the ledger does not
     * have. A package of the corner that holds one of them goes out as well,
     * and so does what was taken down: it still is on the list.
     */
    async outOf(ids) {
      const all = [].concat(ids);
      if (!all.length || all.length > M.MOST_AT_ONCE || new Set(all).size !== all.length) throw fail("field", "works");
      if (await selling() !== "freely") throw fail("in-corner");
      const own = (await read("own", me())).filter((o) => o.offer.corner && (all.includes(o.offer.id) || o.offer.parts?.some((p) => all.includes(p))));
      if (own.length) await change({ put: own.map((o) => ({ ...o.offer, corner: null })) });
      const there = async () => (await Promise.all(all.map(placeOf))).flatMap((p, i) => (p === null ? [] : [all[i]]));
      const now = await there();
      if (now.length) await act(M.leave(now.map(fromHex)), "Out of the 1-cent corner", async () => !(await there()).length || null);
    },
    /** Many files put on sale in one go: the queue of upload.js. */
    upload: queue,
    /**
     * The own digital works and packages: [{ hash, offer, removed, key, queue }]. `key`:
     * whether this phone can send buyers the key – else the phone that put
     * it on sale has to, or the file is uploaded once more here. `queue`:
     * where the upload stands with it, or null.
     */
    async onSale() {
      await queue.list();
      const works = (await read("own", me())).filter((o) => o.offer.kind === "work");
      return Promise.all(works.map(async (o) => ({ ...o, key: isLocked(o.offer) && await ask("hasKeys", me(), o.offer.id), queue: queue.stateOf(o.offer.id) })));
    },

    /**
     * What could be sold together (packages.js): [{ size, category, works:
     * [id], price }] of the works on sale, without what is a package already.
     */
    async suggest() {
      const there = (await read("own", me())).map((o) => o.offer.parts ?? []).filter((p) => p.length);
      return suggest(await single(), there);
    },
    /**
     * Sells own works together: `given` = { works: [id] in the order to show,
     * title, price, declared } and, if not the same as the works', text,
     * lang, category, age, photos; `photos`: the `data` of new ones. The
     * ledger registers the package once (first confirmation), then it goes on
     * the shelf (second). After a break the same call goes on. Answers { id,
     * hosts }. The works stay on sale alone. Of works that all stand in the
     * 1-cent corner it stands there too, for at most what their places allow
     * together – unless a seller who has shown an ID asks more. On a package that is on sale
     * already: changes what `given` names, and nothing else.
     */
    async pack({ works, sure = false, ...given }, photos = []) {
      const all = new Map((await single()).map((o) => [o.id, o])), parts = works.map((id) => all.get(id));
      if (parts.length < 2 || parts.length > M.MOST_IN_PACKAGE || parts.some((p) => !p) || new Set(works).size !== works.length) throw fail("field", "parts");
      const mine = await first(), ids = works.map(fromHex), name = M.packageName(mine, ids), id = hex(name);
      const own = await read("own", me()), old = own.find((o) => o.offer.id === id)?.offer;
      const least = ageFor(parts.map((p) => p.age), rules.ages);
      const offer = { kind: "work", category: mostly(parts.map((p) => p.category)), lang: parts[0].lang, age: least, ...old, ...given, id, parts: works, work: null, sample: null };
      const steps = parts.every((p) => p.corner) ? parts.reduce((n, p) => n + p.corner, 0) : 0;
      const fits = offer.price <= steps * rules.corner.step;
      offer.corner = steps && fits ? steps : null;
      // Who has shown no ID sells nothing outside the corner, and nothing in it for more.
      const how = await selling();
      if (how.startsWith("no-")) throw fail(how);
      if (offer.corner === null && how === "corner") throw steps ? fail("field", "price") : fail("no-id");
      // The registry never forgets a package: first all that could keep it
      // off the shelf, or its buyers from their keys.
      if (offer.age !== least && !(least !== null && offer.age > least) && !(least === null && offer.age === Math.max(...rules.ages))) throw fail("field", "age");
      if (!old) {
        if (own.length >= rules.most) throw fail("too-many", rules.most);
        for (const p of parts) if (!await ask("hasKeys", me(), p.id)) throw fail("no-key", p.title);
      }
      const doubt = await lookOver(offer);
      if (doubt && !sure) throw fail("doubt", `${doubt.reason}/${doubt.words}`);
      const there = async () => M.decodePackage(await D.read(M.at.packed(name)));
      if (!await there()) await act(M.pack(ids), "Sell works together", there);
      return { id, hosts: await change({ put: [offer] }, photos) };
    },
    /** The offers of a seller (else the own) that hold a work: what ends when the own work ends, or is marked for older people than they are. */
    async packagesWith(item, seller = me()) {
      const all = seller === me() ? await read("own", seller) : (await read("find", JSON.stringify({ seller, count: rules.most }))).found;
      return all.filter((o) => o.offer.parts?.includes(item));
    },
    /** What is in a package somebody looks at: { works: [found] in the seller's order, alone: cents they cost one by one }. */
    async inside({ seller, offer }) {
      const { found } = await read("find", JSON.stringify({ seller, count: rules.most }));
      const works = (offer.parts ?? []).map((id) => found.find((f) => f.offer.id === id)).filter(Boolean);
      return { works, alone: works.reduce((n, f) => n + f.offer.price, 0) };
    },

    /** One purchase or sale as the ledger has it now: `{ number, … }`, or null. `s`: { number, order, mine }. */
    async sale({ number, order, mine: side }) {
      if (number === null || number === undefined) return side === "bought" ? read("stands", order) : null;
      const p = await purchase(number);
      return p && p.order === order ? { number, ...p } : null;
    },
    /** Purchases and sales of this account on the ledger, the newest first: { number, …, mine: "bought" | "sold" }. */
    async sales() {
      const accounts = await mine();
      const numbers = new Set();
      for (const a of accounts) for (const k of await D.under(M.at.salesOf(fromHex(a)))) numbers.add(M.saleNumber(k));
      const all = await Promise.all([...numbers].sort((a, b) => b - a).map(async (number) => {
        const p = await purchase(number);
        return p && { number, ...p, mine: accounts.includes(p.buyer) ? "bought" : "sold" };
      }));
      return all.filter(Boolean);
    },
    /**
     * A sale with what the buyer wrote: { sale, address, note, delivery,
     * offer, fits }. Unless `fits` is true, nothing is to be sent: the
     * payment is not what the offer asks; `giveBack` returns it. „offer":
     * this phone does not know the version of the offer, another one of the
     * same person may.
     */
    ordered: (order) => read("ordered", me(), order),
    /**
     * Sent, or ready for download; `text`: number of the parcel, or where the
     * download is. The buyer of a locked work gets its key, from the phone
     * that has it. The ledger comes first: a sale it does not have as sent
     * can still be cancelled, and what a buyer has read cannot be taken
     * back. Called again, it only repeats the words to the buyer.
     */
    async sent(order, text = "") {
      const { sale, fits, offer } = await this.ordered(order);
      // A version of the offer this phone never saw: the seller's other
      // phone, which made it, can compare.
      if (fits === "offer") throw fail("unknown-offer");
      // Paid otherwise than offered: nothing is sent, `giveBack` returns it.
      if (fits !== true) throw fail("other-purchase", String(fits));
      if (sale.stage === "refunded") throw fail("other-purchase", "stage");
      // A package has its keys in one answer: all of them, or it is no delivery.
      // Asked before the ledger has it as sent: then the buyer cannot cancel any more.
      const locked = isLocked(offer), key = locked && await ask("canSend", me(), order);
      if (locked && !key && (!text || offer.parts?.length)) throw fail("no-key");
      const there = until(sale.number, ["sent", "complained", "accepted", "paid"]);
      const now = await there() ?? await act(M.sent(sale.number), "Mark as sent", there);
      if (key) told(await read("sendKey", me(), order));
      if (text) told(await read("answer", me(), order, sale.delivery === "digital" ? "download" : "sent", text));
      return now;
    },
    /** A word to the buyer about an order. */
    reply: async (order, text) => told(await read("answer", me(), order, "note", text)),
    giveBack: (number) => act(M.giveBack(number), "Give back", until(number, ["refunded"])),

    // ------------------------------------------------------------ buying

    /** Cents of a Capita an offer costs delivered this way ("digital", "pick-up", "shipping" to `country`). */
    cost: ({ seller, hash }, way, country) => ask("cost", seller, hash, way, country || undefined, undefined),
    /**
     * Buys: `choice` = { delivery, country, address, note, cost } – `cost` is
     * what the screen showed; another price is refused. The Capita are held
     * in the buyer's account until `received`, or until the time is over.
     * Answers the purchase with `told`: whether a host has the letter to the
     * seller already (else `round` brings it).
     *
     * Before the ledger is asked, the order is in the phone's store: a
     * purchase whose answer got lost is found again (`bought`, `round`).
     * Whoever then taps again does not pay twice: the purchase found is
     * answered, with `again: true`. That is asked once more when the number
     * of the new payment is set: what comes later cannot come beside it
     * (core/device.js `act`).
     *
     * `choice.ticket`: the order of a listening ticket whose price comes off
     * (`keep` asks for it). The order's number is then the same each time,
     * so the ledger takes it once; a payment under way is never forgotten.
     */
    async buy({ seller, hash, offer }, { cost, ...choice }) {
      if (choice.ticket && offer) {
        const there = await late({ seller, item: offer.id });
        if (there) {
          const told = await letter(there.order).then(() => true, () => false);
          return { ...there, again: true, told };
        }
      }
      const pay = await read("order", JSON.stringify({ buyer: me(), seller, hash, ...choice }));
      const found = async (sale) => {
        try { await letter(sale.order); } catch { return { ...sale, again: true, told: false }; }
        return { ...sale, again: true, told: true };
      };
      const underWay = unseen().includes(pay.order);
      const forget = async () => { if (!underWay) await ask("forget", pay.order); };
      let before;
      try {
        before = await late(pay);
        if (!before && pay.amount !== cost) throw fail("price", String(pay.amount));
      } catch (e) { await forget(); throw e; }
      if (before) {
        await forget();
        return found(before);
      }
      const earlier = unseen().filter((o) => o !== pay.order);
      mark(pay.order, true);
      flag("unseen", pay.order, true);
      const words = { ...pay, seller: fromHex(pay.seller), item: fromHex(pay.item), order: fromHex(pay.order) };
      let sale;
      try {
        sale = await act(M.buy(words), "Buy", () => read("stands", pay.order), async () => {
          if (await late(pay, true)) throw fail("again");
        });
      } catch (e) {
        before = await late(pay).catch(() => null);
        if (!before) throw e;
        return before.order === pay.order ? { ...await found(before), again: false } : found(before);
      }
      flag("unseen", pay.order, false);
      await lib.paid(pay.order).catch(() => {});
      // This one was taken: what was sent before it and is not there now
      // cannot come any more. What is there stays, until its thing is
      // bought again.
      for (const o of earlier) {
        try { await read("stands", o); } catch (e) {
          if (["not-bought", "other-purchase", "gone"].includes(e.code)) flag("unseen", o, false);
        }
      }
      try { await letter(pay.order); } catch { return { ...sale, told: false }; }
      return { ...sale, told: true };
    },
    /** What was ordered on this phone: [{ order, seller, amount, delivery, at, offer }]. */
    bought: () => read("bought"),
    /** Where an order stands on the ledger (`number`, `stage`, `due` …). */
    stands: (order) => read("stands", order),
    /** What the seller answered: [{ about, at, text }]. */
    async answers(order) {
      const all = await read("answers", order);
      if (all.some((a) => a.about === "key")) await lib.takeKeys(order).catch(() => {});
      return all;
    },
    /** Whether a key is still to come for something bought; `fetchKeys` looks for it. Tells without opening the market. */
    lacksKeys: () => [...lib.lacks(), ...move.waiting()],
    async fetchKeys() { await move.look().catch(() => {}); await lib.takeKeys(); },
    /**
     * Received, all fine: the seller is paid at once. Here and in the next
     * two: `known`, the number of the sale on the ledger, for a purchase made
     * on another phone of the member; else this phone's order tells it.
     */
    async received(order, known = null) {
      const number = await numberOf(order, known);
      return act(M.confirm(number), "Received", until(number, ["accepted", "paid"]));
    },
    /**
     * Something is wrong. The ledger gets the hash of the words; the words
     * stay here for whoever decides. `works`: which ones of a package are
     * meant. It was one price: a refund gives back all of it.
     */
    async complain(order, words, works = [], known = null) {
      const number = await numberOf(order, known);
      const text = JSON.stringify({ order, words, ...(works.length ? { works } : {}) });
      const reason = await sha256(enc.encode(text));
      // Before the ledger hears of it, sealed as everything here: it has only their hash.
      await db.step({ put: [[WORDS + order, enc.encode(text)]], drop: [] });
      const sale = await act(M.complain(number, reason), "Complain", until(number, ["complained"]));
      return { ...sale, reason: hex(reason), text };
    },
    /** What the buyer wrote then, or "". */
    async complaint(order) {
      await ready();
      const [, bytes] = (await db.entries()).find(([name]) => name === WORDS + order) ?? [];
      return bytes ? JSON.parse(new TextDecoder().decode(bytes)).words : "";
    },
    /**
     * Words about a quarrel, for those who decide (ADR 0196, features/cases;
     * crates/capita-market/src/door.rs says what each answers).
     */
    hearing: Object.freeze({
      desk: () => read("hearingDesk", me()),
      write: (w) => ask("writeWords", me(), JSON.stringify(w)),
      look: (subject) => read("hearing", me(), JSON.stringify(subject)),
      /** What the own offer of this item (or any offer one sees) is called, or null. */
      title: async (item) => (await read("own", me())).find((o) => o.offer.id === item)?.offer.title ?? null,
    }),
    /** Reports on their way to the board (ADR 0196; features/report writes them, features/cases reads them). */
    reports: Object.freeze({
      /** So many members the board has; without any, nobody reads a report. */
      board: async () => Q.decodeBoard(await D.read(Q.at.board())).length,
      /** { draft, challenge }: what the account's key has to sign. `r`: { about, cause, words }. */
      write: async (r) => JSON.parse(await ask("writeReport", me(), JSON.stringify(r), hex(D.keyRaw()))),
      /** { board, noDesk, reached }: to whom it came. May be repeated. */
      tell: (draft, proof) => read("tellReport", draft, proof),
      /** For a member of the board: what was reported, the most pressing first. */
      all: () => read("reports", me()),
      /** What the board decided about an offer: 1 taken down, 0 it stays, null nothing. */
      decided: async (hash) => Q.decodeOutcome(await D.read(Q.at.offer(hash))),
      /** A registered work: { seller, stolen, number (of the open report), held } or null. */
      async work(item) {
        const [w, n] = await Promise.all([D.read(M.at.work(fromHex(item))).then(M.decodeWork), D.read(M.at.reportOf(fromHex(item)))]);
        const number = n ? M.decodeNumber(n) : null;
        return w && { ...w, number, held: number === null ? null : M.decodeCase(await D.read(M.at.works(number))) };
      },
      /** Says on the ledger that a registered work is not its seller's. Answers the number of the case. */
      async steal(item, words) {
        const salt = crypto.getRandomValues(new Uint8Array(32));
        const reason = new Uint8Array(await crypto.subtle.digest("SHA-256", concat(salt, enc.encode(words))));
        const mine = await D.read(M.at.first(fromHex(me()))).then((b) => (b ? hex(b) : me()));
        return act(M.report(fromHex(item), null, reason), "Report", async () => { const w = await this.work(item); return w?.held?.finder === mine ? { number: w.number, due: w.held.due } : null; });
      },
      /** What a finder still gets for a case: { left (cents), full (others may have pushed it out) }, left null: nothing there. */
      async reward(seller, number) {
        const all = M.decodeRewards(await D.read(M.at.rewards(fromHex(seller))));
        return { left: all.find((r) => r.case === number)?.left ?? null, full: all.length >= M.MOST_REWARDS };
      },
    }),
    /** Not sent in time: the Capita are free again. */
    async cancel(order, known = null) {
      const number = await numberOf(order, known);
      return act(M.cancel(number), "Cancel the purchase", until(number, ["refunded"]));
    },
    forget: async (order) => { await ask("forget", order); mark(order, false); flag("unseen", order, false); },

    /**
     * The regular round while the app is in front: brings letters that
     * reached no host yet – first, a seller waits for them –, then takes new
     * offers. Answers the orders still waiting.
     */
    async round() {
      for (const order of untold()) {
        try { await letter(order); } catch { /* not paid (yet), or no host: the next round */ }
      }
      await this.sync();
      if (listen.ringIsOwed()) await listen.giveRings().catch(() => {});
      await listen.open().catch(() => {});
      await lib.takeKeys().catch(() => {});
      await move.round().catch(() => {});
      return untold();
    },

    // --------------------------------------------- listening tickets (tickets.js)
    ...listen.calls,

    // --------------------------------------------- what was bought (library.js)
    ...lib.calls,

    // --------------------------------------------- another phone of this person (move.js)
    ...move.calls,
  });
  return engine;
}
