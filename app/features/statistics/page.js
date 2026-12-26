// SPDX-License-Identifier: AGPL-3.0-only
// The statistics page at work (task 2.16, ADR 0184), loaded when the page is
// first opened: three numbers on top, what people got with their money,
// curves, then the rest. Everything is what the ledger counts itself; the
// phone sends nothing about what anybody does.
import { at, decodeAmount, decodeCount, decodePaidBy, decodeRatings, decodeTotals } from "./chain.js";
import { ageGroups, curve, monthDays, ratingRows, sampleDays, OLDEST } from "./logic.js";
import { RULES } from "./rules.js";
import { at as ledger, decodeClosedUntil, decodeDay } from "../../chain/calls.js";

const SVG = "http://www.w3.org/2000/svg";
/** The ways a paid thing came, in the order of `Market::PaidBy`. */
const WAYS = ["Downloads", "Handed over in person", "Sent by post"];
/** `ratings.kinds` and the groups of people, in words. */
const KINDS = { helpful: "Helpful", friendly: "Friendly", insulting: "Insulting", bullying: "Bullying", spam: "Advertising" };
const GROUPS = {
  verified: "Written by verified people", unverified: "Written by people not verified",
  before: "The same people before they verified", after: "The same people after they verified",
};
/** The words this file hands to t() out of a list (scripts/lang-keys.mjs). */
export const WORDS = Object.freeze([...WAYS, ...Object.values(KINDS), ...Object.values(GROUPS)]);

export function statisticsPage(core) {
  const { words: W, device: D } = core;
  const t = W.t;
  const $ = (sel) => document.querySelector(sel);
  const whole = (n) => n.toLocaleString(W.locale);
  const amount = (cents) =>
    `${(cents / 100).toLocaleString(W.locale, { minimumFractionDigits: 2, maximumFractionDigits: 2 })} ${W.units}`;
  const date = (day, how = { day: "numeric", month: "long", year: "numeric" }) =>
    new Date(day * 86400000).toLocaleDateString(W.locale, { ...how, timeZone: "UTC" });
  const el = (tag, cls, text) => {
    const e = document.createElement(tag);
    if (cls) e.className = cls;
    if (text !== undefined) e.textContent = text;
    return e;
  };

  function rows(ul, lines) {
    ul.replaceChildren(...lines.map(([label, value]) => {
      const li = el("li");
      li.append(el("span", "", label), el("span", "c", value));
      return li;
    }));
  }

  /**
   * One curve from nought: a line, the last value in words, what a finger or
   * the pointer is on, and the numbers as a list.
   */
  function figure(title, points, show) {
    const box = el("figure", "curve");
    const last = points[points.length - 1];
    const line = curve(points.map((p) => p.value), 300, 80);
    const svg = document.createElementNS(SVG, "svg");
    svg.setAttribute("viewBox", "-4 -4 308 88");
    svg.setAttribute("role", "img");
    svg.setAttribute("aria-label", t("{what}: {from} on {first}, {to} on {last}", {
      what: title, from: show(points[0].value), first: date(points[0].day), to: show(last.value), last: date(last.day),
    }));
    const add = (tag, attrs) => {
      const e = document.createElementNS(SVG, tag);
      for (const [k, v] of Object.entries(attrs)) e.setAttribute(k, v);
      svg.append(e);
      return e;
    };
    add("line", { x1: 0, y1: 80, x2: 300, y2: 80, class: "base" });
    add("polyline", { points: line.map((p) => p.join(",")).join(" "), class: "line" });
    const dot = add("circle", { r: 4, class: "dot" });
    const caption = el("p", "fine");
    const on = (i) => {
      dot.setAttribute("cx", line[i][0]);
      dot.setAttribute("cy", line[i][1]);
      caption.textContent = `${date(points[i].day)}: ${show(points[i].value)}`;
    };
    const near = (e) => {
      const r = svg.getBoundingClientRect();
      const share = Math.min(1, Math.max(0, (e.clientX - r.left) / r.width));
      on(Math.round(((getComputedStyle(svg).direction === "rtl" ? 1 - share : share)) * (points.length - 1)));
    };
    svg.addEventListener("pointerdown", near);
    svg.addEventListener("pointermove", near);
    svg.addEventListener("pointerleave", () => on(points.length - 1));
    on(points.length - 1);
    const numbers = el("details", "curve-numbers");
    const list = el("ul", "list sums");
    rows(list, points.map((p) => [date(p.day, { day: "numeric", month: "short", year: "numeric" }), show(p.value)]));
    numbers.append(el("summary", "", t("The numbers")), list);
    box.append(el("figcaption", "label", title), svg, caption, numbers);
    return box;
  }

  function hide() {
    for (const id of ["#stat-top", "#stat-got", "#stat-ages", "#stat-ratings"]) $(id).hidden = true;
    for (const id of ["#stat-top", "#stat-curves", "#stat-ratings"]) $(id).replaceChildren();
    for (const id of ["#stat-list", "#stat-groups", "#stat-kinds"]) rows($(id), []);
    $("#stat-hidden").hidden = true;
    $("#stat-dose").textContent = "";
  }

  const read = async (key, decode) => decode(await D.read(key));

  /** The three numbers on top: of the month the last closed day is in. */
  async function top(last, day) {
    const { first, days } = monthDays(last);
    const [before, sales] = await Promise.all([
      read(ledger.dayRecord(first - 1), decodeDay),
      Promise.all(days.map((d) => read(at.salesOn(d), decodeAmount))),
    ]);
    const more = day.circulationCents - (before?.circulationCents ?? 0);
    $("#stat-top").replaceChildren(...[
      [whole(day.verifiedMembers), t("Verified members")],
      [`${more > 0 ? "+" : ""}${amount(more)}`, t("New {units} this month")],
      [amount(sales.reduce((a, b) => a + b, 0)), t("Sales between members this month")],
    ].map(([number, label]) => {
      const tile = el("p", "stat-tile");
      tile.append(el("strong", "", number), el("span", "", label));
      return tile;
    }));
    $("#stat-top").hidden = false;
  }

  /** What paid sales of the market were for; a way fewer than so many took is not shown. */
  async function got() {
    const paid = await read(at.paidBy(), decodePaidBy);
    rows($("#stat-kinds"), WAYS.map((way, k) => [t(way), paid[k] >= RULES.smallestGroup ? whole(paid[k]) : "–"]));
    const hidden = paid.some((n) => n < RULES.smallestGroup);
    $("#stat-few").hidden = !hidden;
    $("#stat-few").textContent = t("“–”: fewer than {n} sales are not shown.", { n: RULES.smallestGroup });
    $("#stat-got").hidden = false;
  }

  async function curves(last) {
    const days = sampleDays(last);
    const read_ = await Promise.all(days.map((d) => read(ledger.dayRecord(d), decodeDay)));
    const known = days.map((day, i) => ({ day, record: read_[i] })).filter((x) => x.record);
    if (known.length < 2) return;
    $("#stat-curves").replaceChildren(
      figure(t("Verified members"), known.map((x) => ({ day: x.day, value: x.record.verifiedMembers })), whole),
      figure(t("{units} in circulation"), known.map((x) => ({ day: x.day, value: x.record.circulationCents })), amount),
    );
  }

  /** What people in the chat rated (ADR 0173), of this month and the one before; off with `ratings.on`. */
  async function ratings() {
    if (!RULES.ratings.on) return;
    const month = Math.floor(Date.now() / 1000 / RULES.ratings.periodSecs);
    const sums = await Promise.all([month - 1, month].map((m) => read(at.ratings(m), decodeRatings)));
    const box = $("#stat-ratings");
    box.replaceChildren(el("h3", "", t("How messages in the chat were rated")));
    sums.forEach((sum, i) => {
      const shown = ratingRows(sum, RULES.ratings.kinds, RULES).filter((r) => r.of);
      box.append(el("p", "label", i ? t("This month so far") : t("Last month")));
      if (!shown.length) return box.append(el("p", "fine", t("Not enough people have rated yet.")));
      for (const r of shown) {
        const list = el("ul", "list sums");
        rows(list, r.of.map((o) => [t(KINDS[o.kind] ?? o.kind), `${o.percent.toLocaleString(W.locale, { maximumFractionDigits: 1 })} %`]));
        box.append(el("p", "fine", t(GROUPS[r.group])), list);
      }
    });
    box.hidden = false;
  }

  // One read for each age: asked for only when somebody wants to see it.
  $("#stat-by-age").addEventListener("click", async () => {
    const button = $("#stat-by-age");
    button.disabled = true;
    try {
      const ages = Array.from({ length: OLDEST + 1 }, (_, age) => age);
      const counts = await Promise.all(ages.map((age) => read(at.ofAge(age), decodeCount)));
      const names = {
        kids: t("Under {age}", { age: RULES.workingFromAge }),
        working: t("{from} to {to}", { from: RULES.workingFromAge, to: RULES.pensionFromAge - 1 }),
        pension: t("{age} and older", { age: RULES.pensionFromAge }),
      };
      const groups = ageGroups(counts, RULES);
      rows($("#stat-groups"), groups.map((g) => [names[g.group], g.people === null ? "–" : `${whole(g.people)} (${g.percent} %)`]));
      $("#stat-hidden").hidden = groups.every((g) => g.people !== null);
      $("#stat-hidden").textContent = t("“–”: a group of fewer than {n} people is not shown, nor a second one that would give it away.", { n: RULES.smallestGroup });
    } catch {
      $("#stat-state").textContent = t("No connection. Try again later.");
    } finally {
      button.disabled = false;
    }
  });

  let turn = 0;
  return async function statistics() {
    const mine = ++turn;
    hide();
    if (!D.on()) {
      $("#stat-state").textContent = t("This is the demo: there is no ledger to count.");
      return;
    }
    $("#stat-state").textContent = t("Reading the ledger …");
    try {
      const last = await read(ledger.closedUntil(), decodeClosedUntil);
      const [day, sums] = await Promise.all([
        last === null ? null : read(ledger.dayRecord(last), decodeDay),
        read(at.totals(), decodeTotals),
      ]);
      if (mine !== turn) return;
      const lines = [];
      if (day) {
        const step = day.doseStepCents ?? Math.min(day.baselineCents, day.ceilingCents);
        const { kind, cents } = day.change;
        // The direction, calmly: no alarm when it is less (M10).
        const way = kind === "rise" ? t("{amount} more than before.", { amount: amount(cents) })
          : kind === "fall" ? t("{amount} less than before.", { amount: amount(cents) }) : t("As before.");
        $("#stat-dose").textContent = `${t("Paid per year of age at a birthday: {amount}.", { amount: amount(step) })} ${way}`;
        lines.push(
          [t("New accounts of the last 12 months, not verified"), whole(day.expectedNewMembers)],
          [t("Sales between members, last 365 days"), amount(day.revenueCents)],
          [t("{units} in circulation"), amount(day.circulationCents)],
          [t("New {units} that sales cover"), amount(day.roomCents)],
        );
      }
      lines.push(
        [t("Accounts ever opened"), whole(sums.accountsOpened)],
        [t("{units} given to members so far"), amount(sums.issuedCents)],
        [t("Payments between accounts so far"), amount(sums.paidCents)],
      );
      rows($("#stat-list"), lines);
      $("#stat-state").textContent = day ? t("As of {day}.", { day: date(last) }) : t("The ledger has not closed its first day yet.");
      $("#stat-ages").hidden = !day;
      // What needs many reads comes after what is one.
      if (day) await top(last, day);
      await got();
      if (day) await curves(last);
      await ratings();
    } catch {
      if (mine === turn) $("#stat-state").textContent = t("No connection. Try again later.");
    }
  };
}
