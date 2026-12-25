// SPDX-License-Identifier: AGPL-3.0-only
// Packages (task 2.77, ADR 0152): works of one seller sold together, one
// price, one payment. What a seller could bundle, and what a package costs
// beside its works bought alone. Putting one on sale is `pack` in market.js.
//
// The proposals follow the owner's table for the corner of small prices
// (rule 37): works from the cheapest up, as many as come to about one unit,
// then the next ones; the same for about five. So the first package is the
// fullest: the way in.
import { MOST_IN_PACKAGE } from "../../chain/market.js";

/** What a package is to come to, in cents: about one and about five. */
export const SIZES = Object.freeze([100, 500]);
/** So many cents more are fine; else one work fewer. */
const OVER = 15;
/** Less than this part of the size is no package of that size. */
const FULL = 0.85;
/** Fewer works are better bought alone. */
const LEAST = 4;

/** Works (cheapest first) cut into runs that come to about `size` cents. */
function runs(works, size) {
  const out = [];
  let run = [], sum = 0;
  const close = () => {
    if (run.length >= LEAST && sum >= size * FULL) out.push({ size, works: run.map((w) => w.id), price: sum });
    [run, sum] = [[], 0];
  };
  for (const w of works) {
    if (run.length && sum + w.price > size + OVER) close();
    run.push(w);
    sum += w.price;
    if (sum >= size || run.length === MOST_IN_PACKAGE) close();
  }
  close();
  return out;
}

/**
 * What could be sold together: [{ size, category, works: [id], price }],
 * `price` = the works bought alone. `works`: [{ id, price, category }] on
 * sale alone; only works of one category go together. `there`: the packages
 * on sale, each a list of ids; they are not proposed again.
 */
export function suggest(works, there = [], sizes = SIZES) {
  const key = (ids) => [...ids].sort().join();
  const known = new Set(there.map(key)), kinds = new Map();
  for (const w of works) kinds.set(w.category, [...(kinds.get(w.category) ?? []), w]);
  return [...kinds].flatMap(([category, all]) => {
    const up = [...all].sort((a, b) => a.price - b.price || (a.id < b.id ? -1 : 1));
    return sizes.flatMap((size) => runs(up, size)).map((p) => ({ ...p, category }));
  }).filter((p) => !known.has(key(p.works)));
}

/**
 * The lowest age mark a package of works with these marks can have, as
 * `Offer::goes_with` asks (crates/capita-market): that of the work for the
 * oldest; an unmarked work may be for adults only.
 */
export function ageFor(marks, ages) {
  const marked = marks.filter((a) => a != null);
  if (marked.length === marks.length) return Math.max(...marked);
  return marked.every((a) => a === Math.min(...ages)) ? null : Math.max(...ages);
}

/** The category most works have, the first of them if several do. */
export function mostly(categories) {
  const many = new Map();
  for (const c of categories) many.set(c, (many.get(c) ?? 0) + 1);
  return [...many].reduce((a, b) => (b[1] > a[1] ? b : a))[0];
}
