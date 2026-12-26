// SPDX-License-Identifier: AGPL-3.0-only
// The figures of the statistics page. Pure functions: no network, no screen.

/** The oldest age the page asks for; nobody is known to have been older. */
export const OLDEST = 122;

/**
 * Members by age group: [{ group, people, percent }] for kids, working age
 * and pension age; `people` is null for a group that is not shown. Groups of
 * fewer than `rules.smallestGroup` people are hidden (owner O18). The total
 * is public, so what is hidden can be summed up from the rest: the next
 * smallest groups go too until at least two are hidden and together they are
 * no small group either.
 */
export function ageGroups(counts, rules) {
  const groups = [["kids", 0], ["working", rules.workingFromAge], ["pension", rules.pensionFromAge]]
    .map(([group, from], i, all) => ({
      group, people: counts.slice(from, all[i + 1]?.[1] ?? counts.length).reduce((a, b) => a + b, 0),
    }));
  const total = groups.reduce((a, g) => a + g.people, 0);
  const hidden = new Set();
  let people = 0;
  for (const g of [...groups].sort((a, b) => a.people - b.people)) {
    const enough = hidden.size === 0 || (hidden.size > 1 && people >= rules.smallestGroup);
    if (g.people >= rules.smallestGroup && enough) break;
    hidden.add(g);
    people += g.people;
  }
  return groups.map((g) => (hidden.has(g)
    ? { group: g.group, people: null, percent: null }
    : { group: g.group, people: g.people, percent: Math.round((100 * g.people) / total) }));
}

/**
 * Ratings in the chat, ready to be shown (ADR 0173): [{ group, raters, read,
 * of: [{ kind, percent }] }] for verified and unverified people and for the
 * same people before and after they verified. `percent`: of the messages
 * read, how many were rated so. `of` and `read` are null for a group that
 * fewer than `rules.smallestGroup` people rated (owner O18); before and after
 * are shown together or not at all. The rows are summed up apart, so nothing
 * hidden can be worked out from the others.
 */
export function ratingRows(sums, kinds, rules) {
  const enough = (group) => sums[group].raters >= Math.max(1, rules.smallestGroup);
  const shown = (group) => (group === "before" || group === "after" ? enough("before") && enough("after") : enough(group));
  return ["verified", "unverified", "before", "after"].map((group) => (shown(group)
    ? {
      group, raters: sums[group].raters, read: sums[group].read,
      of: kinds.map((kind, k) => ({ kind, percent: sums[group].read ? (100 * sums[group].rated[k]) / sums[group].read : 0 })),
    }
    : { group, raters: null, read: null, of: null }));
}

/** The days since 1970 (UTC) of the month `day` is in, up to it: { first, days }. */
export function monthDays(day) {
  const first = day - new Date(day * 86400000).getUTCDate() + 1;
  return { first, days: Array.from({ length: day - first + 1 }, (_, i) => first + i) };
}

/** The days a curve reads: the last closed one and every week before it, the oldest first. */
export const sampleDays = (last, weeks = 26) => Array.from({ length: weeks }, (_, i) => last - 7 * (weeks - 1 - i)).filter((d) => d >= 0);

/** The points of a curve from nought, in a field `width` by `height`: [[x, y], …]. */
export function curve(values, width, height) {
  const top = Math.max(1, ...values);
  const round = (n) => Math.round(n * 10) / 10;
  return values.map((v, i) => [round(values.length > 1 ? (i * width) / (values.length - 1) : width), round(height - (Math.max(0, v) * height) / top)]);
}
