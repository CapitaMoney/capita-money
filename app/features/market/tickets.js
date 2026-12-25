// SPDX-License-Identifier: AGPL-3.0-only
// Listening tickets (task 2.76, ADR 0154): a time of listening to all songs
// of one seller, paid before in one payment. The seller's side – copies in
// lesser quality, the ticket on the shelf – and the listener's: what can be
// heard, the pieces for the player, and „keep this song", which takes the
// ticket's price off one purchase. market.js puts these calls among its own.
import { hex } from "../../chain/keys.js";
import { ageFor, mostly } from "./packages.js";

const fail = (code, about = "") => Object.assign(new Error(`market: ${code}`), { code, about });
/** Categories whose works can be sound: music and books (crates/capita-market `CATEGORIES`). */
const HEARD = Object.freeze([1, 2]);
/** Refused for the file: the next one may do. The rest is this phone's or the hosts' trouble. */
const TROUBLE = ["no-module", "not-kept", "aborted", "closed"];

/**
 * `ask`, `read`, `lookOver`, `change`: as in market.js; `single()`: the own
 * works on sale alone; `kept`, `keep`: the feature's small storage;
 * `goods`: goods.js; `buy`, `received`, `stands`: the engine's own calls.
 */
export function tickets({ rules, ask, read, lookOver, change, single, kept, keep, goods, me, selling, engine }) {
  const own = async () => (await read("own", me())).filter((o) => o.offer.ticket);
  /** Works whose copy is on the shelf and was not brought to a host yet. */
  const owed = () => kept("copies", []);
  const owe = (item, yes) => keep("copies", [...owed().filter((i) => i !== item), ...(yes ? [item] : [])]);

  /** The copy of an own work: { item, name (its hash), data }. The same work gives the same copy. */
  async function copyOf(item) {
    const file = new Blob([await ask("ownFile", item)]);
    const { files: [copy] } = await goods.listen(file, { rules: { ...rules.formats, file_bytes: rules.fileBytes, sample_bytes: rules.sampleBytes } });
    return { item, name: copy.sha256, data: copy.data };
  }
  /** Brings a copy to the hosts; one that has it is enough. */
  async function bring({ item, name, data }) {
    const hosts = await read("give", name, data, undefined);
    if (hosts.every((h) => h.code)) throw fail(hosts[0]?.code ?? "net", hosts[0]?.about);
    owe(item, false);
  }

  /** After every change of the list: the hosts get the ring that fits it. What fails is done again with the next `round`. */
  async function giveRing() {
    if (!(await own()).some((o) => !o.removed)) { keep("ring", false); return true; }
    keep("ring", true);
    const hosts = await read("giveRing", me());
    if (hosts.every((h) => h.code)) return false;
    keep("ring", false);
    return true;
  }

  return {
    giveRing,
    ringIsOwed: () => kept("ring", false),

    calls: {
      /** What a new ticket is proposed with: { minutes, price (cents), longest }. */
      ticketProposal: () => ({ minutes: rules.tickets.lengthMinutes, price: rules.tickets.price, longest: rules.tickets.longestMinutes }),
      /** The own works a ticket could be for: [{ id, title, ready }] – `ready`: they have a copy for listening. */
      async listenable() {
        return (await single()).filter((o) => HEARD.includes(o.category)).map((o) => ({ id: o.id, title: o.title, ready: !!o.listen && !owed().includes(o.id) }));
      },
      /**
       * Makes copies for listening (`ids`: own works, else all that lack
       * one) and puts them beside their works on the shelf: each work is
       * loaded from a host, made smaller here, locked with a key of its own
       * and brought to the hosts. One confirmation for every 20 works. Songs that
       * are no sound, or whose key is on another phone, are left out:
       * answers { done: [id], left: [{ id, code, about }] }. After a break
       * the same call goes on.
       */
      async prepareListening(ids = null) {
        const works = new Map((await single()).map((o) => [o.id, o]));
        const wanted = ids ? [].concat(ids) : [...works.values()].filter((o) => HEARD.includes(o.category)).map((o) => o.id);
        if (wanted.some((id) => !works.has(id))) throw fail("field", "works");
        const open = wanted.filter((id) => !works.get(id).listen || owed().includes(id));
        const done = [], left = [];
        const no = (id, e) => {
          if (!e.code || TROUBLE.includes(e.code)) throw e;
          left.push({ id, code: e.code, about: e.about ?? "" });
        };
        for (let i = 0; i < open.length; i += rules.openOffers) {
          const copies = [], put = [];
          for (const id of open.slice(i, i + rules.openOffers)) {
            try {
              const copy = await copyOf(id), offer = works.get(id);
              const { work: listen } = await read("lock", copy.name, copy.data, undefined);
              copies.push(copy);
              // On the shelf already, it only has to be brought.
              if (JSON.stringify(offer.listen) !== JSON.stringify(listen)) put.push({ ...offer, listen });
            } catch (e) { no(id, e); }
          }
          copies.forEach((c) => owe(c.item, true));
          if (put.length) await change({ put });
          for (const c of copies) {
            try { await bring(c); done.push(c.item); } catch (e) { no(c.item, e); }
          }
        }
        return { done, left };
      },
      /** Takes the copies of own works off the shelf again; without any the tickets end. */
      async endListening(ids) {
        const off = new Set([].concat(ids)), put = (await single()).filter((o) => off.has(o.id) && o.listen).map((o) => ({ ...o, listen: null }));
        put.forEach((o) => owe(o.id, false));
        return put.length ? change({ put }) : [];
      },
      /**
       * Puts a ticket on the shelf, or changes one (`id`): { title,
       * minutes, price, declared } and, if wanted, text, lang, category, age,
       * photos; `photos`: the `data` of new ones. It is for all own works
       * that have a copy for listening, also those that get one later –
       * bought before that, it does not have them. Only for who has shown an
       * ID. Answers { id, hosts, ring }; `ring: false`: the keys reached no
       * host yet, `round` brings them.
       */
      async offerTicket({ id = null, minutes, sure = false, ...given }, photos = []) {
        const how = await selling();
        if (how !== "freely") throw fail(how === "corner" ? "no-id" : how);
        const songs = (await single()).filter((o) => o.listen), old = id && (await own()).find((o) => o.offer.id === id)?.offer;
        if (id && !old) throw fail("gone");
        if (!songs.length) throw fail("ticket", "nothing");
        const offer = {
          kind: "work", category: mostly(songs.map((o) => o.category)), lang: songs[0].lang, age: ageFor(songs.map((o) => o.age), rules.ages), price: rules.tickets.price,
          ...old, ...given, ticket: minutes ?? old?.ticket ?? rules.tickets.lengthMinutes, id: id ?? hex(crypto.getRandomValues(new Uint8Array(32))),
        };
        const doubt = await lookOver(offer);
        if (doubt && !sure) throw fail("doubt", `${doubt.reason}/${doubt.words}`);
        const hosts = await change({ put: [offer] }, photos);
        return { id: offer.id, hosts, ring: !kept("ring", false) };
      },

      /**
       * A bought ticket: { left (seconds), begun, songs: [{ seller, hash,
       * offer, pieces }] }. The time runs by the clock from the first song
       * on, and not before. Throws „ticket" with `about`: „waiting" (the
       * seller's phone has not answered yet), „refunded".
       */
      listening: (order) => read("listening", order),
      /**
       * Pieces of a song (`item`: its offer's id) for the player: bytes of
       * an MP3, `count` pieces of 256 KiB from `from` on. A player asks for
       * the next one while it plays. Throws „ticket": „over", „refunded",
       * „new" (too short in the registry); „gone": not on sale any more.
       */
      hear: (order, item, from = 0, count = 1) => ask("hear", order, item, from, count),
      /** What „keep this song" costs with this ticket. */
      keepCost: ({ seller, hash }, order) => ask("cost", seller, hash, "digital", order),
      /**
       * „Keep this song": buys a work or a package of the ticket's seller,
       * with the ticket's price off; once per ticket, within
       * `rules.tickets.offWithinDays`. `cost`: what the screen showed
       * (`keepCost`). The ticket has to be paid out for good first: if it is not, this
       * is confirmed before (two confirmations) – the screen says that
       * the ticket cannot be given back then. Throws „ticket": „open" (the seller
       * has not sent the key), „used", „late", „another", „pending".
       */
      async keep(order, found, { cost, note = "" }) {
        if (await this.keepCost(found, order) !== cost) throw fail("price", String(await this.keepCost(found, order)));
        const { stage } = await engine().stands(order);
        if (stage === "sent") await engine().received(order);
        else if (!["accepted", "paid"].includes(stage)) throw fail("ticket", stage === "refunded" ? "refunded" : "open");
        return engine().buy(found, { delivery: "digital", cost, note, ticket: order });
      },
    },
  };
}
