// SPDX-License-Identifier: AGPL-3.0-only
// What was bought on another phone of the same person (task 2.92, ADR 0188).
// The old phone hands it over: sealed by the Rust module to the phone that
// asks (crates/capita-market, phone/moving.rs), it goes in small pieces
// through the hand-over box of the identity service (ADR 0025), which can
// read none of it. Or, when the old phone is gone, the sellers' phones are
// asked for the keys again, through the hosts of the market.
//
// library.js puts these calls among its own.
import { fromHex, hex, proofBytes } from "../../chain/keys.js";

const fail = (code, about = "") => Object.assign(new Error(`market: ${code}`), { code, about });
/** Bytes of one piece: as base64 in quotes just below the 4096 letters a slot takes (services/issuer/src/relay.rs). */
export const PIECE = 3000;
/** The slots of one box. Each box is used once: one lives ten minutes from its first word. */
const SLOTS = ["a", "b", "c", "d"];
/** The most pieces that are fetched: a little more than the largest bag (`MAX_BAG`). */
const MOST = 2200;
/** How long somebody may take to scan and confirm, and how long a piece may stay away (seconds). */
const PATIENCE = 540, STALLED = 60;
/** How often sellers' phones are looked for, and how often a question is given to the hosts anew (seconds). */
const EVERY = 600, ANEW = 86_400;

const to64 = (bytes) => { let s = ""; for (const b of bytes) s += String.fromCharCode(b); return btoa(s); };
const from64 = (text) => Uint8Array.from(atob(text), (c) => c.charCodeAt(0));
/** The name of box `n` of a hand-over; nobody who does not know the first one can tell it. */
async function boxOf(name, n) {
  const all = await crypto.subtle.digest("SHA-256", new TextEncoder().encode(`capita/hand-over/${name}/${n}`));
  return hex(new Uint8Array(all)).slice(0, 32);
}

/**
 * `D`, `ask`, `read`, `kept`, `keep`: as in market.js; `me()`: the account;
 * `standing()`: the purchases that count; `beside(orders)`: what the app
 * knows of them; `arrived(came, beside)`: takes both in; `missing()`: files
 * bought on another phone, [{ order, seller }]; `fetchKeys(order)`; `wait`:
 * as `D.waitFor`.
 */
export function moving({ D, ask, read, kept, keep, me, standing, beside, arrived, missing, fetchKeys, wait = D.waitFor, now = () => Date.now() / 1000 }) {
  /** Said as what it is between two phones: what the Rust side refuses is the other one's account, or no true word. */
  const between = (e) => {
    if (["other-purchase", "key", "signature"].includes(e?.code)) throw fail("not-yours");
    throw e?.code === "malformed" ? fail("no-answer") : e;
  };
  const stop = (signal) => { if (signal?.aborted) throw fail("aborted"); };
  /** Once more after a break of the network; the same word in the same slot is the same. */
  async function put(box, slot, value, signal) {
    for (let n = 0; ; n++) {
      stop(signal);
      try { return await D.put(box, slot, value); } catch (e) {
        if (n >= 4) throw fail("net", String(e?.message ?? ""));
        await new Promise((r) => setTimeout(r, 500 * 2 ** n));
      }
    }
  }
  const asking = () => kept("again", null);
  /** Looks for answers of sellers' phones; asks the hosts anew once a day. */
  async function look() {
    const was = asking();
    if (!was) return;
    const left = { ...was.left };
    for (const [order, { seller, told }] of Object.entries(was.left)) {
      try {
        const at = await read("takeAgain", me(), seller, order);
        if (at !== null) {
          await arrived([{ order, at }], {});
          delete left[order];
          await fetchKeys(order).catch(() => {});
          continue;
        }
        if (told && now() - told < ANEW) continue;
        const hosts = await read("putAgain", me(), seller, order);
        // „outdated": another phone of this person has asked since, and gets the answer.
        if (hosts.some((h) => !h.code || h.code === "outdated")) left[order] = { seller, told: now() };
      } catch (e) {
        // The ledger does not know it any more, or it was given back; „gone": nothing was signed on this phone.
        if (["not-bought", "other-purchase", "gone"].includes(e.code)) delete left[order];
      }
    }
    // Somebody may have asked for more meanwhile.
    if (asking()?.at === was.at) keep("again", { ...was, left });
  }
  let looked = 0;

  return {
    /** Each round: answers for this buyer, and – every few minutes – buyers who ask this seller. */
    async round() {
      await look();
      if (now() - looked < EVERY) return;
      looked = now();
      await ask("answerAgain", me());
    },
    look,
    /** Orders whose sellers were asked again. */
    waiting: () => Object.keys(asking()?.left ?? {}),

    calls: {
      /**
       * This phone gets what another one bought. `show(code)`: the words of
       * the code the other phone scans; `tell(share)`: 0 to 1. Answers how
       * many purchases came that were not here yet, and how many in all.
       */
      async fetchFrom({ show, tell = () => {}, signal }) {
        const box = D.newBox();
        const proof = await D.prove(await ask("bring", me(), D.keyRaw(), box), "Fetch your purchases");
        stop(signal);
        await put(box, "ask", to64(await ask("brought", proofBytes(proof))), signal);
        show(D.libraryCode(box));
        const head = await wait(() => D.take(box, "head"), PATIENCE, signal);
        stop(signal);
        const count = head?.pieces;
        if (!head) throw fail("no-answer");
        if (!Number.isInteger(count) || count < 1 || count > MOST) throw fail("no-answer");
        tell(0);
        const pieces = new Array(count);
        for (let n = 0; n * SLOTS.length < count; n++) {
          const from = await boxOf(box, n), at = n * SLOTS.length;
          await Promise.all(SLOTS.slice(0, count - at).map(async (slot, i) => {
            const piece = await wait(() => D.take(from, slot), STALLED, signal, 400);
            stop(signal);
            if (typeof piece !== "string") throw fail("net");
            pieces[at + i] = from64(piece);
          }));
          tell(Math.min(1, (at + SLOTS.length) / count));
        }
        const bag = new Uint8Array(await new Blob(pieces).arrayBuffer());
        const { came, beside: words } = await read("takeBag", me(), bag).catch(between);
        let more = {};
        try { more = JSON.parse(words); } catch { /* the purchases count without */ }
        await arrived(came, more);
        // The other phone says so too; if that fails, it only does not know.
        await put(box, "done", { came: came.length }, signal).catch(() => {});
        return { all: came.length, fresh: came.filter((c) => c.new).length };
      },

      /**
       * The other side: this phone has scanned the code of `box`. Answers
       * { count, give(…) }: how many purchases it could give, and what does
       * it once the person said yes.
       */
      async handOver(box) {
        const asked = await wait(() => D.take(box, "ask"), 10);
        if (typeof asked !== "string") throw fail("no-code");
        const orders = (await standing()).filter((b) => !b.offer.ticket).map((b) => b.order);
        return {
          count: orders.length,
          /** Signs and sends; { count, left, done }: given, without room, and whether the other phone says it has them. */
          give: async ({ tell = () => {}, signal } = {}) => {
            const { challenge, count, left } = await read("giveBag", me(), D.keyRaw(), box, from64(asked), JSON.stringify(orders), JSON.stringify(await beside(orders))).catch(between);
            stop(signal);
            const proof = await D.prove(fromHex(challenge), "Hand over your purchases");
            stop(signal);
            const bag = await ask("given", proofBytes(proof)), pieces = Math.ceil(bag.length / PIECE);
            await put(box, "head", { pieces }, signal);
            for (let n = 0; n * SLOTS.length < pieces; n++) {
              const to = await boxOf(box, n), at = n * SLOTS.length;
              await Promise.all(SLOTS.slice(0, pieces - at).map((slot, i) => put(to, slot, to64(bag.subarray((at + i) * PIECE, (at + i + 1) * PIECE)), signal)));
              tell(Math.min(1, (at + SLOTS.length) / pieces));
            }
            const done = await wait(() => D.take(box, "done"), STALLED, signal);
            stop(signal);
            return { count, left, done: !!done };
          },
        };
      },

      /** How many files bought on another phone the sellers can be asked for, and how many were asked for already. */
      async lost() {
        const all = await missing(), waits = asking()?.left ?? {};
        return { all: all.length, asked: all.filter((m) => m.order in waits).length };
      },
      /** Asks the sellers of all of them; one confirmation. Their phones answer when they look into the market. */
      async askSellers() {
        const all = await missing();
        if (!all.length) return { asked: 0 };
        const proof = await D.prove(await ask("askAgain", me(), D.keyRaw()), "Ask the sellers for your files");
        await ask("askedAgain", me(), proofBytes(proof));
        keep("again", { at: now(), left: Object.fromEntries(all.map(({ order, seller }) => [order, { seller, told: 0 }])) });
        await look();
        const waits = Object.values(asking()?.left ?? {});
        if (waits.length && !waits.some((w) => w.told)) throw fail("net");
        return { asked: waits.length };
      },
    },
  };
}
