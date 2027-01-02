// SPDX-License-Identifier: AGPL-3.0-only
// The market of the demo: made-up offers (examples.js), looked through and
// played with on this phone alone. It answers the calls of the real engine
// that the screens use (market.js), so the screens do not know which one
// they have; tests/shelf.test.mjs compares the two. Nothing is bought, no
// money moves, nobody else sees what is put on this shelf.
//
// Whether one can play at buying and selling says `open` (index.js): while
// the market is closed, only when `app.market.play` of rules/app.toml is on.
import { examples } from "./examples.js";
import { RULES } from "./rules.js";
import { shownAs } from "./logic.js";
import { suggest } from "./packages.js";
import { contentOf, madeUp, songsOf } from "./played.js";
import { small } from "./photo.js";
import * as P from "../../chain/price.js";
import { hex } from "../../chain/keys.js";

const fail = (code, about = "") => Object.assign(new Error(`market: ${code}`), { code, about });
export const ME = "demo";
const DAY = 86400;
const fold = (s) => String(s).toLowerCase().normalize("NFD").replace(/\p{M}/gu, "").replace(/ß/g, "ss");
const random = () => hex(crypto.getRandomValues(new Uint8Array(32)));

export function play({ store, lang, open = false, now = () => Math.floor(Date.now() / 1000), rules = RULES, draw }) {
  const json = (name, other) => { try { return JSON.parse(store.get(name) ?? "null") ?? other; } catch { return other; } };
  const keep = (name, v) => store.set(name, JSON.stringify(v));
  const own = () => json("play.own", []);
  const sales = () => json("play.sales", []);
  const today = () => Math.floor(now() / DAY);
  /** Photos of this run; after a reload the drawing stands there. */
  const pictures = new Map();
  let tell = () => {}, queue = [], count = 0;

  const all = () => [...own().map((o) => ({ seller: ME, hash: o.offer.id, way: "own", offer: o.offer })), ...examples(lang(), today())];
  const closed = () => { if (!open) throw fail("closed"); };
  const asks = (o) => (o.gift ? 0 : o.price);
  function takes(q, f) {
    const o = f.offer, words = fold(q.words ?? "").split(/\s+/).filter(Boolean), text = ` ${fold(`${o.title} ${o.text} ${o.place}`).replace(/[^\p{L}\p{N}]+/gu, " ")}`;
    return (!q.kind || q.kind === o.kind) && (!q.categories?.length || q.categories.includes(o.category)) && (!q.corner || o.corner !== null) && (!q.tickets || o.ticket !== null) && (!q.gifts || o.gift)
      && (!q.seller || q.seller === f.seller) && !json("hidden", []).includes(f.seller) && (q.max === undefined || asks(o) <= q.max)
      && (!q.country || o.kind !== "thing" || o.post.some((p) => p.to === null || p.to === q.country) || (o.pickUp && o.country === q.country))
      && (!q.near || (o.pickUp && ` ${fold(o.place)}`.includes(` ${fold(q.near)}`))) && words.every((w) => text.includes(` ${w}`));
  }
  const ORDER = { best: (a, b) => b.offer.since - a.offer.since, newest: (a, b) => b.offer.since - a.offer.since, cheapest: (a, b) => asks(a.offer) - asks(b.offer), dearest: (a, b) => asks(b.offer) - asks(a.offer) };
  const set = (order, more) => {
    let found = null;
    keep("play.sales", sales().map((s) => (s.order === order ? (found = { ...s, ...more }) : s)));
    if (!found) throw fail("not-bought");
    return found;
  };
  const put = (offers) => {
    const at = new Map(own().map((o) => [o.offer.id, o]));
    for (const o of offers) at.set(o.id, { hash: o.id, removed: false, offer: { photos: [], work: null, sample: null, listen: null, age: null, label: null, parts: [], corner: null, ticket: null, gift: false, since: today(), ...o } });
    keep("play.own", [...at.values()]);
    return [{ host: ME, changed: null }];
  };
  const works = () => own().map((o) => o.offer).filter((o) => o.work && !o.parts.length && !o.ticket);

  /** The made-up library, and what was bought in play: of those there is no file. */
  function shelf() {
    const got = madeUp(lang(), now()), off = json("play.off", []);
    const mine = sales().filter((s) => s.mine === "bought" && s.offer?.kind === "work" && s.stage !== "refunded" && !s.offer.ticket);
    const works = mine.map((s) => ({ order: s.order, item: s.offer.id, nr: 1, title: s.offer.title, category: s.offer.category, lang: s.offer.lang, from: null, at: s.bought, here: false, ending: null, key: false, bytes: null }));
    return { ...got, works: [...works, ...got.works.map((w) => (off.includes(w.item) ? { ...w, here: false } : w))] };
  }
  const HOUR = 3600;

  return Object.freeze({
    isPlay: true,
    isOpen: () => open,
    rules,
    open: async () => {},
    close: async () => {},
    async leave() { for (const n of ["play.own", "play.sales", "play.off", "play.heard", "places", "hidden"]) store.del(n); },
    sync: async () => [],
    round: async () => [],

    async find(q = {}) {
      const list = all().filter((f) => takes(q, f)).sort(ORDER[q.sort ?? "best"]);
      return { total: list.length, found: list.slice(q.from ?? 0, (q.from ?? 0) + (q.count ?? 50)), tiers: [] };
    },
    async photo(sha256) { const data = pictures.get(sha256); if (!data) throw fail("gone"); return new Blob([data]); },
    async sample({ offer }) {
      const got = contentOf(offer.id, lang());
      if (!got || offer.category !== 1) throw fail("reader");
      return { kind: "sound", blob: new Blob([got.bytes], { type: "audio/wav" }), subtitles: [] };
    },
    hide(seller, yes = true) { keep("hidden", [...json("hidden", []).filter((s) => s !== seller), ...(yes ? [seller] : [])]); },
    async inside({ seller, offer }) {
      const parts = offer.parts.map((id) => all().find((f) => f.seller === seller && f.offer.id === id)).filter(Boolean);
      return { works: parts, alone: parts.reduce((n, f) => n + f.offer.price, 0) };
    },

    async recommend(country, text) {
      const price = P.parsePrice(text), level = price ? await this.level(country) : null;
      return level && (P.toCapita(level, price) || null);
    },
    async level(country) { try { return P.level(await P.levels(), await P.rates(store), country); } catch { return null; } },

    selling: async () => (open ? "freely" : "no-id"),
    funds: async () => 5000,
    async addPhoto(file) {
      const data = await small(file, rules.photoBytes, draw), sha256 = hex(new Uint8Array(await crypto.subtle.digest("SHA-256", data)));
      pictures.set(sha256, data);
      return { photo: { sha256, bytes: data.length }, data };
    },
    async lookOver(offer) {
      const title = ` ${fold(offer.title).replace(/[^\p{L}\p{N}]+/gu, " ")} `;
      for (const [reason, word] of rules.bannedWords.map((w) => w.split("/"))) {
        const re = new RegExp(` ${word.split("*").map((x) => x.replace(/[^\w ]/g, "")).join("[^ ]*")} `);
        if (re.test(title)) throw fail("banned", `${reason}/${word}`);
      }
      return null;
    },
    own: async () => own(),
    until: async () => (own().length ? today() + rules.days : undefined),
    async publish(offers, photos = []) {
      closed();
      for (const data of photos) pictures.set(hex(new Uint8Array(await crypto.subtle.digest("SHA-256", data))), data);
      return put([].concat(offers));
    },
    async end(ids) { keep("play.own", own().filter((o) => !ids.includes(o.offer.id))); return []; },
    renew: async () => [],

    corner: async () => ({ selling: open ? "freely" : "no-id", step: rules.corner.step, days: rules.corner.showIdWithinDays, places: rules.corner.places, taken: own().filter((o) => o.offer.corner).length, free: 1 + own().filter((o) => o.offer.corner).length, buyers: 0, waiting: { cents: 0, sales: [], until: null } }),
    collect: async () => ({ cents: 0, left: [] }),
    async enter(ids) { closed(); put(works().filter((o) => ids.includes(o.id)).map((o, i) => ({ ...o, corner: i + 1 }))); return []; },
    async outOf(ids) { put(works().filter((o) => ids.includes(o.id)).map((o) => ({ ...o, corner: null }))); },
    onSale: async () => own().filter((o) => o.offer.kind === "work").map((o) => ({ ...o, key: true, queue: null })),
    packagesWith: async (id) => own().filter((o) => o.offer.parts.includes(id)),
    suggest: async () => suggest(works().map(({ id, price, category }) => ({ id, price, category })), own().map((o) => o.offer.parts).filter((p) => p.length)),
    async pack({ works: parts, title, price }) {
      closed();
      const first = works().find((o) => o.id === parts[0]), id = random();
      put([{ ...first, id, title, price, text: "", parts, work: null, sample: null, corner: null, declared: true, photos: [] }]);
      return { id, hosts: [] };
    },
    listenable: async () => works().filter((o) => [1, 2].includes(o.category)).map((o) => ({ id: o.id, title: o.title, ready: !!o.listen })),
    async prepareListening() { closed(); const put2 = works().filter((o) => [1, 2].includes(o.category)); put(put2.map((o) => ({ ...o, listen: { id: random(), bytes: 1 } }))); return { done: put2.map((o) => o.id), left: [] }; },
    ticketProposal: () => ({ minutes: rules.tickets.lengthMinutes, price: rules.tickets.price, longest: rules.tickets.longestMinutes }),
    async offerTicket({ title, minutes, price }) { closed(); const id = random(); put([{ kind: "work", category: 1, title, text: "", lang: lang(), price, id, work: { id: random(), bytes: 1 }, ticket: minutes, post: [], place: "", country: null, pickUp: false, declared: true }]); return { id, hosts: [], ring: true }; },

    /** The way of files, played: nothing is made of them, each is on sale one step later. */
    upload: Object.freeze({
      list: async () => [...queue],
      watch(fn) { tell = fn; },
      async add(files, given = {}) {
        const fresh = [...files].map((f, i) => ({ n: ++count, name: f.name, title: f.name.replace(/\.[^.]{1,8}$/, "").replace(/[_\s]+/g, " ").slice(0, rules.titleChars), text: given.text ?? "", lang: given.lang, category: given.category ?? 9, label: given.label ?? null, age: given.age ?? null,
          price: typeof given.price === "number" ? given.price : given.price.from + given.price.by * i, state: f.size ? "waiting" : "refused", why: f.size ? null : "empty", about: "", held: null, due: null, lowered: null, needsFile: false }));
        queue.push(...fresh);
        return fresh;
      },
      async change() { throw fail("gone"); },
      async object() { throw fail("gone"); },
      async again() { return 0; },
      async remove(...ns) { queue = queue.filter((r) => !ns.includes(r.n)); tell([...queue]); },
      isRunning: () => false,
      async stop() {},
      async run() {
        closed();
        const go = queue.filter((r) => r.state === "waiting");
        put(go.map((r) => ({ id: random(), kind: "work", category: r.category, title: r.title, text: r.text, lang: r.lang, price: r.price, label: r.label, age: r.age, work: { id: random(), bytes: 1 }, post: [], place: "", country: null, pickUp: false, declared: true })));
        queue = queue.map((r) => (r.state === "waiting" ? { ...r, state: "done" } : r));
        tell([...queue]);
        return [...queue];
      },
    }),

    library: async () => shelf(),
    lacksKeys: () => [],
    lost: async () => ({ all: 0, asked: 0 }),
    askSellers: async () => ({ asked: 0 }),
    fetchFrom: async () => { throw fail("closed"); },
    handOver: async () => { throw fail("closed"); },
    fetchKeys: async () => {},
    has: async (ids) => ids.filter((id) => shelf().works.some((w) => w.item === id)),
    async openWork(order, item, tell = () => {}) {
      const w = shelf().works.find((x) => x.order === order && x.item === item), got = w?.key && contentOf(item, lang());
      if (!got) throw fail("ticket", "waiting");
      tell(1);
      keep("play.off", json("play.off", []).filter((x) => x !== item));
      return { blob: new Blob([got.bytes], { type: shownAs(w.ending).mime }), ...shownAs(w.ending), ending: w.ending, title: w.title, author: null, chapters: got.chapters, subtitles: [], hosts: [], stays: true };
    },
    async offPhone(order, item) { keep("play.off", [...json("play.off", []), item]); },
    placeIn: (order, item) => json("places", {})[`${order}-${item}`]?.[0] ?? 0,
    setPlace(order, item, at) { keep("places", { ...json("places", {}), [`${order}-${item}`]: [Math.round(at), now()] }); },
    async listening() {
      const begun = json("play.heard", null), left = begun === null ? HOUR : Math.max(0, begun + HOUR - now());
      return { left, begun: begun !== null, songs: songsOf(lang(), now()) };
    },
    async song(order, { offer }, tell = () => {}) {
      if (json("play.heard", null) === null) keep("play.heard", now());
      tell(1);
      return { blob: new Blob([contentOf(offer.id, lang()).bytes], { type: "audio/wav" }), ...shownAs("wav"), ending: "wav", title: offer.title, author: null, chapters: [], subtitles: [], hosts: [], stays: false };
    },
    keepCost: async ({ offer }) => Math.max(0, offer.price - 10),
    async keep(order, { seller, offer }, { cost }) { closed(); return this.buy({ seller, offer }, { delivery: "digital", cost }); },

    cost: async ({ offer }, way) => { if (offer.gift) throw fail("field", "gift"); return offer.price + (way === "shipping" ? rules.effortFee : 0); },
    async buy({ seller, offer }, { delivery, cost, address = "", note = "" }) {
      closed();
      const s = { number: sales().length + 1, order: random(), buyer: ME, seller, item: offer.id, amount: cost, delivery, stage: "waiting", blamed: false, bought: now(), due: now() + 7 * DAY, mine: "bought", offer, address, note };
      keep("play.sales", [s, ...sales()]);
      return { ...s, told: true, again: false };
    },
    bought: async () => sales().map((s) => ({ order: s.order, seller: s.seller, amount: s.amount, delivery: s.delivery, at: s.bought, offer: s.offer })),
    sales: async () => sales(),
    async sale({ order }) { return sales().find((s) => s.order === order) ?? null; },
    async answers(order) { const s = sales().find((x) => x.order === order); return s && s.stage !== "waiting" ? [{ about: "sent", at: s.bought, text: "RR 123 456 789" }] : []; },
    async ordered(order) { const s = sales().find((x) => x.order === order); return { sale: s, address: s.address, note: s.note, delivery: s.delivery, offer: s.offer, fits: true }; },
    // The number of the sale, which the real one takes for a purchase of another phone, is not needed here.
    received: async (order) => set(order, { stage: "paid" }),
    async complain(order, words, parts = []) { return { ...set(order, { stage: "complained", due: now() + 60 * DAY }), reason: "", text: JSON.stringify({ order, words, works: parts }) }; },
    complaint: async () => "",
    cancel: async (order) => set(order, { stage: "refunded" }),
    sent: async (order) => set(order, { stage: "sent" }),
    reply: async () => [],
    async giveBack(number) { return set(sales().find((s) => s.number === number)?.order, { stage: "refunded" }); },
  });
}
