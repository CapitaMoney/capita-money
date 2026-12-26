// SPDX-License-Identifier: AGPL-3.0-only
// The library (task 2.82, ADR 0183): what was bought here, kept on this
// phone. The Rust module keeps the sellers' keys, fetches the locked file
// and opens it (crates/capita-market, phone/library.rs); here it passes the
// safety check (ADR 0161), and then it stays in the phone's store with what
// a player shows of it. No locks (drm-concept): once it is here, it opens
// without a network, and a copy can be saved.
//
// market.js puts these calls among its own.
import { shownAs } from "./logic.js";

const fail = (code, about = "") => Object.assign(new Error(`market: ${code}`), { code, about });
const enc = new TextEncoder(), dec = new TextDecoder();
/** Names in the phone's store, which the Rust side does not see: the opened file, and what is known of a work. */
export const FILES = "lib-";
const WORK = "app-lib-";
/** Pieces of a song asked for at once, 256 KiB each (crates/capita-market, tickets.rs). */
const AT_ONCE = 4;
/** Places kept where somebody stopped. */
const PLACES = 300;
/** Days a seller's key is asked for: the ledger ended the sale before (`market.escrow`), and hosts keep its letters some time longer. */
const ASKED_DAYS = 75, DAY = 86_400;

/**
 * `ask`, `read`, `kept`, `keep`: as in market.js; `db()`: the store that is
 * open; `goods`: a goods.js of its own; `engine()`: `bought`, `sales`,
 * `inside` of the engine; `unseen()`: orders nobody saw on the ledger yet;
 * `isFile(item)`: whether the registry has it as a work or a package;
 * `pause`: ms between two looks how far a file is.
 */
export function library({ ask, read, ready, db, kept, keep, goods, engine, unseen = () => [], isFile = async () => true, pause = 400 }) {
  const nameOf = (order, item) => `${order}-${item}`;
  /** What the store says of each work, by nameOf; of the store it was read from. */
  let known = null, whose = null;
  async function records() {
    await ready();
    const now = db();
    if (known && whose === now) return known;
    const all = new Map();
    for (const [name, bytes] of await now.entries()) {
      if (!name.startsWith(WORK)) continue;
      try { all.set(name.slice(WORK.length), JSON.parse(dec.decode(bytes))); } catch { /* not of this app */ }
    }
    if (db() !== now) throw fail("other-account");
    [known, whose] = [all, now];
    return all;
  }
  /** Keeps what is known of works, and of the account it belongs to alone. */
  async function note(store, some) {
    if (db() !== store) throw fail("other-account");
    const all = await records();
    await store.step({ put: some.map(([name, r]) => [WORK + name, enc.encode(JSON.stringify(r))]), drop: [] });
    for (const [name, r] of some) all.set(name, r);
  }
  /** The file goes, what the work is called stays. */
  async function drop(names) {
    const store = db(), all = await records();
    await store.keepFiles({ drop: names.map((n) => FILES + n) });
    const put = names.filter((n) => all.has(n)).map((n) => [n, { title: all.get(n).title, category: all.get(n).category, lang: all.get(n).lang }]);
    if (put.length) await note(store, put);
  }

  /** The works of a purchase: { item, title, category, lang }; the words of a package's works are kept, its seller may take them off the shelf. */
  async function worksOf(b, all) {
    const { offer } = b;
    if (!offer.parts?.length) return listed(b, all);
    const lacks = offer.parts.filter((id) => !all.has(nameOf(b.order, id)));
    if (lacks.length) {
      const { works } = await engine().inside({ seller: b.seller, offer }).catch(() => ({ works: [] }));
      const put = works.filter((w) => lacks.includes(w.offer.id)).map(({ offer: { id, title, category, lang } }) => [nameOf(b.order, id), { title, category, lang }]);
      if (put.length) await note(db(), put).catch(() => {});
    }
    return listed(b, all);
  }
  /** The same from what is kept alone. */
  function listed({ order, offer }, all) {
    if (!offer.parts?.length) return [{ item: offer.id, nr: 1, title: offer.title, category: offer.category, lang: offer.lang }];
    return offer.parts.map((item, i) => {
      const r = all.get(nameOf(order, item));
      return { item, title: r?.title ?? null, nr: i + 1, category: r?.category ?? offer.category, lang: r?.lang ?? offer.lang };
    });
  }
  /** Works that are on their way, by nameOf: asked for twice, they are fetched once, also when nobody waits at the screen any more. */
  const coming = new Map();
  async function bring(order, item, tell) {
    const name = nameOf(order, item), store = db();
    const look = setInterval(() => { read("onItsWay", order, item).then((is) => { if (is) tell(is[0] / is[1]); }, () => {}); }, pause);
    let bytes;
    try { bytes = await ask("openBought", order, item); } catch (e) {
      if (isGone(e)) await drop([name]).catch(() => {});
      throw e;
    } finally { clearInterval(look); }
    tell(1);
    if (db() !== store) throw fail("other-account");
    const { title, ...inside } = await goods.inside(new Blob([bytes]));
    const blob = new Blob([bytes], { type: shownAs(inside.ending).mime });
    const was = (await records()).get(name), offer = (await engine().bought()).find((b) => b.order === order)?.offer;
    const own = offer && !offer.parts?.length ? offer : null;
    const record = { title: was?.title ?? own?.title ?? title, category: was?.category ?? own?.category ?? offer?.category, lang: was?.lang ?? own?.lang ?? offer?.lang, ...inside, bytes: bytes.length };
    if (db() !== store) throw fail("other-account");
    let stays = true;
    try {
      await store.keepFiles({ put: [[FILES + name, blob]] });
      await note(store, [[name, record]]);
    } catch (e) {
      if (e.code === "other-account") throw e;
      stays = false;
      // Without its record nobody would find the file, or could take it off.
      await store.keepFiles({ drop: [FILES + name] }).catch(() => {});
    }
    // A browser that needs room deletes others first; the keys lie here too.
    if (stays) globalThis.navigator?.storage?.persist?.().catch(() => {});
    return { ...answer(blob, record), stays };
  }

  /** Whether the seller sends files for it: the rest comes as words or a link, and stands in the purchase. */
  const isLocked = (o) => !!(o?.work || o?.parts?.length) && !o.ticket;
  const isGone = (e) => e?.code === "ticket" && e.about === "refunded";
  /**
   * Purchases of files and tickets that count, the newest first, and the
   * ledger's `sales` (null: not asked, or not reached). A purchase counts
   * once it was seen on the ledger, until it was seen to be given back. Both
   * are noted, for the ledger forgets, and one that was stopped before it
   * was paid looks like any other here. The note says when it was ordered,
   * less than 0 when given back: the number of a kept song is used again.
   */
  async function standing(asked = true) {
    const [bought, sales] = [await engine().bought(), asked ? await engine().sales().catch(() => null) : null];
    const mine = (sales ?? []).filter((s) => s.mine === "bought"), paid = { ...kept("paid", {}) };
    let news = false;
    for (const b of bought) {
      const its = mine.filter((s) => s.order === b.order);
      if (!its.length) continue;
      // All given back: this one too, if it had been there; else it is a new one that has not come yet.
      const is = its.some((s) => s.stage !== "refunded") ? b.at : paid[b.order] === b.at ? -b.at : paid[b.order];
      if (is !== paid[b.order]) [paid[b.order], news] = [is, true];
    }
    if (news) keep("paid", paid);
    const all = [...bought].sort((a, b) => b.at - a.at);
    const gone = all.filter((b) => paid[b.order] === -b.at);
    if (gone.length) {
      const files = new Set(await db().files());
      const left = gone.filter((b) => isLocked(b.offer)).flatMap((b) => [b.offer.id, ...(b.offer.parts ?? [])].map((i) => nameOf(b.order, i))).filter((n) => files.has(FILES + n));
      if (left.length) await drop(left).catch(() => {});
    }
    return { bought: all.filter((b) => paid[b.order] === b.at), sales, known: new Set(bought.map((b) => b.order)) };
  }
  const itemsOf = (b) => (b.offer.parts?.length ? b.offer.parts : [b.offer.id]);

  /** The file of a work that is here: { blob, record }, or null. */
  async function here(name) {
    const record = (await records()).get(name);
    if (!record?.ending) return null;
    const blob = await db().file(FILES + name).catch(() => undefined);
    return blob ? { blob, record } : null;
  }
  const answer = (blob, record) => ({ blob, ...record, ...shownAs(record.ending) });
  /** Files on the ledger that this phone did not buy: another one of this person did. */
  async function elsewhere({ sales, known }) {
    const others = (sales ?? []).filter((s) => s.mine === "bought" && s.delivery === "digital" && s.stage !== "refunded" && !known.has(s.order));
    const are = await Promise.all(others.map((s) => isFile(s.item).catch(() => false)));
    return others.filter((_, i) => are[i]);
  }
  const short = (v, most) => (typeof v === "string" && v.length <= most ? v : null);
  const some = (v) => (v && typeof v === "object" ? Object.entries(v) : []);

  return {
    /** The purchases that count, from what is kept. */
    standing: async () => (await standing(false)).bought,
    /** Those another phone bought: [{ order, seller }]. */
    missing: async () => {
      const now = await standing();
      if (!now.sales) throw fail("not-now");
      return (await elsewhere(now)).map(({ order, seller }) => ({ order, seller }));
    },
    /** What this phone knows of these purchases beside their keys: the titles of a package's works, and where somebody stopped. */
    async beside(orders) {
      const all = await records(), mine = ([name]) => orders.includes(name.slice(0, 64));
      return {
        works: Object.fromEntries([...all].filter(mine).map(([name, { title, category, lang }]) => [name, { title, category, lang }])),
        places: Object.fromEntries(some(kept("places", {})).filter(mine)),
      };
    },
    /** Takes in purchases of another phone of this person: `came` [{ order, at }], and its `beside`. What this phone knows itself stays. */
    async arrived(came, { works, places } = {}) {
      const mine = new Map((await engine().bought()).map((b) => [b.order, b])), all = await records();
      const here = came.filter((c) => mine.get(c.order)?.at === c.at).map((c) => mine.get(c.order));
      const names = new Set(here.flatMap((b) => itemsOf(b).map((i) => nameOf(b.order, i))));
      const put = some(works).filter(([n, w]) => names.has(n) && !all.has(n) && short(w?.title, 200))
        .map(([n, w]) => [n, { title: w.title, category: Number.isInteger(w.category) ? w.category : undefined, lang: short(w.lang, 8) ?? "" }]);
      if (put.length) await note(db(), put);
      const paid = { ...kept("paid", {}) };
      for (const b of here) if (paid[b.order] !== -b.at) paid[b.order] = b.at;
      keep("paid", paid);
      keep("lacks", [...new Set([...kept("lacks", []), ...here.filter((b) => isLocked(b.offer)).map((b) => b.order)])]);
      const spots = some(places).filter(([n, p]) => names.has(n) && Array.isArray(p) && p.length === 2 && p.every((v) => Number.isSafeInteger(v) && v >= 0));
      keep("places", { ...Object.fromEntries(spots), ...kept("places", {}) });
    },
    /**
     * The keys the sellers sent, before the hosts drop them: each round, when
     * the app looks what is new, and when an answer is shown. Asked for until
     * all works have opened once: a better key may come after a complaint;
     * but one that has all its keys only once a day.
     */
    async takeKeys(only = null) {
      const now = Date.now() / 1000, all = await records(), was = kept("keyed", {}), keyed = {}, lacks = [];
      for (const b of (await standing()).bought) {
        if (!isLocked(b.offer) || b.at < now - ASKED_DAYS * DAY) continue;
        const items = itemsOf(b);
        if (items.every((i) => all.get(nameOf(b.order, i))?.ending)) continue;
        if (was[b.order]) keyed[b.order] = was[b.order];
        if ((only && b.order !== only) || now - (was[b.order] ?? 0) < DAY && !only) { if (!was[b.order]) lacks.push(b.order); continue; }
        try {
          const keys = await read("takeKeys", b.order);
          if (items.every((i) => keys[i] !== undefined)) keyed[b.order] = now;
          await worksOf(b, all);
        } catch { /* not answered yet, or no host: the next round */ }
        if (!keyed[b.order]) lacks.push(b.order);
      }
      keep("keyed", keyed);
      keep("lacks", lacks);
    },
    /** The ledger has this purchase: noted at once, and its key is to be fetched. */
    async paid(order) {
      const b = (await engine().bought()).find((x) => x.order === order);
      if (!b) return;
      keep("paid", { ...kept("paid", {}), [order]: b.at });
      if (isLocked(b.offer)) keep("lacks", [...kept("lacks", []).filter((o) => o !== order), order]);
    },
    /**
     * Purchases a key may still come for, without opening the market. Also
     * those whose payment nobody saw: the answer to it may have been lost.
     */
    lacks: () => [...new Set([...kept("lacks", []), ...unseen().filter((o) => !(o in kept("paid", {})))])],

    calls: {
      /**
       * What was bought: { works, tickets, elsewhere }. `works`: [{ order,
       * item, title (null: not known), nr (in its package), from (the
       * package), category, lang, at, here (it opens without a network),
       * ending, key (the seller's key is here), bytes (of the locked file) }],
       * the newest purchase first; `tickets`: [{ order, seller, offer, at }];
       * `elsewhere`: how many files were bought on another phone, which alone
       * has what opens the seller's answer. What was given back is gone from
       * it, and from the phone. `asked`: false for what the phone knows, at
       * once and without a network.
       */
      async library(asked = true) {
        const stands = await standing(asked), { bought } = stands, all = await records();
        const files = new Set(await db().files()), works = [];
        for (const b of bought.filter((x) => isLocked(x.offer))) {
          const keys = await read("keysOf", b.order).catch(() => ({}));
          for (const w of asked ? await worksOf(b, all) : listed(b, all)) {
            const name = nameOf(b.order, w.item), record = all.get(name);
            works.push({
              order: b.order, seller: b.seller, pack: b.offer.parts?.length ? b.offer.id : null, ...w, from: b.offer.parts?.length ? b.offer.title : null, at: b.at,
              here: !!record?.ending && files.has(FILES + name), ending: record?.ending ?? null, key: keys[w.item] !== undefined, bytes: record?.bytes ?? keys[w.item] ?? null,
            });
          }
        }
        return {
          works,
          tickets: bought.filter((b) => b.offer?.ticket).map(({ order, seller, offer, at }) => ({ order, seller, offer, at })),
          elsewhere: (await elsewhere(stands)).length,
          /** Files whose sellers were asked for the keys again (move.js). */
          asked: Object.keys(kept("again", null)?.left ?? {}).length,
        };
      },
      /** Which of these works (ids) this phone has bought already. */
      async has(ids) {
        const mine = new Set((await standing()).bought.filter((b) => isLocked(b.offer)).flatMap((b) => [b.offer.id, ...(b.offer.parts ?? [])]));
        return ids.filter((id) => mine.has(id));
      },
      /**
       * A bought work: { blob, kind, mime, ending, title, author, chapters:
       * [{ title, at (ms) }], subtitles: [{ lang, vtt }], hosts, stays }. The
       * first time it is fetched from the hosts, opened and put through the
       * safety check; `tell(share)`: how much of it is here, 0 to 1. `stays`:
       * false when the phone has no room to keep it. Throws „ticket"
       * („waiting": the seller's phone has not sent the key; „refunded"),
       * „net", or why the check does not let it through.
       */
      async openWork(order, item, tell = () => {}) {
        const name = nameOf(order, item);
        await ready();
        const noted = kept("paid", {})[order];
        if (noted < 0 && (await engine().bought()).some((b) => b.order === order && b.at === -noted)) throw fail("ticket", "refunded");
        const there = await here(name);
        if (there) return { ...answer(there.blob, there.record), stays: true };
        const now = coming.get(name) ?? { tells: new Set() };
        now.tells.add(tell);
        if (!now.done) {
          coming.set(name, now);
          now.done = bring(order, item, (share) => now.tells.forEach((f) => f(share))).finally(() => coming.delete(name));
        }
        return now.done;
      },
      /** The file leaves this phone; the key stays, so it can be fetched again while a host has it. */
      offPhone: (order, item) => drop([nameOf(order, item)]),

      /**
       * A song of a listening ticket, whole and checked, as `openWork`. The
       * first piece begins the ticket's time.
       */
      async song(order, { hash, offer, pieces }, tell = () => {}) {
        const parts = [];
        for (let at = 0; at < pieces; at += AT_ONCE) {
          parts.push(await ask("hear", order, offer.id ?? hash, at, Math.min(AT_ONCE, pieces - at)));
          tell(Math.min(1, (at + AT_ONCE) / pieces));
        }
        const { title, ...inside } = await goods.inside(new Blob(parts));
        const as = shownAs(inside.ending);
        if (as.kind !== "sound") throw fail("other-kind");
        return { blob: new Blob(parts, { type: as.mime }), ...inside, title: offer.title, lang: offer.lang, ...as, stays: false };
      },

      /** Where somebody stopped in a work (seconds), or 0. */
      placeIn: (order, item) => kept("places", {})[nameOf(order, item)]?.[0] ?? 0,
      /** `at` in seconds; 0 when it was heard or seen to its end. */
      setPlace(order, item, at) {
        const all = { ...kept("places", {}) }, name = nameOf(order, item);
        delete all[name];
        if (at > 0) all[name] = [Math.round(at), Math.round(Date.now() / 1000)];
        const newest = Object.entries(all).sort((a, b) => b[1][1] - a[1][1]).slice(0, PLACES);
        keep("places", Object.fromEntries(newest));
      },
    },
  };
}
