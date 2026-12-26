// SPDX-License-Identifier: AGPL-3.0-only
// What the market's screens work out without a screen: amounts, who can do
// what with a sale, what an offer asks for, which piece of a stranger's file
// may be shown. Tests run it (tests/shelf.test.mjs).
import { CATEGORIES, FIELDS, OTHER, WHY } from "./names.js";

/** As in rules/alpha.toml (`market.escrow.*`), for the words of the screens; the ledger keeps the times. */
export const ESCROW = Object.freeze({
  /** Days a seller has to send before the buyer may take the money back (`send_within`). */
  sendWithinDays: 7,
  /** Days after „sent" until the seller is paid if nobody complains (`release_digital`, `release_shipping`). */
  releaseDays: Object.freeze({ digital: 7, shipping: 30 }),
});
const DAY = 86400;

/** 1250 → "12.50"; whole amounts too, so that no price looks like another. */
export const cents = (n, decimal = ".") => (n / 100).toFixed(2).replace(".", decimal);
/** "12,5" → 1250; null when it is no amount above zero. */
export function parseCents(text) {
  const m = /^\s*(\d{1,9})(?:[.,](\d{0,2}))?\s*$/.exec(String(text));
  const n = m ? Number(m[1]) * 100 + Number((m[2] ?? "").padEnd(2, "0")) : 0;
  return n > 0 ? n : null;
}
/** "5", "5,00", "" → hundredths of the cash for the postage, 0 for nothing; null for no amount. */
export const parseCash = (text) => (/^\s*(0*(?:[.,]0*)?)\s*$/.test(String(text)) ? 0 : parseCents(text));

export const categoriesOf = (kind) => Object.entries(CATEGORIES).filter(([, [k]]) => k === kind).map(([code, [, name]]) => [Number(code), name]);

/**
 * What a member can do with a sale now: { main, other }, each may be null.
 * `main` is the usual next step, `other` stands below it. What gives money
 * away before its time – the buyer's „received" while nothing was sent, the
 * seller's „give back" – is never `main`, and is asked for twice (SURE).
 * `now` in seconds. The ledger decides all the same.
 */
export function can(sale, now) {
  const { stage, mine, delivery } = sale;
  const what = (main = null, other = null) => ({ main, other });
  if (mine === "sold") {
    if (stage === "waiting") return what(delivery === "pick-up" ? null : "sent", "giveBack");
    return stage === "sent" || stage === "complained" ? what(null, "giveBack") : what();
  }
  if (stage === "waiting") {
    if (delivery === "pick-up") return now >= sale.bought + ESCROW.sendWithinDays * DAY ? what("received", "cancel") : what("received");
    return what(now >= sale.bought + ESCROW.sendWithinDays * DAY ? "cancel" : null, "received");
  }
  if (stage === "sent") return what("received", "complain");
  return stage === "complained" ? what(null, "received") : what();
}

/** What is asked for twice when it stands below: it cannot be taken back. */
export const SURE = Object.freeze({
  received: "Only when you really have it: the seller is paid at once. Press once more.",
  giveBack: "The buyer gets all of it back, for good. Press once more.",
});

/** The words for what went wrong: `[text, vars]`; null: nothing needs saying (stopped by hand). */
export function why(code, about = "") {
  if (code === "aborted") return null;
  if (code === "field" && FIELDS[about]) return [FIELDS[about]];
  return [WHY[code] ?? OTHER];
}

/**
 * What may be shown of a free sample: { kind: "picture" | "sound", mime,
 * ending }, told from its first bytes, never from what the seller says. Text,
 * drawings with code in them and everything else are null: they wait for the
 * reader (task 2.82).
 */
export function seen(b) {
  const is = (at, ...bytes) => bytes.every((x, i) => b[at + i] === x);
  if (is(0, 0xff, 0xd8, 0xff)) return { kind: "picture", mime: "image/jpeg", ending: "jpg" };
  if (is(0, 0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a)) return { kind: "picture", mime: "image/png", ending: "png" };
  if (is(0, 0x49, 0x44, 0x33) || (b[0] === 0xff && (b[1] & 0xe6) === 0xe2)) return { kind: "sound", mime: "audio/mpeg", ending: "mp3" };
  return null;
}

/**
 * The address in a seller's word about a download: only `https:`, without a
 * name and password in it, to be shown in full before it opens; else null.
 */
export function linkIn(text) {
  const found = /https:\/\/[^\s<>"']+/.exec(String(text))?.[0];
  if (!found) return null;
  try {
    const u = new URL(found);
    return u.protocol === "https:" && !u.username && !u.password ? u.href : null;
  } catch { return null; }
}

/** The offer a form says, as the module takes it (crates/capita-market, door.rs `OfferText`). `f`: see sell.js. */
export function offerOf(f, id) {
  const thing = f.kind === "thing", way = thing && !f.gift ? f.way : thing ? "pick-up" : null;
  const post = way === "post" || way === "both";
  return {
    ...f.keep, id, kind: f.kind, category: f.category, title: f.title.trim(), text: f.text.trim(), lang: f.lang, price: f.price, declared: f.declared === true,
    age: f.age ?? null, photos: f.photos ?? [], gift: f.gift === true,
    country: thing ? f.country || null : null, place: thing && way !== "post" ? f.place.trim() : "",
    pickUp: thing && way !== "post",
    post: post ? f.post : [],
  };
}
/** What an offer on the shelf says, back in the form. */
export function formOf(o) {
  const { id, kind, category, title, text, lang, price, age, photos, country, place, pickUp, post, gift, declared, ...keep } = o;
  return {
    kind, category, title, text, lang, price, age, photos, country: country ?? "", place, post, gift: !!gift, declared: false,
    way: pickUp && post.length ? "both" : post.length ? "post" : "pick-up", keep,
  };
}
