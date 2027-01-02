// SPDX-License-Identifier: AGPL-3.0-only
// The report screen, what was reported and what came of it (ADR 0184, 0196).
//
// A subject (who says "report.about" gives it): { kind: "offer" | "person" |
// "room" | "message", title, then (the screen to go to afterwards), …the
// fields the market's module seals (crates/capita-market/src/door.rs
// `write_report`) }.
//
// A report goes sealed to each member of the board, by way of the market's
// module (the bus's "market.hearing"). As long as there is no board, or no
// module, it waits on this phone. A registered work that is somebody else's
// goes on the ledger (`works.report`): its seller is asked, and who found it
// gets a reward out of what the thief earns (rule 28).
//
// Kept on the phone, "report.book": [{ keys, hidden, kind, title, cause, at,
// words, about, outcome, … }], and of a sealed one: draft, proof (hex; to
// send it to who joins the board later), sent (when), all (everybody on the
// board has it); of one on the ledger: work { item, seller, number, due,
// left (cents the finder still gets), paid }. outcome: null | "down" | "left"
// | "stolen" | "own".
import { fromHex, hex, proofBytes } from "../../chain/keys.js";
import { RULES } from "./rules.js";
import { kept } from "./index.js";

/** The demo plays an answer, this long after the report. */
export const DEMO_ANSWER_MS = 30_000;

/** What on this phone is hidden with a report about `s` (also the names others ask by). */
export function keysOf(s) {
  if (s.kind === "offer") return [`offer:${s.seller}/${s.id}`];
  if (s.kind === "person") return [s.phone, s.account].filter((x) => x && !/^0+$/.test(x)).map((x) => `person:${x}`);
  if (s.kind === "room") return [`room:${s.room}`];
  return [`message:${s.id}`];
}

/** Whether another report may be sent today (`safety.reports_per_day`). */
export const mayReport = (book, now) => book.filter((r) => Math.floor(r.at / 86400) === Math.floor(now / 86400)).length < RULES.perDay;

/** What came of a report, in words. Keys of the language tables (scripts/lang-keys.mjs). */
export const OUTCOMES = Object.freeze({
  down: "„{title}“ was taken down. Thank you.",
  left: "„{title}“ was looked at and left as it is.",
  stolen: "„{title}“ was stolen and is no longer sold. Thank you.",
  own: "„{title}“ is the seller’s own work. It stays.",
});

const DAY = 86400;
/**
 * How a reward goes on: `known` { left, paid }, `seen` { left, full } of the
 * ledger. What is gone from there was paid, unless others pushed it out.
 */
export function rewarded(known, { left, full }) {
  if (left !== null) return { left, paid: known.paid + Math.max(0, (known.left ?? left) - left) };
  return { left: 0, paid: known.paid + (full ? 0 : known.left ?? 0) };
}

export function reporting(core, pending) {
  const { go, toast, words: W, store, news, device: D, ui, bus } = core;
  const t = W.t;
  const $ = (sel) => document.querySelector(sel);
  const now = () => Math.floor(Date.now() / 1000);
  const keep = (book) => store.set("book", JSON.stringify(book));
  const causes = () => new Map([...document.querySelectorAll('input[name="report-cause"]')].map((i) => [i.value, i.parentElement.textContent.trim()]));
  let subject = null, sending = false, looking = null;
  const amount = (cents) => new Intl.NumberFormat(W.locale, { minimumFractionDigits: 2 }).format(cents / 100);
  const change = (at, more) => keep(kept(store).map((r) => (r.at === at ? { ...r, ...more } : r)));
  /** The market's module, or null where this copy of the app has none. */
  const module = async () => (await bus.emit("market.hearing").catch(() => []))[0] ?? null;

  function form() {
    const s = pending();
    if (!s) return go("reports", true);
    if (s !== subject) {
      subject = s;
      $("#report-form").reset();
      $("#report-state").textContent = "";
      $("#report-work").hidden = true;
    }
    $("#report-about").textContent = s.title;
    $("#report-words").maxLength = RULES.chars;
    $("#report-quote").hidden = s.kind !== "message";
    $("#report-wait").textContent = D.on() ? "" : t("This is the demo: nothing is sent.");
    if (D.on()) (async () => {
      const there = await module().then((m) => m?.reports.board()).catch(() => 0);
      if (!there && subject === s) $("#report-wait").textContent = t("Those who decide are not chosen yet: until then your report waits on this phone.");
    })();
  }

  /** The registered work a report says was stolen, where that goes on the ledger; else null. */
  const registered = async (m, s, cause) => (RULES.works && m && cause === "copies" && s?.kind === "offer" ? m.reports.work(s.id) : null);
  const stealable = (w) => !!w && !w.stolen && w.number === null;
  for (const i of document.querySelectorAll('input[name="report-cause"]')) i.addEventListener("change", async () => {
    const s = subject, w = D.on() ? await registered(await module(), s, i.value).catch(() => null) : null;
    if (subject === s && i.checked) $("#report-work").hidden = !stealable(w);
  });

  /** Signs a report and sends it to the board. Answers what to keep; null: there is no board yet. */
  async function send(m, { about, cause, words }, ask) {
    if (!m || !await m.reports.board()) return null;
    ask?.();
    const { draft, challenge } = await m.reports.write({ about, cause, words });
    const proof = hex(proofBytes(await D.prove(fromHex(challenge), "Send the report")));
    return { draft, proof, ...await hand(m, { draft, proof }) };
  }
  /** Gives a signed report to whom it has not reached yet. */
  async function hand(m, { draft, proof }) {
    const got = await m.reports.tell(draft, proof).catch((e) => { console.warn("report", e); return null; });
    return got?.reached ? { sent: now(), all: got.reached === got.board } : { all: false };
  }

  $("#report-form").addEventListener("submit", async (e) => {
    e.preventDefault();
    const s = subject, cause = document.querySelector('input[name="report-cause"]:checked')?.value;
    if (!s || !cause || sending) return;
    const say = (text) => { $("#report-state").textContent = text; };
    if (!mayReport(kept(store), now())) return say(t("That is enough reports for today. Come back tomorrow."));
    sending = true;
    $("#report-send").disabled = true;
    try {
      const at = now(), words = $("#report-words").value.trim().slice(0, RULES.chars);
      const { then, ...about } = s;
      let more = {};
      if (D.on()) {
        const m = await module();
        const work = await registered(m, s, cause);
        more = stealable(work)
          ? { work: { item: s.id, seller: work.seller, left: null, paid: 0, ...await m.reports.steal(s.id, words) } }
          : await send(m, { about, cause, words }, () => say(t("Confirm that it is you."))) ?? {};
      }
      const keys = keysOf(s);
      // The newest report about a thing is the one that counts.
      keep([...kept(store).filter((r) => !r.keys.some((k) => keys.includes(k))), { keys, hidden: true, kind: s.kind, title: s.title, cause, words, at, about, outcome: null, ...more }]);
      say("");
      toast(t("Reported. It is hidden on this phone. The answer comes in News."));
      subject = null;
      go(s.then ?? "reports", true);
    } catch (err) {
      say(err?.code ? (await module())?.plain(err) ?? "" : ui.plain(err) ?? "");
    } finally {
      sending = false;
      $("#report-send").disabled = false;
    }
  });

  /** What became of the reports: the demo plays an answer, a network's is read from the ledger. */
  function look() {
    return (looking ??= (D.on() ? onNetwork() : played()).catch((e) => console.warn("report", e)).finally(() => { looking = null; }));
  }
  async function played() {
    for (const r of kept(store)) if (!r.outcome && Date.now() - r.at * 1000 >= DEMO_ANSWER_MS) change(r.at, { outcome: "down" });
    tell();
  }
  async function onNetwork() {
    const open = kept(store).filter((r) => !r.outcome || (r.outcome === "stolen" && r.work.left !== 0));
    const m = open.length ? await module() : null;
    if (m) {
      const board = await m.reports.board();
      for (const r of open) {
        // Older than anybody reads it: written anew, if its owner still wants to.
        if (r.draft && now() - r.at > RULES.days * DAY) Object.assign(r, { draft: null, sent: null, all: false });
        change(r.at, { draft: r.draft, sent: r.sent, all: r.all, ...(r.work ? await ofWork(m, r) : await ofReport(m, r, board)) });
      }
    }
    tell();
  }
  async function ofReport(m, r, board) {
    const said = r.about?.kind === "offer" && /^(?!0+$)[0-9a-f]{64}$/.test(r.about.seen ?? "") ? await m.reports.decided(r.about.seen) : null;
    if (said !== null) return { outcome: said ? "down" : "left" };
    if (r.draft) return r.all ? {} : hand(m, r);
    return { ready: board > 0 };
  }
  async function ofWork(m, { work, outcome }) {
    const w = await m.reports.work(work.item);
    if (!outcome && w?.number === work.number) return { work: { ...work, due: w.held.due, disputed: w.held.stage === "disputed" } };
    if (!w?.stolen) return { outcome: "own", work: { ...work, disputed: false, left: 0 } };
    return { outcome: "stolen", work: { ...work, disputed: false, ...rewarded(work, await m.reports.reward(work.seller, work.number)) } };
  }

  /** What is new about them, in News. */
  function tell() {
    const book = kept(store), ready = book.filter((r) => r.ready && !r.draft && !r.outcome);
    const see = [{ label: t("Look at it"), go: "reports" }];
    news("ready", ready.length ? { kind: "person", tag: String(ready.length), title: t("Your report can be sent now"), text: t("There are people now who decide about reports. Yours waits on this phone until you send it."), do: see } : null);
    for (const r of book) {
      if (r.outcome && !r.read) news(`outcome-${r.at}`, { kind: "arrived", quiet: true, tag: r.outcome, title: t("Your report was looked at"), text: outcomeWords(r), do: see });
      if (r.work?.disputed) news(`work-${r.at}`, { kind: "person", tag: "disputed", title: t("You can let others decide"), text: t("„{title}“: the seller has had time to answer. Now others can look at it.", { title: r.title }), do: see });
      else if (r.work) news(`work-${r.at}`, null);
      if (r.work?.paid > (r.work.seen ?? 0)) news(`paid-${r.at}`, { kind: "arrived", tag: String(r.work.paid), title: t("{amount} {units} for what you found", { amount: amount(r.work.paid) }), text: t("„{title}“ was stolen. Out of what its seller earned you got a reward.", { title: r.title }), do: see });
    }
  }
  const outcomeWords = (r) => t(OUTCOMES[r.outcome], { title: r.title });
  const day = (secs) => new Date(secs * 1000).toLocaleDateString(W.locale, { day: "numeric", month: "long" });
  function state(r) {
    if (r.outcome) return outcomeWords(r);
    if (r.work) return r.work.disputed ? t("The seller has had time to answer. Now others can look at it.") : r.work.due ? t("The seller can answer until {day}.", { day: day(r.work.due) }) : t("The seller is asked.");
    if (r.sent) return t("Those who decide have it.");
    return r.draft ? t("On its way to those who decide.") : t("Waits for those who decide.");
  }

  /** An older report, now that there is somebody to read it. */
  async function sendNow(r, b) {
    b.disabled = true;
    try {
      const more = await send(await module(), r);
      if (more) change(r.at, { ...more, at: now(), ready: false });
      tell();
      list();
    } catch (e) {
      $("#reports-note").textContent = e?.code ? (await module())?.plain(e) ?? "" : ui.plain(e) ?? "";
      b.disabled = false;
    }
  }

  function list() {
    const book = kept(store), words = causes();
    $("#reports-note").textContent = "";
    $("#reports-list").replaceChildren(...[...book].reverse().map((r) => {
      const li = document.createElement("li"), left = document.createElement("span");
      left.className = "words";
      const line = (text, cls) => left.append(Object.assign(document.createElement("span"), { className: cls, textContent: text }));
      line(r.title, "name");
      line(`${words.get(r.cause) ?? ""} · ${day(r.at)}`, "when");
      line(state(r), "when");
      if (r.work?.paid) line(t("You got {amount} {units} for it.", { amount: amount(r.work.paid) }), "when");
      li.append(left);
      const small = (text, run) => { const b = ui.button(text, false, () => run(b)); b.classList.add("small"); li.append(b); };
      if (r.ready && !r.draft && !r.outcome) small(t("Send it now"), (b) => sendNow(r, b));
      if (r.work?.disputed) small(t("Let others decide"), () => bus.emit("cases.open", { subject: { kind: "work", id: r.work.number }, title: r.title, about: { seller: r.work.seller, item: r.work.item }, text: r.words }).catch(() => {}));
      if (r.hidden) {
        const b = ui.button(t("Show it again"), false, () => {
          keep(kept(store).map((x) => (x.at === r.at ? { ...x, hidden: false } : x)));
          list();
          $("#reports-list button, [data-screen='reports'] h2")?.focus();
        });
        b.classList.add("small");
        li.append(b);
      }
      return li;
    }));
    // Seen here: the news about it goes.
    for (const r of book) {
      if (r.outcome) news(`outcome-${r.at}`, null);
      if (r.work?.paid) news(`paid-${r.at}`, null);
    }
    keep(book.map((r) => ({ ...r, read: !!r.outcome, ...(r.work ? { work: { ...r.work, seen: r.work.paid } } : {}) })));
  }

  return { form, look, list };
}
