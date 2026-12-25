// SPDX-License-Identifier: AGPL-3.0-only
// The upload tool (task 2.78, ADR 0151): many digital works put on sale in
// one go. A queue in the phone's store; every file goes its own way through
// it, and one that is refused stops none of the others:
//
//   waiting    picked, with its title, category, label and price
//   ready      made ready and safe (goods.js), its hash is its name
//   checking   handed in at the ledger; our service compares it with the
//              works there are
//   registered in the registry as the seller's
//   locked     locked with a key of its own, which the phone keeps
//   on-shelf   its offer is published
//   done       a host has the locked file and the free sample
//   refused    `why` and `about` say what for; `change` begins anew
//
// The ledger lets a seller have `rules.openOffers` works waiting for the
// check, and hosts take `rules.changesPerDay` changed lists a day. So the
// queue moves in rounds of at most that many works: one confirmation hands
// all of a round in, one publishes all of a round.
//
// What the ledger, the hosts or the check say counts, not what stands here:
// after a break each step asks first what is there already.
import { fromHex } from "../../chain/keys.js";
import * as M from "../../chain/market.js";

const enc = new TextEncoder(), dec = new TextDecoder();
const fail = (code, about = "") => Object.assign(new Error(`market: ${code}`), { code, about });

/** Largest work: what the checking service takes (services/works `MAX_FILE`); locked it is below `rules.fileBytes`. */
export const MAX_WORK = 100 * 1024 * 1024;
/** Highest price in cents (crates/capita-market `MAX_PRICE`). */
const MAX_PRICE = 100_000_000_000;
/** Longest time one file may travel to the check, in milliseconds. */
const TRAVEL = 20 * 60 * 1000;
/** The queue's names in the store begin so; the market's own never do. */
export const PREFIX = "q-";

/** Where a kind of file belongs if the seller names no category (`offer.rs` CATEGORIES). */
const HOME = Object.freeze({ sound: 1, pictures: 3, things: 6, video: 7, practical: 9 });
const FREE = ["taste", "preview"];
const STATES = Object.freeze(["waiting", "ready", "checking", "registered", "locked", "on-shelf", "done", "refused"]);
/** Refused for its words, not for the file: that stays here for another try. */
const WORDS = ["doubt", "field", "banned", "not-declared"];
/** So long after it was handed in, a work the ledger does not show may only be late there, in milliseconds. */
const LATE = 3600 * 1000;
/** States a work goes through with its files on this phone. */
const UNDER_WAY = STATES.slice(1, 6);

const isBlob = (f) => typeof f?.arrayBuffer === "function" && Number.isSafeInteger(f.size);
const bytesOf = async (blob) => new Uint8Array(await blob.arrayBuffer());
/** The name of a file as a title. */
export const titleOf = (name, most) =>
  [...name.replace(/\.[^.]{1,8}$/, "").replace(/[_\s]+/g, " ").trim()].slice(0, most).join("").trim();

/** Price of the file at `place` (0, 1, 2 …): cents, or a step – `{ from: 1, by: 1 }` asks 1, 2, 3 … (rule 37). */
export function priceAt(price, place) {
  const cents = typeof price === "number" ? price : Number(price?.from) + Number(price?.by) * place;
  return Number.isSafeInteger(cents) && cents >= 1 && cents <= MAX_PRICE ? cents : null;
}

/** The address of the checking service, or null: only a safe one, or this computer. */
export function worksAt(text) {
  try {
    const u = new URL(String(text));
    const here = ["localhost", "127.0.0.1", "[::1]"].includes(u.hostname);
    return u.protocol === "https:" || (here && u.protocol === "http:") ? u.href.replace(/\/+$/, "") : null;
  } catch { return null; }
}

/**
 * `ready()`: opens the market; `db()`: its store; `read(what, …)`: asks the
 * module, answers JSON; `act`, `change`, `first`, `registered`: as in
 * market.js; `goods`: goods.js; `room(bytes)`: whether the phone has that
 * much to spare.
 */
export function upload({ D, rules, ready, db, read, lookOver, act, change, first, registered, goods, me, send = (...a) => fetch(...a), wait, room = roomy }) {
  let rows = null, busy = null, halted = false, watcher = null, moved = 0;
  /** Files of the queue in memory: a picked one, or one the store had no room for. */
  const held = new Map();
  /** Works put off in this run: tried, and the next run tries them again. */
  let off = new Set();
  /** Ends a file's way to the check. */
  let cut = null;

  // ------------------------------------------------------------ the queue

  /** Nothing is to be done with its files any more. */
  const isOver = (r) => r.state === "done" || (r.state === "refused" && !WORDS.includes(r.why));
  const nameOf = (n) => PREFIX + String(n).padStart(9, "0");
  async function load() {
    await ready();
    if (rows) return rows;
    const kept = [];
    for (const [name, bytes] of await db().entries()) {
      if (!name.startsWith(PREFIX)) continue;
      try { kept.push(JSON.parse(dec.decode(bytes))); } catch { /* not of this app */ }
    }
    const there = new Set(await db().files());
    const has = (r, as) => there.has(fileName(r, as)) || held.has(fileName(r, as));
    for (const r of kept) {
      if (["done", "refused"].includes(r.state) || (r.made && has(r, "work"))) continue;
      if (!r.src.every((s) => has(r, s.as))) r.why = "file";
    }
    // What a break left lying about.
    const wanted = new Set(kept.filter((r) => !isOver(r)).map((r) => nameOf(r.n)));
    const rest = [...there].filter((name) => !wanted.has(name.split("/")[0]));
    if (!rows && rest.length) await db().keepFiles({ drop: rest }).catch(() => {});
    rows ??= kept.sort((a, b) => a.n - b.n);
    return rows;
  }
  async function save(...some) {
    try {
      await db().step({ put: some.map((r) => [nameOf(r.n), enc.encode(JSON.stringify(r))]), drop: [] });
    } catch { throw fail("not-kept"); }
    watcher?.(list());
  }
  /** To another state; what delayed it is over. */
  async function to(r, state, more = {}) {
    Object.assign(r, { why: null, about: "" }, more, { state });
    moved++;
    await save(r);
    if (isOver(r)) await letGo(r);
  }
  const refuse = (r, code, about = "") => to(r, "refused", { why: code, about: String(about).slice(0, 300) });
  /** Stays where it is, and says why. */
  async function note(r, code, about = "") {
    Object.assign(r, { why: code, about: String(about).slice(0, 300) });
    await save(r);
  }
  /** The same, until the next run. */
  async function putOff(r, code, about) {
    off.add(r.n);
    await note(r, code, about);
  }
  const at = (...states) => rows.filter((r) => states.includes(r.state) && !off.has(r.n));
  const find = (n) => rows?.find((r) => r.n === n) ?? (() => { throw fail("gone"); })();
  const idle = () => { if (busy) throw fail("busy"); };

  // ------------------------------------------------------------ its files

  const fileName = (r, as) => `${nameOf(r.n)}/${as}`;
  async function file(r, as) {
    const name = fileName(r, as);
    return held.get(name) ?? await db().file(name).catch(() => undefined) ?? null;
  }
  async function keepFile(r, as, blob) {
    const name = fileName(r, as);
    try {
      if (!await room(blob.size)) throw fail("no-room");
      await db().keepFiles({ put: [[name, blob]] });
      held.delete(name);
    } catch { held.set(name, blob); } // the seller picks it again after a break
  }
  async function drop(names) {
    names.forEach((n) => held.delete(n));
    await db().keepFiles({ drop: names }).catch(() => {});
  }
  const letGo = (r, all = ["source", "own", "work", "sample", ...r.src.map((s) => s.as)]) => drop([...new Set(all)].map((as) => fileName(r, as)));

  /** The picked files of a work, or null when one is not here any more. */
  async function source(r) {
    const all = {};
    for (const { as } of r.src) if (!(all[as] = await file(r, as))) return null;
    return all;
  }
  /** Made ready: { good, work, sample } – throws what the file is refused for. */
  async function make(r) {
    const src = await source(r);
    if (!src) return null;
    const how = { ...rules.formats, file_bytes: MAX_WORK, sample_bytes: rules.sampleBytes };
    const main = (good) => good.files.find((f) => !FREE.includes(f.role));
    const good = await goods.ready(src.source, r.name, {
      beside: { ...r.beside, title: r.title },
      subtitles: r.src.filter((s) => s.as.startsWith("sub-")).map((s) => src[s.as]),
      rules: how,
    });
    let sample = null;
    if (src.own) {
      sample = main(await goods.ready(src.own, r.src.find((s) => s.as === "own").name, { rules: how }).catch((e) => {
        throw e.code === "aborted" || e.code === "no-module" ? e : fail("sample", e.code);
      }));
      if (sample.bytes > rules.sampleBytes) throw fail("sample", "too-large");
    } else if (r.sample === "auto") sample = good.files.find((f) => FREE.includes(f.role)) ?? null;
    const work = main(good);
    if (sample?.sha256 === work.sha256) {
      // All of it for nothing: the seller's own choice is refused, a work
      // too short for a piece of it goes without.
      if (src.own) throw fail("sample", "the work itself");
      sample = null;
    }
    return { good, work, sample };
  }
  const about = (f) => f && { ending: f.ending, mime: f.mime, bytes: f.bytes, sha256: f.sha256 };
  async function keepMade(r, { work, sample }) {
    const blob = (f) => new Blob([f.data], { type: f.mime });
    await keepFile(r, "work", blob(work));
    if (sample) await keepFile(r, "sample", blob(sample));
    // Written down before the original goes: a break in between finds one of them.
    await save(r);
    await letGo(r, r.src.map((s) => s.as));
  }
  /**
   * The made files of a work under way, or null and put off with „file":
   * the phone had no room to keep them, and the seller has to pick the
   * original again. What comes of it must be the very same work.
   */
  async function made(r) {
    for (const again of [false, true]) {
      const [work, sample] = [await file(r, "work"), r.made.sample && await file(r, "sample")];
      if (work && (sample || !r.made.sample)) return { work, sample };
      if (again) break;
      let got;
      try { got = await make(r); } catch (e) {
        if (e.code === "aborted") return null;
        if (e.code === "no-module") throw e;
        got = { work: {} }; // not the file it was
      }
      if (!got) break;
      if (got.work.sha256 !== r.item || got.sample?.sha256 !== r.made.sample?.sha256) {
        await letGo(r, r.src.map((s) => s.as));
        await putOff(r, "other-file");
        return null;
      }
      await keepMade(r, got);
    }
    await putOff(r, "file");
    return null;
  }

  // ------------------------------------------------------------ the steps

  const offerOf = (r) => ({
    id: r.item ?? "00".repeat(32), kind: "work", category: r.category ?? HOME[r.kind] ?? HOME.practical, label: r.label,
    title: r.title, text: r.text, lang: r.lang, price: r.price, age: r.age, declared: r.declared, ...r.locked,
  });
  /** What a work's offer is refused for goes to the work; the rest is the run's trouble. */
  const OFFER = ["field", "banned", "not-declared", "malformed", "app"];
  async function stands(r) {
    let doubt;
    try { doubt = await lookOver(offerOf(r)); } catch (e) {
      if (!OFFER.includes(e.code)) throw e;
      await refuse(r, e.code, e.about);
      return false;
    }
    if (!doubt || r.sure) return true;
    // Words that may mean something banned: the seller looks once more (`sure`).
    await refuse(r, "doubt", `${doubt.reason}/${doubt.words}`);
    return false;
  }

  /** Where the ledger has a work now. */
  async function settle(r) {
    const now = await registered(r.item);
    if (now === "yours" && r.state !== "registered") await to(r, "registered");
    else if (now === "checking" && r.state !== "checking") await to(r, "checking", { found: null });
    else if (now === "taken") await refuse(r, "taken");
    // It was there and is not any more: its time ran out, or it was decided
    // against the seller. Never handed in again by itself: a work found to
    // be somebody else's would count against the seller once more.
    else if (now === "no" && r.state !== "ready") {
      if (r.found || Date.now() > (r.handed ?? 0) + LATE) await refuse(r, "lapsed");
      else await putOff(r, "later");
    }
    return r.state;
  }

  async function makeReady() {
    // Works that only lack a file wait for the seller, not in the others' way.
    const busyOnes = () => rows.filter((r) => UNDER_WAY.includes(r.state) && !["file", "other-file"].includes(r.why)).length;
    for (const r of at("waiting")) {
      if (halted || busyOnes() >= rules.openOffers) return;
      const twin = () => rows.find((o) => o !== r && o.item === r.item && UNDER_WAY.includes(o.state));
      // Refused for its words before: the file is ready.
      if (r.made && await file(r, "work")) {
        if (twin()) await refuse(r, "twice", twin().name);
        else if (await stands(r)) await to(r, "ready");
        continue;
      }
      let got;
      try { got = await make(r); } catch (e) {
        if (e.code === "aborted") return;
        if (e.code === "no-module") throw e;
        await refuse(r, e.code || "stopped", e.about ?? "");
        continue;
      }
      if (!got) { await putOff(r, "file"); continue; }
      const { good, work, sample } = got, item = work.sha256;
      Object.assign(r, {
        item, kind: good.kind, facts: good.facts, notes: good.notes, made: { work: about(work), sample: about(sample) },
        others: good.files.filter((f) => f !== work && f !== sample).map(({ role, ending, bytes }) => ({ role, ending, bytes })),
      });
      if (twin()) { await refuse(r, "twice", twin().name); continue; }
      if (!await stands(r)) continue;
      // Somebody else's: handing it in would count against the seller (rule 28).
      const known = await registered(item);
      if (known === "taken") { await refuse(r, "taken"); continue; }
      await keepMade(r, got);
      await to(r, "ready");
    }
  }

  async function handIn() {
    for (const r of at("ready")) await settle(r);
    const open = at("ready");
    if (halted || !open.length) return;
    const waiting = (await D.under(M.at.casesOf(await first()))).length;
    const round = open.slice(0, Math.max(0, Math.min(rules.openOffers - waiting, M.MOST_AT_ONCE)));
    // No place at the ledger: works of another phone, or held ones, wait.
    if (!round.length) { for (const r of open) await note(r, "no-place"); return; }
    const look = () => Promise.all(round.map((r) => registered(r.item)));
    try {
      await act(M.registerMany(round.map((r) => fromHex(r.item))), "Offer your works", async () => ((await look()).some((s) => s !== "no") ? true : null));
    } catch (e) {
      // None was taken: the seller's trouble, unless these alone were left over before.
      if (e.code !== "refused" || !round.every((r) => r.tries)) throw e;
    }
    for (const r of round) {
      r.handed = Date.now();
      if (await settle(r) !== "ready") continue;
      // The ledger took the others and not this one.
      r.tries = (r.tries ?? 0) + 1;
      if (r.tries > 1) await refuse(r, "ledger"); else await putOff(r, "ledger");
    }
  }

  /** Brings one work to the checking service: "sent", "again" (it does not know the case yet), or null. */
  async function bring(r, place, number) {
    const blobs = await made(r);
    if (!blobs) return null;
    let status, said;
    cut = new AbortController();
    const clock = setTimeout(() => cut.abort(), TRAVEL);
    try {
      // Without a type of content: then the browser asks nothing beforehand.
      const answer = await send(`${place}/v1/check/${number}`, {
        method: "POST", body: new Blob([blobs.work]), credentials: "omit", referrerPolicy: "no-referrer", redirect: "error", signal: cut.signal,
      });
      [status, said] = [answer.status, await answer.json()];
    } catch {
      if (halted) return null;
      await putOff(r, "no-check");
      throw fail("no-check");
    } finally { clearTimeout(clock); cut = null; }
    const words = typeof said?.message === "string" ? said.message : "";
    // Found, but the ledger was not told: asked once more, it tells it again.
    if (status === 200 && said?.brought !== true) { await putOff(r, "later"); return null; }
    if (status === 200 && said.found === "alike") {
      const like = typeof said.earlier === "string" && /^[0-9a-f]{64}$/.test(said.earlier) ? said.earlier : null;
      r.found = { earlier: like, percent: Number.isSafeInteger(said.alikePercent) ? said.alikePercent : null };
      await putOff(r, "alike");
      return null;
    }
    if (status === 200) return "sent";
    if (status === 404) return "again";
    if (status === 409 || status === 413 || status === 422 || status === 451) await refuse(r, { 409: "other-file", 413: "too-large", 422: "unreadable", 451: "forbidden" }[status], words);
    else await putOff(r, "later", words);
    return null;
  }

  async function check() {
    let open = [];
    for (const r of at("checking")) {
      if (await settle(r) !== "checking" || off.has(r.n)) continue;
      // Like another work: the ledger waits for the seller's word, or for who decides.
      if (r.found) await putOff(r, "alike"); else open.push(r);
    }
    if (!open.length) return;
    const place = worksAt((await D.serviceInfo().catch(() => null))?.works);
    if (!place) { for (const r of open) await putOff(r, "no-check"); return; }
    const mine = await first(), sent = [];
    for (let round = 0; open.length && round < 3 && !halted; round++) {
      if (round) await wait(async () => null, 6);
      const later = [];
      for (const r of open) {
        if (halted) return;
        const number = await D.read(M.at.caseOf(mine, fromHex(r.item)));
        if (!number) { await settle(r); continue; }
        try {
          const now = await bring(r, place, M.decodeNumber(number));
          if (now === "sent") sent.push(r);
          else if (now === "again") later.push(r);
        } catch (e) {
          if (e.code !== "no-check") throw e;
          // The service does not answer: not asked again for every file.
          for (const o of open) if (o.state === "checking" && !sent.includes(o)) await putOff(o, "no-check");
          round = 3;
          break;
        }
      }
      open = later;
    }
    for (const r of open) if (r.state === "checking" && !off.has(r.n)) await putOff(r, "later");
    // The ledger writes the finding into a block.
    await wait(async () => {
      for (const r of sent) if (r.state === "checking") await settle(r);
      return sent.every((r) => r.state !== "checking") || halted ? true : null;
    }, 60);
    for (const r of sent) if (r.state === "checking") await putOff(r, "later");
  }

  async function shelve() {
    const large = (o) => (o.work?.bytes ?? 0) + (o.sample?.bytes ?? 0);
    const others = (ids) => own.filter((o) => !ids.has(o.offer.id));
    const own = at("registered", "locked").length ? await read("own", me()) : [];
    for (const r of at("registered")) {
      if (halted) return;
      if (await settle(r) !== "registered") continue;
      const files = await made(r);
      if (!files) continue;
      let locked;
      try { locked = await read("lock", r.item, await bytesOf(files.work), files.sample ? await bytesOf(files.sample) : undefined); } catch (e) {
        if (!OFFER.includes(e.code)) throw e;
        await refuse(r, e.code, e.about);
        continue;
      }
      r.locked = { work: locked.work, sample: locked.sample };
      if (!await stands(r)) continue;
      const beside = rows.filter((o) => o !== r && o.state === "locked");
      const rest = others(new Set([r, ...beside].map((o) => o.item)));
      if (rest.length + beside.length + 1 > rules.most) { await refuse(r, "too-many", rules.most); continue; }
      const sum = [...rest.map((o) => o.offer), ...beside.map((o) => o.locked), r.locked].reduce((n, o) => n + large(o), 0);
      if (sum > rules.sellerFileBytes) { await refuse(r, "too-much", rules.sellerFileBytes); continue; }
      await to(r, "locked");
    }
    // Taken out of the registry since it was locked: hosts would refuse it.
    for (const r of at("locked")) if (await registered(r.item) !== "yours") await settle(r);
    const now = at("locked");
    if (halted || !now.length) return;
    // Published before a break, and the answer got lost.
    const same = (offer, there) => Object.entries(offer).every(([k, v]) => JSON.stringify(v ?? null) === JSON.stringify(there[k] ?? null));
    const known = (r) => own.find((o) => o.offer.id === r.item);
    const put = now.filter((r) => !(known(r) && !known(r).removed && same(offerOf(r), known(r).offer)));
    // The same work once more renews its offer; the photos stay.
    if (put.length) await change({ put: put.map((r) => ({ ...offerOf(r), photos: known(r)?.offer.photos ?? [] })) });
    for (const r of now) await to(r, "on-shelf");
  }

  async function give() {
    for (const r of at("on-shelf")) {
      if (halted) return;
      const files = await made(r);
      if (!files) continue;
      let hosts;
      try { hosts = await read("give", r.item, await bytesOf(files.work), files.sample ? await bytesOf(files.sample) : undefined); } catch (e) {
        await putOff(r, e.code ?? "net", e.about);
        continue;
      }
      // One host is enough: the others fetch what offers name from it.
      if (hosts.some((h) => !h.code)) await to(r, "done");
      else await putOff(r, hosts[0]?.code ?? "net", hosts[0]?.about);
    }
  }

  async function work() {
    if (!rules.open) throw fail("closed");
    await load();
    off = new Set();
    for (let before = -1; !halted && before !== moved;) {
      before = moved;
      for (const one of [makeReady, handIn, check, shelve, give]) if (!halted) await one();
    }
    return list();
  }

  // ------------------------------------------------------------ for the screen

  const view = (r) => ({
    n: r.n, name: r.name, size: r.size, title: r.title, text: r.text, category: r.category, label: r.label, lang: r.lang, price: r.price, age: r.age,
    state: r.state, why: r.why, about: r.about, item: r.item, kind: r.kind, facts: r.facts, notes: r.notes, others: r.others ?? [],
    sample: r.made?.sample ? r.made.sample.bytes : null, found: r.found ?? null,
    /** The seller has to pick the file again (`again`). */
    needsFile: ["file", "other-file"].includes(r.why) && r.state !== "refused",
  });
  const list = () => (rows ?? []).map(view);

  const FIELDS = ["title", "text", "category", "label", "lang", "price", "age", "declared", "sample", "beside", "sure"];
  function clean(r, given) {
    for (const k of FIELDS) if (given[k] !== undefined && k !== "price" && !(k === "sample" && isBlob(given.sample))) r[k] = given[k];
    if ((given.title ?? given.text) !== undefined) r.sure = given.sure === true;
    if (typeof r.title !== "string" || !r.title.trim()) r.title = titleOf(r.name, rules.titleChars);
  }

  return Object.freeze({
    /** The queue: [{ n, name, title, price, state, why, about, item, needsFile, … }]. */
    list: async () => { await load(); return list(); },
    /** Calls `fn(list)` on every change. */
    watch(fn) { watcher = fn; },

    /**
     * Puts files into the queue. `files`: a File each, or { file, title,
     * text, category, label, lang, price, age, sample, subtitles, beside,
     * sure }; `all`: the same for all of them. `price`: cents, or { from,
     * by }: a step per file. `sample`: "auto" (a short piece or a small
     * picture, where the kind has one), "none", or a file. `declared`: the
     * seller says that nothing banned is offered. Answers the new entries;
     * what cannot stand is refused at once and says why.
     */
    async add(files, all = {}) {
      await load();
      const taken = rows.filter((r) => r.state !== "refused" && r.state !== "done").length + (await read("own", me())).length;
      const fresh = [];
      let next = (rows.at(-1)?.n ?? 0) + 1;
      for (const [place, one] of [...files].entries()) {
        const given = { ...all, ...(isBlob(one) ? { file: one } : one) }, f = given.file;
        const r = {
          n: next++, name: String(f?.name ?? "").slice(0, 255), size: f?.size ?? 0, title: "", text: "", category: null, label: null, lang: "en", age: null,
          declared: false, sample: "auto", beside: {}, sure: false, state: "waiting", why: null, about: "", src: [],
        };
        clean(r, given);
        r.price = priceAt(given.price, place);
        rows.push(r);
        fresh.push(r);
        if (!isBlob(f) || !f.size) { await refuse(r, "empty"); continue; }
        if (r.price === null) { await refuse(r, "field", "price"); continue; }
        if (taken + fresh.filter((o) => o.state === "waiting").length > rules.most) { await refuse(r, "too-many", rules.most); continue; }
        const own = isBlob(given.sample) ? [["own", given.sample]] : [];
        const picked = [["source", f], ...own, ...(given.subtitles ?? []).map((s, i) => [`sub-${i}`, s])];
        r.src = picked.map(([as, b]) => ({ as, name: String(b.name ?? r.name).slice(0, 255), size: b.size }));
        for (const [as, b] of picked) held.set(fileName(r, as), b);
        if (await stands(r)) await save(r);
      }
      // Kept where there is room, so that a break needs no second picking.
      for (const r of fresh) {
        for (const { as } of r.src) {
          const blob = held.get(fileName(r, as));
          if (blob) await keepFile(r, as, blob);
        }
      }
      return fresh.map(view);
    },

    /** Changes what is said about a file that is not on the shelf yet; a refused one waits again. `given.file`: another file in its place, before it is handed in. */
    async change(n, given) {
      idle();
      await load();
      const r = find(n);
      if (["on-shelf", "done"].includes(r.state)) throw fail("on-sale");
      if (isBlob(given.sample)) throw fail("field", "sample");
      if (given.file !== undefined) {
        if (!isBlob(given.file) || !given.file.size) throw fail("empty");
        if (!["waiting", "refused"].includes(r.state)) throw fail("on-the-way");
        await letGo(r);
        const f = given.file;
        r.src = [{ as: "source", name: String(f.name ?? r.name).slice(0, 255), size: f.size }];
        Object.assign(r, { name: r.src[0].name, size: f.size, item: null, made: null, found: null, tries: 0, locked: null });
        await keepFile(r, "source", f);
      }
      clean(r, given);
      if (given.price !== undefined) r.price = priceAt(given.price, 0);
      if (r.price === null) { await refuse(r, "field", "price"); return view(r); }
      if (r.state === "refused" || r.state === "locked") await to(r, r.state === "locked" ? "registered" : "waiting");
      if (await stands(r)) await save(r);
      return view(r);
    },
    /** Out of the queue. What is on sale stays on sale (`end` takes it down); what waits at the ledger runs out there. */
    async remove(...some) {
      idle();
      await load();
      for (const r of some.map(find)) {
        await letGo(r);
        rows.splice(rows.indexOf(r), 1);
        await db().step({ put: [], drop: [nameOf(r.n)] });
      }
      watcher?.(list());
    },
    /** The seller picked files again after a break: each goes to the entry that lacks a file of its name and size. Answers how many fitted. */
    async again(files) {
      await load();
      let fitted = 0;
      for (const f of files) {
        for (const r of rows) {
          if (["done", "refused"].includes(r.state)) continue;
          const lost = [];
          for (const s of r.src) if (s.name === f.name && s.size === f.size && !await file(r, s.as)) lost.push(s);
          if (!lost.length || (r.made && await file(r, "work"))) continue;
          await keepFile(r, lost[0].as, f);
          if (["file", "other-file"].includes(r.why) && await source(r)) await note(r, null);
          fitted++;
          break;
        }
      }
      return fitted;
    },

    /**
     * Brings the queue as far as it goes and answers it. Asks for a
     * confirmation with the money key twice per round of `rules.openOffers`
     * works. Throws what stops all of them ("closed", "refused" by the
     * ledger, no connection, a confirmation not given); the queue stays, and
     * the next call goes on.
     */
    run() {
      halted = false;
      busy ??= work().finally(() => { busy = null; });
      return busy;
    },
    /** Stops after the step at hand; `run` goes on later. */
    async stop() {
      halted = true;
      goods.stop();
      cut?.abort();
      await busy?.catch(() => {});
    },
    /** The market closes: the queue is read anew next time. `all`: the device leaves its account. */
    async forget(all = false) {
      await this.stop();
      rows = null;
      if (all) held.clear();
    },
    isRunning: () => !!busy,
    /** What the queue still has to do with a work, by its hash. */
    stateOf: (item) => (rows ?? []).find((r) => r.item === item && r.state !== "refused")?.state ?? null,
  });
}

/** Whether the browser grants `bytes` twice over: the rest of the app needs room too. */
async function roomy(bytes) {
  const e = await globalThis.navigator?.storage?.estimate?.();
  return !!e?.quota && e.quota - (e.usage ?? 0) > 2 * bytes;
}
