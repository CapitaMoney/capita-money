// SPDX-License-Identifier: AGPL-3.0-only
// The cases of the demo: one to help decide, one of one's own, both made up
// (examples of nobody). It answers the calls of ledger.js, so the screens do
// not know which one they have. Nothing is sent, nobody decides.
import { nameOf } from "../../chain/deciders.js";

const DAY = 86400;
export function demo({ store, t, now = () => Math.floor(Date.now() / 1000) }) {
  const kept = () => { try { return JSON.parse(store.get("demo") ?? "null") ?? {}; } catch { return {}; } };
  const keep = (more) => store.set("demo", JSON.stringify({ since: now(), ...kept(), ...more }));
  const subject = (id) => ({ kind: "sale", id });
  function cases() {
    const k = kept(), since = k.since ?? now();
    const one = (id, more) => ({ subject: subject(id), name: nameOf(subject(id)), jury: true, seats: 5, answered: 2, mine: null, spoke: false, silent: 0, opened: since - DAY, until: null, ...more });
    return [
      ...(k.answered === undefined ? [one(1, { role: "juror", until: since + 6 * DAY })] : []),
      ...[subject(2), ...Object.values(k.said ?? {}).map((s) => s.subject)].filter((s, i, all) => all.findIndex((o) => nameOf(o) === nameOf(s)) === i).map((s) => {
        const spoke = !!k.said?.[nameOf(s)];
        return { ...one(2, { role: "party", jury: s.id === 2, answered: 0, spoke, silent: spoke && s.id === 2 ? 0 : 1 }), subject: s, name: nameOf(s) };
      }),
    ];
  }
  const papers = () => [
    { side: 0, mine: false, words: { text: t("The bicycle came without the lamp that is in the picture. I wrote twice and heard nothing."), at: now() - DAY, offer: { title: t("Bicycle, hardly used"), text: t("With lamp and lock."), price: 4500 } } },
    { side: 1, mine: false, words: { text: t("The lamp was in the parcel, in the small bag. I had no time to answer earlier."), at: now() - DAY / 2, offer: null } },
  ];
  return Object.freeze({
    isDemo: true,
    async all() { if (!kept().since) keep({}); return cases(); },
    one: async (s) => cases().find((c) => c.name === nameOf(s)) ?? null,
    facts: async () => ({ purchase: { amount: 4500 } }),
    cameOf: async () => "paid",
    ready: async () => !!kept().desk,
    async makeReady() { keep({ desk: true }); },
    async papers(s) {
      const { text } = kept().said?.[nameOf(s)] ?? {};
      return s.id === 1 ? papers() : [...(s.id === 2 ? [{ side: 1, mine: false, words: null }] : []), ...(text ? [{ side: 0, mine: true, words: { text, at: now(), offer: null } }] : [])];
    },
    async speak(s, text) { keep({ desk: true, said: { ...kept().said, [nameOf(s)]: { subject: s, text } } }); },
    async answer(_, said) { keep({ answered: said }); },
  });
}
