// SPDX-License-Identifier: AGPL-3.0-only
// News (task 2.90, ADR 0180): features write nothing on Money any more. They
// hand in notes, the core picks the one that is the card on top of Money and
// shows all of them under the bell. Without a screen, so tests run it.
//
// A note: { kind, title, text, more?, do?, until?, tag?, quiet? }
//   kind   one of RULES.cardOrder: what decides which one is the card
//   title, text, more  words, in the app's language
//   do     buttons: { label, go: screen } or { label, run: async fn, plain? };
//          the first is the main one unless it is `plain`
//   until  milliseconds: from then on it is gone by itself
//   ends   milliseconds: when what it tells of ends; news only from
//          RULES.voteWithinDays before, and gone afterwards
//   tag    what makes it a new piece of news when it changes (an order's
//          number); other words alone do not
//   quiet  only the person may see it: nothing about it is written down
// Never a loss, never a countdown (owner O142): notes say what is there.
import { RULES } from "./rules.js";

/** What a person sees of a note: painted again only when that changes. */
const said = ({ kind, title, text, more, do: buttons }) => JSON.stringify([kind, title, text, more, (buttons ?? []).map((b) => [b.label, b.go])]);

export function notes({ store, now = Date.now, order = RULES.cardOrder, changed = () => {} }) {
  const all = new Map(); // key → note
  const quiet = new Map(); // key → { at, seen }, in memory only
  const kept = () => { try { return JSON.parse(store.get("news")) ?? {}; } catch { return {}; } };
  const write = (book) => (Object.keys(book).length ? store.set("news", JSON.stringify(book)) : store.del("news"));
  /** Since when a note is there and whether it was looked at. */
  function mark(key, note, change) {
    const old = note.quiet ? quiet.get(key) : kept()[key];
    if (!change) return old;
    const next = { ...old, ...change };
    if (note.quiet) quiet.set(key, next); else write({ ...kept(), [key]: next });
    return next;
  }
  function forget(key) {
    quiet.delete(key);
    const { [key]: gone, ...rest } = kept();
    if (gone) write(rest);
  }
  function set(key, note) {
    if (!note) {
      if (!all.delete(key)) return void forget(key);
      forget(key);
      return changed();
    }
    if (!order.includes(note.kind)) throw new Error(`${key}: no kind of news "${note.kind}"`);
    const tag = String(note.tag ?? ""), old = mark(key, note);
    if (!old || old.tag !== tag) mark(key, note, { at: now(), tag, seen: false });
    const before = all.get(key);
    all.set(key, note);
    if (!before || said(before) !== said(note) || old?.tag !== tag) changed();
  }
  /** Everything there is now, newest first: { key, at, seen, …note }. */
  function list() {
    for (const [key, n] of all) if ((n.until ?? n.ends ?? Infinity) <= now()) { all.delete(key); forget(key); }
    return [...all].filter(([, n]) => !n.ends || n.ends - now() <= RULES.voteWithinDays * 86400000).map(([key, n]) => ({ ...n, key, at: mark(key, n)?.at ?? 0, seen: !!mark(key, n)?.seen })).sort((a, b) => b.at - a.at);
  }
  return {
    set,
    list,
    /** The one card: the first kind of the order, within it the newest. */
    card: () => list().sort((a, b) => order.indexOf(a.kind) - order.indexOf(b.kind) || b.at - a.at)[0] ?? null,
    /** How many nobody has looked at yet: the number on the bell. */
    fresh: () => list().filter((n) => !n.seen).length,
    /** The person saw these. */
    see(keys) { for (const key of keys) if (all.has(key) && !mark(key, all.get(key))?.seen) mark(key, all.get(key), { seen: true }); },
    /** The account is gone from this device, and its news with it. */
    clear() { all.clear(); quiet.clear(); store.del("news"); changed(); },
  };
}
