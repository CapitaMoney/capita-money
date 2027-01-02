// SPDX-License-Identifier: AGPL-3.0-only
// The upload tool (task 2.78, ADR 0151): many digital works put on sale in
// one go. A queue in the phone's store; every file goes its own way through
// it, and one that is refused stops none of the others:
//
//   waiting    picked, with its title, category, label and price
//   ready      made ready and safe (goods.js), its hash is its name
//   checking   handed in at the ledger; our service compares it with the
//              works there are. Held („same-file", „alike": like a work of
//              somebody else) it waits for the seller's word until `due`:
//              `object`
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
import { fromHex, hex } from "../../chain/keys.js";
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
/** So long a work the ledger does not show any more may only be late there, in milliseconds. */
const LATE = 3600 * 1000;
/** The check's no. It may be mistaken: the file stays until the seller takes the entry out. */
const CHECKED = Object.freeze({ 409: "other-file", 413: "too-large", 422: "unreadable", 451: "forbidden" });
/** Files in a row that did not reach the check: then it is away, and not one of them the trouble. */
const AWAY = 2;
/** Steps of one work in one run; more than its way has means that the ledger's answers do not fit together. */
const STEPS = 12;
/** Trouble of this phone: it stops everything. The rest stops one step. */
const HERE = ["not-kept", "no-module", "other-account"];
/** States a work goes through with its files on this phone. */
const UNDER_WAY = STATES.slice(1, 6);

const isBlob = (f) => typeof f?.arrayBuffer === "function" && Number.isSafeInteger(f.size);
const bytesOf = async (blob) => new Uint8Array(await blob.arrayBuffer());
/** Tells picked files apart without reading all of a large one: its size and 16 pieces spread over it. */
async function markOf(blob) {
  const piece = 65536, step = Math.max(piece, Math.floor((blob.size - piece) / 15));
  const parts = Array.from({ length: 16 }, (_, i) => blob.slice(i * step, i * step + piece)).filter((b) => b.size);
  return hex(new Uint8Array(await crypto.subtle.digest("SHA-256", await bytesOf(new Blob([String(blob.size), ...parts])))));
}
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
 * module, answers JSON; `act`, `change`, `told`, `first`, `standing`: as in
 * market.js, and so `selling`, `shop`, `placeOf`, `inCorner` (the 1-cent
 * corner); `same()`: whether the market open here is the one of the
 * device's account; `goods`: goods.js; `room(bytes)`: whether the phone has that
 * much to spare.
 */
export function upload({ D, rules, ready, db, read, lookOver, act, change, told, first, standing, goods, me, selling, shop, placeOf, inCorner, same = () => true, send = (...a) => fetch(...a), wait, room = roomy }) {
  let rows = null, busy = null, halted = false, watcher = null, moved = 0;
  /** Files of the queue in memory: a picked one, or one the store had no room for. */
  const held = new Map();
  /** Works put off in this run: tried, and the next run tries them again. */
  let off = new Set();
  /** Whether this run has its queue, and whether it handed works in already. */
  let began = false, handed = false;
  /** How many steps each work made in this run. */
  let steps = new Map();
  /** Ends a file's way to the check. */
  let cut = null;
  /** What the seller asks for goes one after the other. */
  let line = Promise.resolve();
  function inLine(job) {
    const mine = line.then(job);
    line = mine.catch(() => {});
    return mine;
  }

  // ------------------------------------------------------------ the queue

  /** Nothing is to be done with its files any more. */
  const isOver = (r) => r.state === "done" || (r.state === "refused" && !WORDS.includes(r.why) && !(r.asked && Object.values(CHECKED).includes(r.why)));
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
    const rest = [...there].filter((name) => name.startsWith(PREFIX) && !wanted.has(name.split("/")[0]));
    if (!rows && rest.length) await db().keepFiles({ drop: rest }).catch(() => {});
    rows ??= kept.sort((a, b) => a.n - b.n);
    return rows;
  }
  /** Entries of an account this device left never reach the store of the next one. */
  function ours(...some) {
    if (!same() || !some.every((r) => rows?.includes(r))) throw fail("other-account");
  }
  async function save(...some) {
    ours(...some);
    try {
      await db().step({ put: some.map((r) => [nameOf(r.n), enc.encode(JSON.stringify(r))]), drop: [] });
    } catch { throw fail("not-kept"); }
    watcher?.(list());
  }
  /** To another state; what delayed it is over. */
  async function to(r, state, more = {}) {
    Object.assign(r, { why: null, about: "" }, more, { state });
    moved++;
    steps.set(r.n, (steps.get(r.n) ?? 0) + 1);
    if (steps.get(r.n) > STEPS) off.add(r.n);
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
  const at = (...states) => (rows ?? []).filter((r) => states.includes(r.state) && !off.has(r.n));
  const find = (n) => rows?.find((r) => r.n === n) ?? (() => { throw fail("gone"); })();
  const whenIdle = (job) => (busy ? Promise.reject(fail("busy")) : inLine(job));

  // ------------------------------------------------------------ its files

  const fileName = (r, as) => `${nameOf(r.n)}/${as}`;
  async function file(r, as) {
    const name = fileName(r, as);
    return held.get(name) ?? await db().file(name).catch(() => undefined) ?? null;
  }
  /** Whether it is in the store; else it is in memory, and the seller picks it again after a break. */
  async function keepFile(r, as, blob) {
    ours(r);
    const name = fileName(r, as);
    try {
      if (!await room(blob.size)) throw fail("no-room");
      await db().keepFiles({ put: [[name, blob]] });
      held.delete(name);
      return true;
    } catch {
      held.set(name, blob);
      return false;
    }
  }
  async function drop(names) {
    names.forEach((n) => held.delete(n));
    await db().keepFiles({ drop: names }).catch(() => {});
  }
  function letGo(r, all = ["source", "own", "work", "sample", ...r.src.map((s) => s.as)]) {
    ours(r);
    return drop([...new Set(all)].map((as) => fileName(r, as)));
  }

  /** The picked files of a work, or null when one is not here any more. */
  async function source(r) {
    const all = {};
    for (const { as } of r.src) if (!(all[as] = await file(r, as))) return null;
    return all;
  }
  /** What the seller chose and the made file contains. */
  const choice = (r) => ({ title: r.title, beside: r.beside, sample: r.sample, take: r.take ?? 0 });
  /** The files a source gives that can be sold, the best first. */
  const mains = (good) => good.files.filter((f) => !FREE.includes(f.role));
  /** Made ready: { good, work, sample } – throws what the file is refused for. */
  async function make(r, { title, beside, sample: wanted, take = 0 } = choice(r)) {
    const src = await source(r);
    if (!src) return null;
    const how = { ...rules.formats, file_bytes: MAX_WORK, sample_bytes: rules.sampleBytes };
    const main = (good, n = 0) => mains(good)[n];
    const good = await goods.ready(src.source, r.name, {
      beside: { ...beside, title },
      subtitles: r.src.filter((s) => s.as.startsWith("sub-")).map((s) => src[s.as]),
      rules: how,
    });
    let sample = null;
    if (src.own) {
      sample = main(await goods.ready(src.own, r.src.find((s) => s.as === "own").name, { rules: how }).catch((e) => {
        throw e.code === "aborted" || e.code === "no-module" ? e : fail("sample", e.code);
      }));
      if (sample.bytes > rules.sampleBytes) throw fail("sample", "too-large");
    } else if (wanted === "auto") sample = good.files.find((f) => FREE.includes(f.role)) ?? null;
    const work = main(good, take);
    if (!work) throw fail("field", "take");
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
    const kept = [await keepFile(r, "work", blob(work)), !sample || await keepFile(r, "sample", blob(sample))];
    // Written down before the original goes: a break in between finds one of
    // them. No room for the made ones: then the original stays.
    await save(r);
    if (kept.every(Boolean)) await letGo(r, r.src.map((s) => s.as));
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
      try { got = await make(r, r.how); } catch (e) {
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
    title: r.title, text: r.text, lang: r.lang, price: r.price, age: r.age, declared: r.declared, corner: r.corner ?? null, ...r.locked,
  });
  /** What a work's offer is refused for goes to the work; the rest is the run's trouble. */
  const OFFER = ["field", "banned", "not-in-country", "not-declared", "malformed", "app"];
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

  /**
   * Where the ledger has a work now; one that is held there is put off, and
   * says so with `due`, the time until which the seller may object.
   */
  async function settle(r) {
    const now = await standing(r.item);
    if (now.where !== "no") r.lost = null;
    if (now.where === "yours") {
      if (r.state !== "registered") await to(r, "registered", { due: null, held: null });
    } else if (now.where === "taken") await refuse(r, "taken");
    else if (now.where !== "no") {
      Object.assign(r, { number: now.number, due: now.due, held: now.where === "checking" ? null : now.where });
      if (now.like) r.found = { percent: null, ...r.found, earlier: now.like };
      if (r.state !== "checking") await to(r, "checking");
      if (now.where !== "checking") await putOff(r, now.where);
    } else if (r.state !== "ready") {
      // It was there and is not any more: its time ran out, or it was decided
      // against the seller – or one node is behind: only what is still so an
      // hour later counts. Never handed in again by itself: a work found to
      // be somebody else's would count against the seller once more.
      r.lost ??= Date.now();
      if (Date.now() > r.lost + LATE) await refuse(r, "lapsed"); else await putOff(r, "later");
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
        item, how: choice(r), kind: good.kind, facts: good.facts, notes: good.notes, made: { work: about(work), sample: about(sample) },
        others: good.files.filter((f) => f !== work && f !== sample).map((f) => ({ role: f.role, ending: f.ending, bytes: f.bytes, take: FREE.includes(f.role) ? null : mains(good).indexOf(f) })),
      });
      if (twin()) { await refuse(r, "twice", twin().name); continue; }
      if (!await stands(r)) continue;
      // Somebody else's: handing it in would count against the seller (rule 28).
      if ((await standing(item)).where === "taken") { await refuse(r, "taken"); continue; }
      await keepMade(r, got);
      await to(r, "ready");
    }
  }

  async function handIn() {
    for (const r of at("ready")) await settle(r);
    const open = at("ready");
    if (halted || !open.length) return;
    // Not before the seller has shown what the ledger asks for.
    const how = await selling();
    if (how.startsWith("no-")) throw fail(how);
    // Without an ID each work takes a place in the 1-cent corner.
    const { places: most, taken } = how === "corner" ? await shop() : { places: Infinity, taken: 0 };
    if (most <= taken) { for (const r of open) await note(r, "corner-full"); return; }
    const waiting = (await D.under(M.at.casesOf(await first()))).length;
    const places = Math.max(0, Math.min(rules.openOffers - waiting, most - taken, M.MOST_AT_ONCE));
    // No place at the ledger: works of another phone, or held ones, wait.
    // And no confirmation after the other for a place or two each.
    if (!places || (handed && places < Math.min(open.length, rules.openOffers / 4))) { for (const r of open) await note(r, "no-place"); return; }
    const round = open.slice(0, places);
    const look = () => Promise.all(round.map((r) => standing(r.item)));
    ours(...round);
    try {
      await act(M.registerMany(round.map((r) => fromHex(r.item))), "Offer your works", async () => ((await look()).some((s) => s.where !== "no") ? true : null));
    } catch (e) {
      // None was taken: the seller's trouble, unless these alone were left over before.
      if (e.code !== "refused" || !round.every((r) => r.tries)) throw e;
    }
    handed = true;
    for (const r of round) {
      if (await settle(r) !== "ready") continue;
      // The ledger took the others and not this one.
      r.tries = (r.tries ?? 0) + 1;
      if (r.tries > 1) await refuse(r, "ledger"); else await putOff(r, "ledger");
    }
  }

  /** Brings one work to the checking service: "sent", "again" (it does not know the case yet), "away", "tomorrow", or null. */
  async function bring(r, place) {
    const blobs = await made(r);
    if (!blobs) return null;
    let status, said;
    cut = new AbortController();
    const clock = setTimeout(() => cut?.abort(), TRAVEL);
    try {
      // Without a type of content: then the browser asks nothing beforehand.
      const answer = await send(`${place}/v1/check/${r.number}`, {
        method: "POST", body: new Blob([blobs.work]), credentials: "omit", referrerPolicy: "no-referrer", redirect: "error", signal: cut.signal,
      });
      [status, said] = [answer.status, await answer.json()];
    } catch {
      if (halted) return null;
      // This file, or the service: the next one tells. It goes last from now on.
      r.failed = (r.failed ?? 0) + 1;
      await putOff(r, "no-check");
      return "away";
    } finally { clearTimeout(clock); cut = null; }
    const words = typeof said?.message === "string" ? said.message : "";
    r.failed = 0;
    if (status === 200) {
      // Only for the seller to read; what counts is what the ledger says.
      if (said?.found === "alike") {
        const like = typeof said.earlier === "string" && /^[0-9a-f]{64}$/.test(said.earlier) ? said.earlier : null;
        r.found = { earlier: like, percent: Number.isSafeInteger(said.alikePercent) ? said.alikePercent : null };
      }
      if (said?.brought === true) return "sent";
      // Found, but the ledger was not told: asked once more, it tells it again.
      await putOff(r, "later");
      return null;
    }
    if (status === 404) return "again";
    if (status === 429) return "tomorrow";
    if (CHECKED[status]) await refuse(Object.assign(r, { asked: true }), CHECKED[status], words);
    else await putOff(r, "later", words);
    return null;
  }

  async function check() {
    let open = at("checking").sort((a, b) => (a.failed ?? 0) - (b.failed ?? 0));
    if (!open.length) return;
    const place = worksAt((await D.serviceInfo().catch(() => null))?.works);
    const sent = [], isOpen = (r) => r.state === "checking" && !off.has(r.n);
    for (let round = 0, away = 0; open.length && round < 3 && !halted; round++) {
      if (round) await wait(async () => null, 6);
      const later = [];
      for (const r of open) {
        if (halted) return;
        await settle(r);
        if (!isOpen(r)) continue;
        if (!place || away >= AWAY) { await putOff(r, "no-check"); continue; }
        const now = await bring(r, place);
        if (now === "away") away++; else if (now) away = 0;
        if (now === "sent") sent.push(r);
        if (now === "again") later.push(r);
        // Too many files of this seller could not be read today: this one was not looked at.
        if (now === "tomorrow") for (const o of open) if (isOpen(o) && !sent.includes(o)) await putOff(o, "tomorrow");
      }
      open = later;
    }
    for (const r of open) if (isOpen(r)) await putOff(r, "later");
    // The ledger writes the finding into a block.
    await wait(async () => {
      for (const r of sent) if (isOpen(r)) await settle(r);
      return !sent.some(isOpen) || halted ? true : null;
    }, 60);
    for (const r of sent) if (isOpen(r)) await putOff(r, "later");
  }

  /**
   * A work that has a place in the 1-cent corner is offered there, for at
   * most what the place allows: `lowered` is what the seller had asked. One
   * without a place that needs one is put off: the node may be behind.
   */
  async function corner(r) {
    const place = await placeOf(r.item);
    if (!place && await selling() !== "freely") { await putOff(r, "later"); return false; }
    // Out of the corner again, it costs what was asked.
    const asked = r.lowered ?? r.price, { price } = place ? inCorner(place, asked) : { price: asked };
    Object.assign(r, { corner: place, price, lowered: price === asked ? null : asked });
    return true;
  }

  async function lock() {
    if (!at("registered").length) return;
    const large = (o) => (o.work?.bytes ?? 0) + (o.sample?.bytes ?? 0) + (o.listen?.bytes ?? 0);
    const others = (ids) => own.filter((o) => !ids.has(o.offer.id));
    const own = await read("own", me());
    const room = await selling() === "freely" ? rules.sellerFileBytes : rules.corner.sellerFileBytes;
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
      if (!await corner(r)) continue;
      if (!await stands(r)) continue;
      const beside = rows.filter((o) => o !== r && o.state === "locked");
      const rest = others(new Set([r, ...beside].map((o) => o.item)));
      if (rest.length + beside.length + 1 > rules.most) { await refuse(r, "too-many", rules.most); continue; }
      const sum = [...rest.map((o) => o.offer), ...beside.map((o) => o.locked), r.locked].reduce((n, o) => n + large(o), 0);
      if (sum > room) { await refuse(r, "too-much", room); continue; }
      await to(r, "locked");
    }
  }

  async function publish() {
    // Taken out of the registry since it was locked: hosts would refuse it.
    for (const r of at("locked")) if ((await standing(r.item)).where !== "yours") await settle(r); else await corner(r);
    const now = at("locked");
    if (halted || !now.length) return;
    const own = await read("own", me());
    // Signed before: it is on this phone, and maybe on no host yet.
    const same = (offer, there) => Object.entries(offer).every(([k, v]) => JSON.stringify(v ?? null) === JSON.stringify(there[k] ?? null));
    const known = (r) => own.find((o) => o.offer.id === r.item);
    const put = now.filter((r) => !(known(r) && !known(r).removed && same(offerOf(r), known(r).offer)));
    // The same work once more renews its offer; the photos and the copy for listening stay.
    ours(...now);
    if (put.length) await change({ put: put.map((r) => ({ ...offerOf(r), photos: known(r)?.offer.photos ?? [], listen: known(r)?.offer.listen ?? null })) });
    else {
      try { told(await read("push", me())); } catch (e) {
        for (const r of now) await putOff(r, e.code ?? "net", e.about);
        return;
      }
    }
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
    await line;
    if (!rules.open) throw fail("closed");
    await load();
    [off, steps, began, handed] = [new Set(), new Map(), true, false];
    let trouble = null;
    for (let before = -1; !halted && before !== moved;) {
      before = moved;
      for (const step of [makeReady, handIn, check, lock]) {
        if (halted || (trouble && step === handIn)) continue;
        // Not handed in: works that are further on go on, and then it is said.
        try { await step(); } catch (e) {
          if (step !== handIn || HERE.includes(e.code)) throw e;
          trouble = e;
        }
      }
      // One confirmation for as many as can be: all of a round, or what is left.
      const some = at("locked").length;
      if (!halted && some && (before === moved || some >= rules.openOffers)) await publish();
      if (!halted) await give();
    }
    if (trouble) throw trouble;
    return list();
  }

  // ------------------------------------------------------------ for the screen

  const view = (r) => ({
    n: r.n, name: r.name, size: r.size, title: r.title, text: r.text, category: r.category, label: r.label, lang: r.lang, price: r.price, age: r.age,
    state: r.state, why: r.why, about: r.about, item: r.item, kind: r.kind, facts: r.facts, notes: r.notes,
    /** Made besides (another paper, the lossless sound …): not sold, unless the same file is picked again with this `take`. */
    others: r.others ?? [], take: r.take ?? 0,
    sample: r.made?.sample ? r.made.sample.bytes : null, found: r.found ?? null,
    /**
     * Held at the ledger: „same-file" or „alike" – until `due` (seconds) the
     * seller may `object` –, or „objected". „missed": that time went by, and
     * they may object once later, until `due`; then „late".
     */
    held: r.held ?? null, number: r.number ?? null, words: r.words ?? "", due: r.held ? r.due ?? null : null,
    /** Its place in the 1-cent corner, and what was asked before the place set the price; else null. */
    corner: r.corner ?? null, lowered: r.lowered ?? null,
    /** The seller has to pick the file again (`again`). */
    needsFile: ["file", "other-file"].includes(r.why) && r.state !== "refused",
  });
  const list = () => (rows ?? []).map(view);

  const FIELDS = ["title", "text", "category", "label", "lang", "price", "age", "declared", "sample", "beside", "take", "sure"];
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
     * take, sure }; `all`: the same for all of them. `price`: cents, or { from,
     * by }: a step per file. `sample`: "auto" (a short piece or a small
     * picture, where the kind has one), "none", or a file. `take`: which
     * of the files made of it is this work (0: the first; see `others`), so
     * the same file picked twice gives two works for one package. `declared`: the
     * seller says that nothing banned is offered. Answers the new entries;
     * what cannot stand is refused at once and says why.
     */
    add: (files, all = {}) => inLine(async () => {
      await load();
      const taken = rows.filter((r) => r.state !== "refused" && r.state !== "done").length + (await read("own", me())).length;
      const fresh = [];
      for (const [place, one] of [...files].entries()) {
        const given = { ...all, ...(isBlob(one) ? { file: one } : one) }, f = given.file;
        const r = {
          n: (rows.at(-1)?.n ?? 0) + 1, name: String(f?.name ?? "").slice(0, 255), size: f?.size ?? 0, title: "", text: "", category: null, label: null, lang: "en", age: null,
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
        try {
          r.src = [];
          for (const [as, b] of picked) r.src.push({ as, name: String(b.name ?? r.name).slice(0, 255), size: b.size, mark: await markOf(b) });
        } catch { r.src = []; await refuse(r, "empty"); continue; } // it cannot be read (any more)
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
    }),

    /** Changes what is said about a file that is not on the shelf yet; a refused one waits again. `given.file`: another file in its place, before it is handed in. */
    change: (n, given) => whenIdle(async () => {
      await load();
      const r = find(n);
      if (["on-shelf", "done"].includes(r.state)) throw fail("on-sale");
      if (isBlob(given.sample)) throw fail("field", "sample");
      // They are in the made file, whose hash the ledger may know.
      const isMade = UNDER_WAY.includes(r.state) || (r.made && !!await file(r, "work"));
      for (const k of ["sample", "beside", "take"]) if (given[k] !== undefined && isMade && given.file === undefined) throw fail("on-the-way", k);
      if (given.file !== undefined) {
        if (!isBlob(given.file) || !given.file.size) throw fail("empty");
        if (!["waiting", "refused"].includes(r.state)) throw fail("on-the-way");
        await letGo(r);
        const f = given.file;
        r.src = [{ as: "source", name: String(f.name ?? r.name).slice(0, 255), size: f.size, mark: await markOf(f) }];
        Object.assign(r, { name: r.src[0].name, size: f.size, item: null, made: null, found: null, how: null, tries: 0, asked: false, failed: 0, locked: null });
        await keepFile(r, "source", f);
      }
      clean(r, given);
      if (given.price !== undefined) Object.assign(r, { price: priceAt(given.price, 0), lowered: null });
      if (r.price === null) { await refuse(r, "field", "price"); return view(r); }
      if (r.state === "refused" || r.state === "locked") await to(r, r.state === "locked" ? "registered" : "waiting");
      if (await stands(r)) await save(r);
      return view(r);
    }),
    /** Out of the queue. What is on sale stays on sale (`end` takes it down); what waits at the ledger runs out there. */
    remove: (...some) => whenIdle(async () => {
      await load();
      for (const r of some.map(find)) {
        await letGo(r);
        rows.splice(rows.indexOf(r), 1);
        await db().step({ put: [], drop: [nameOf(r.n)] });
      }
      watcher?.(list());
    }),
    /**
     * The seller's word on a held work: it is theirs, or something else.
     * The ledger gets the hash of the words; the words go to who decides
     * (the screen says where to). Without it a „same-file" ends as a
     * violation when `due` is over, and can be said once later („missed").
     */
    object: (n, words) => whenIdle(async () => {
      await load();
      const r = find(n);
      if (!["same-file", "alike", "missed"].includes(r.held) || !String(words ?? "").trim()) throw fail("field", "words");
      const reason = new Uint8Array(await crypto.subtle.digest("SHA-256", enc.encode(String(words))));
      const then = r.held === "missed" ? "late" : "objected";
      const seen = async () => (await standing(r.item)).where === then || null;
      await act(M.object(r.number, reason), "Object", seen);
      Object.assign(r, { words: String(words), held: then, due: null });
      await note(r, then);
      return view(r);
    }),
    /** The seller picked files again after a break: each goes to the entry that lacks this very file, whatever it is called now. Answers how many fitted. */
    again: (files) => inLine(async () => {
      await load();
      let fitted = 0;
      for (const f of files) {
        const mark = await markOf(f).catch(() => null);
        let fits = false;
        // Several works may be made of one file (`take`).
        for (const r of rows) {
          if (["done", "refused"].includes(r.state)) continue;
          const lost = [];
          for (const s of r.src) if (mark && s.mark === mark && !await file(r, s.as)) lost.push(s);
          if (!lost.length || (r.made && await file(r, "work"))) continue;
          await keepFile(r, lost[0].as, f);
          if (["file", "other-file"].includes(r.why) && await source(r)) await note(r, null);
          fits = true;
        }
        if (fits) fitted++;
      }
      return fitted;
    }),

    /**
     * Brings the queue as far as it goes and answers it. Asks for a
     * confirmation with the money key twice per round of `rules.openOffers`
     * works; fewer than a quarter of a round are not handed in after
     * another („no-place": the next run goes on). Throws what stops all of them ("closed", "refused" by the
     * ledger, no connection, a confirmation not given); the queue stays, and
     * the next call goes on.
     */
    run() {
      halted = false;
      busy ??= work().finally(() => { busy = null; began = false; });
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
      await line;
      rows = null;
      if (all) held.clear();
    },
    /** At once: the device has another account now, and what still runs here must not touch its queue. */
    leaveBehind() {
      halted ||= began;
      goods.stop();
      cut?.abort();
      rows = null;
      held.clear();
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
