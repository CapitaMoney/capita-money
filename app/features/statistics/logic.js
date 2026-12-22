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
