// SPDX-License-Identifier: AGPL-3.0-only
// The figures of the money, in the open (rules 23 and 4; task 2.16): what
// the ledger counts itself, read from the chain as anybody can. A plain
// list; how the page will look and what else it tells is a concept of its
// own (task 2.3). In the demo there is no chain and no figure is made up.
import { at, decodeCount, decodeTotals } from "./chain.js";
import { ageGroups, OLDEST } from "./logic.js";
import { RULES } from "./rules.js";
import { at as ledger, decodeClosedUntil, decodeDay } from "../../chain/calls.js";

export const manifest = Object.freeze({
  id: "statistics",
  title: "Statistics",
  screens: [{ id: "statistics", account: "any" }],
  room: "vote", // numbers are for deciding
  entries: [{ room: "vote", label: "Statistics", go: "statistics" }],
  parts: [],
  rules: ["statistics", "issuance"],
  uses: ["words", "device.on", "device.read"],
  events: {},
});

export const html = `
  <section class="screen" data-screen="statistics">
    <button class="back" data-back aria-label="Back">‹</button>
    <h2>Statistics</h2>
    <p class="sub" id="stat-state" role="status"></p>
    <ul class="list sums" id="stat-list"></ul>
    <div id="stat-ages" hidden>
      <button class="btn small" id="stat-by-age">Members by age</button>
      <ul class="list sums" id="stat-groups"></ul>
      <p class="fine" id="stat-hidden" hidden></p>
    </div>
    <p class="fine">Counted by the ledger itself. Anybody can read the same numbers and check them.</p>
  </section>`;

export const parts = {};

export function install(core) {
  const { words: W, device: D } = core;
  const t = W.t;
  const $ = (sel) => document.querySelector(sel);
  const whole = (n) => n.toLocaleString(W.locale);
  const amount = (cents) =>
    `${(cents / 100).toLocaleString(W.locale, { minimumFractionDigits: 2, maximumFractionDigits: 2 })} ${W.units}`;

  function rows(ul, lines) {
    ul.replaceChildren(...lines.map(([label, value]) => {
      const li = document.createElement("li");
      const what = document.createElement("span");
      what.textContent = label;
      const number = document.createElement("span");
      number.className = "c";
      number.textContent = value;
      li.append(what, number);
      return li;
    }));
  }

  async function statistics() {
    $("#stat-ages").hidden = true;
    rows($("#stat-groups"), []);
    $("#stat-hidden").hidden = true;
    if (!D.on()) {
      rows($("#stat-list"), []);
      $("#stat-state").textContent = t("This is the demo: there is no ledger to count.");
      return;
    }
    $("#stat-state").textContent = t("Reading the ledger …");
    try {
      const last = decodeClosedUntil(await D.read(ledger.closedUntil()));
      const [day, sums] = await Promise.all([
        last === null ? null : D.read(ledger.dayRecord(last)).then(decodeDay),
        D.read(at.totals()).then(decodeTotals),
      ]);
      const lines = [];
      if (day) {
        lines.push(
          [t("Verified members"), whole(day.verifiedMembers)],
          [t("New accounts of the last 12 months, not verified"), whole(day.expectedNewMembers)],
          [t("Sales between members, last 365 days"), amount(day.revenueCents)],
          [t("{units} in circulation"), amount(day.circulationCents)],
          [t("New {units} that sales cover"), amount(day.roomCents)],
          [t("Paid per year of age at a birthday"), amount(day.doseStepCents ?? Math.min(day.baselineCents, day.ceilingCents))],
        );
      }
      lines.push(
        [t("Accounts ever opened"), whole(sums.accountsOpened)],
        [t("{units} given to members so far"), amount(sums.issuedCents)],
        [t("Payments between accounts so far"), amount(sums.paidCents)],
      );
      rows($("#stat-list"), lines);
      $("#stat-state").textContent = day
        ? t("As of {day}.", { day: new Date(last * 86400000).toLocaleDateString(W.locale, { day: "numeric", month: "long", year: "numeric", timeZone: "UTC" }) })
        : t("The ledger has not closed its first day yet.");
      $("#stat-ages").hidden = !day;
    } catch {
      $("#stat-state").textContent = t("No connection. Try again later.");
    }
  }

  // One read for each age: asked for only when somebody wants to see it.
  $("#stat-by-age").addEventListener("click", async () => {
    const button = $("#stat-by-age");
    button.disabled = true;
    try {
      const ages = Array.from({ length: OLDEST + 1 }, (_, age) => age);
      const counts = await Promise.all(ages.map(async (age) => decodeCount(await D.read(at.ofAge(age)))));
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

  return { render: { statistics } };
}
