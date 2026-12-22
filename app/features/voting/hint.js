// SPDX-License-Identifier: AGPL-3.0-only
// The hint that a vote can be changed unseen (owner H2, verification.md
// §9.7, ADR 0053): once per vote, at the first start of the app after a
// random moment – so nobody who stood beside the voter can wait for it.
// A list { poll: { made, at, closes } }, times in seconds.

/** The app left alone for so long comes back like a new start, seconds. */
export const AWAY = 300;

/** The list kept for `network` from its stored text; another network's polls have other numbers. */
export function listOf(text, network) {
  try { const kept = JSON.parse(text); return kept.network === network ? kept.list : {}; } catch { return {}; }
}
export const textOf = (list, network) => JSON.stringify({ network, list });

/** The list with a new hint for a vote cast at `now`. `share`: of the time left, 0 to 1; `random`: 0 to 1. */
export function planned(list, poll, now, closes, share, random) {
  if (!(share > 0) || closes <= now) return list;
  return { ...list, [poll]: { made: now, at: Math.floor(now + (closes - now) * share * random), closes } };
}

/** The poll whose hint is due when the app started at `started`, or null. */
export function due(list, now, started) {
  const hit = Object.entries(list).find(([, h]) => h.made < started && h.at <= now && now < h.closes);
  return hit ? Number(hit[0]) : null;
}

/** The list without the hint of `poll` and those of closed polls. */
export const without = (list, poll, now) =>
  Object.fromEntries(Object.entries(list).filter(([n, h]) => Number(n) !== poll && now < h.closes));
