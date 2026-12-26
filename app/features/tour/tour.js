// SPDX-License-Identifier: AGPL-3.0-only
// Which stop comes next, and the tour's card and screen (ADR 0184). One stop
// a day at most: the one offered today stays until it is seen or put off;
// the next one comes tomorrow. Kept on the phone only ("tour.state"):
// { seen: [screens], day, offered, done, off }. No points, no counting.
import { STOPS } from "./stops.js";

/** The stops in the order of a door: its screens first, then the others. */
export function ordered(stops, first = []) {
  const rank = (s) => { const i = first.indexOf(s.screen); return i < 0 ? first.length : i; };
  return [...stops].sort((a, b) => rank(a) - rank(b));
}

/**
 * The stop to offer on `day` ("YYYY-MM-DD"), or null; `open(stop)`: whether
 * it can be visited now. Answers the stop and the state to keep.
 */
export function offer(stops, state, day, open) {
  if (state.off) return { stop: null, state };
  if (state.day === day) {
    const same = state.done ? null : stops.find((s) => s.screen === state.offered && open(s)) ?? null;
    return { stop: same, state };
  }
  const stop = stops.find((s) => !state.seen.includes(s.screen) && open(s)) ?? null;
  return { stop, state: stop ? { ...state, day, offered: stop.screen, done: false } : state };
}

/** The state after `screen` was open. */
export function seen(state, screen) {
  if (state.seen.includes(screen)) return state;
  return { ...state, seen: [...state.seen, screen], done: state.done || state.offered === screen };
}

const today = () => {
  const d = new Date(), two = (n) => String(n).padStart(2, "0");
  return `${d.getFullYear()}-${two(d.getMonth() + 1)}-${two(d.getDate())}`;
};

export function tour(core) {
  const { go, words: W, store, news, shows, account, door, ui } = core;
  const t = W.t;
  const $ = (sel) => document.querySelector(sel);
  const read = () => {
    let kept = null;
    try { kept = JSON.parse(store.get("state")); } catch { /* starts afresh */ }
    return { day: null, offered: null, done: false, off: false, ...kept, seen: Array.isArray(kept?.seen) ? kept.seen : [] };
  };
  const keep = (state) => store.set("state", JSON.stringify(state));
  const there = (s) => !!document.querySelector(`.screen[data-screen="${s.screen}"]`);
  const stops = () => ordered(STOPS.filter(there), door.tour());
  const open = (s) => !s.account || account.exists();

  function card() {
    const { stop, state } = offer(stops(), read(), today(), open);
    keep(state);
    if (!stop) return news("next", null);
    news("next", {
      kind: "tour", tag: stop.screen, title: t("A look around"), text: t(stop.sentence),
      do: [
        { label: t("Show me"), go: stop.screen },
        { label: t("Not now"), plain: true, run: () => { keep({ ...read(), done: true }); news("next", null); } },
        { label: t("No tour"), plain: true, run: () => { keep({ ...read(), off: true }); news("next", null); } },
      ],
    });
  }

  function visited() {
    const stop = STOPS.find((s) => shows(s.screen) === "on");
    if (!stop) return;
    const before = read(), after = seen(before, stop.screen);
    if (after === before) return;
    keep(after);
    if (after.done) news("next", null);
  }

  function paint() {
    const state = read();
    $("#tour-list").replaceChildren(...stops().map((s) => {
      const words = Object.assign(document.createElement("span"), { textContent: t(s.sentence) });
      if (state.seen.includes(s.screen)) words.append(Object.assign(document.createElement("span"), { className: "when", textContent: t("You have been there.") }));
      return ui.row(() => go(s.screen), words);
    }));
    $("#tour-switch").textContent = state.off ? t("Show a stop a day again") : t("No more tour cards");
  }
  $("#tour-switch").addEventListener("click", () => {
    const state = read();
    keep({ ...state, off: !state.off, day: null });
    if (!state.off) news("next", null);
    paint();
  });

  return { card, visited, paint };
}
