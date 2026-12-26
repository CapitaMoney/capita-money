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

/**
 * `ask`, `read`, `kept`, `keep`: as in market.js; `db()`: the store that is
 * open; `goods`: a goods.js of its own; `engine()`: `bought`, `sales`,
 * `inside` of the engine; `pause`: ms between two looks how far a file is.
 */
export function library({ ask, read, ready, db, kept, keep, goods, engine, pause = 400 }) {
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
    if (!offer.parts?.length) return [{ item: offer.id, title: offer.title, category: offer.category, lang: offer.lang }];
    const lacks = offer.parts.filter((id) => !all.has(nameOf(b.order, id)));
    if (lacks.length) {
      const { works } = await engine().inside({ seller: b.seller, offer }).catch(() => ({ works: [] }));
      const put = works.filter((w) => lacks.includes(w.offer.id)).map(({ offer: { id, title, category, lang } }) => [nameOf(b.order, id), { title, category, lang }]);
      if (put.length) await note(db(), put).catch(() => {});
    }
    return offer.parts.map((item, i) => {
      const r = all.get(nameOf(b.order, item));
      return { item, title: r?.title ?? null, nr: i + 1, category: r?.category ?? offer.category, lang: r?.lang ?? offer.lang };
    });
  }
  /** Works that are on their way, by nameOf: asked for twice, they are fetched once, also when nobody waits at the screen any more. */
  const coming = new Map();
  async function bring(order, item, tell) {
    const name = nameOf(order, item), store = db();
    const before = await read("keysOf", order);
    if (before[item] === undefined) await read("takeKeys", order);
    const look = setInterval(() => { read("onItsWay").then((is) => { if (is) tell(is[0] / is[1]); }, () => {}); }, pause);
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
    }
    return { ...answer(blob, record), stays };
  }

  /** Whether the seller sends files for it: the rest comes as words or a link, and stands in the purchase. */
  const isLocked = (o) => !!(o?.work || o?.parts?.length) && !o.ticket;
  const isGone = (e) => e?.code === "ticket" && e.about === "refunded";

  /** The file of a work that is here: { blob, record }, or null. */
  async function here(name) {
    const record = (await records()).get(name);
    if (!record?.ending) return null;
    const blob = await db().file(FILES + name).catch(() => undefined);
    return blob ? { blob, record } : null;
  }
  const answer = (blob, record) => ({ blob, ...record, ...shownAs(record.ending) });

  return {
    /** Every round: the keys the sellers sent, before the hosts drop them. */
    async takeKeys() {
      const had = kept("keyed", []), now = Date.now() / 1000;
      const waits = (await engine().bought()).filter((b) => isLocked(b.offer) && b.at > now - 75 * 86_400 && !had.includes(b.order));
      for (const b of waits) {
        try {
          const keys = await read("takeKeys", b.order), all = b.offer.parts?.length ? b.offer.parts : [b.offer.id];
          if (all.every((id) => keys[id] !== undefined)) had.push(b.order);
          await worksOf(b, await records());
        } catch { /* not answered yet, or no host: the next round */ }
      }
      if (waits.length) keep("keyed", had.slice(-500));
    },

    calls: {
      /**
       * What was bought: { works, tickets, elsewhere }. `works`: [{ order,
       * item, title (null: not known), nr (in its package), from (the
       * package), category, lang, at, here (it opens without a network),
       * ending, key (the seller's key is here), bytes (of the locked file) }],
       * the newest purchase first; `tickets`: [{ order, seller, offer, at }];
       * `elsewhere`: how many files were bought on another phone, which alone
       * has what opens the seller's answer. What was given back is gone from
       * it, and from the phone. Without the ledger it says what the phone
       * knows.
       */
      async library() {
        const [bought, sales, all] = [await engine().bought(), await engine().sales().catch(() => []), await records()];
        const files = new Set(await db().files());
        const stage = new Map(sales.filter((s) => s.mine === "bought").map((s) => [s.order, s.stage]));
        const mine = [...bought].sort((a, b) => b.at - a.at), works = [];
        for (const b of mine.filter((x) => isLocked(x.offer))) {
          const list = await worksOf(b, all);
          if (stage.get(b.order) === "refunded") {
            const left = list.map((w) => nameOf(b.order, w.item)).filter((n) => files.has(FILES + n));
            if (left.length) await drop(left).catch(() => {});
            continue;
          }
          const keys = await read("keysOf", b.order).catch(() => ({}));
          for (const w of list) {
            const name = nameOf(b.order, w.item), record = all.get(name);
            works.push({
              order: b.order, ...w, from: b.offer.parts?.length ? b.offer.title : null, at: b.at,
              here: !!record?.ending && files.has(FILES + name), ending: record?.ending ?? null, key: keys[w.item] !== undefined, bytes: record?.bytes ?? keys[w.item] ?? null,
            });
          }
        }
        const orders = new Set(bought.map((b) => b.order));
        return {
          works,
          tickets: mine.filter((b) => b.offer?.ticket && stage.get(b.order) !== "refunded").map(({ order, seller, offer, at }) => ({ order, seller, offer, at })),
          elsewhere: sales.filter((s) => s.mine === "bought" && s.delivery === "digital" && s.stage !== "refunded" && !orders.has(s.order)).length,
        };
      },
      /** Which of these works (ids) this phone has bought already. */
      async has(ids) {
        const back = new Set((await engine().sales().catch(() => [])).filter((s) => s.stage === "refunded").map((s) => s.order));
        const mine = new Set((await engine().bought()).filter((b) => isLocked(b.offer) && !back.has(b.order)).flatMap((b) => [b.offer.id, ...(b.offer.parts ?? [])]));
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
        const name = nameOf(order, item), there = await here(name);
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
