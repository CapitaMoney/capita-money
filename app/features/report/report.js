// SPDX-License-Identifier: AGPL-3.0-only
// The report screen, what was reported and what came of it (ADR 0184).
//
// A subject (who says "report.about" gives it): { kind: "offer" | "person" |
// "room" | "message", title, then (the screen to go to afterwards), …the
// fields note.js signs }.
//
// Kept on the phone, "report.book": [{ keys, hidden, kind, title, cause, at,
// words, about (what note.js signs), note (hex, null in the demo), outcome
// (null | "down" | "left") }]. A note counts for a day only (report.rs): the
// phone keeps what it was about, to sign it anew when it can be sent.
// Nobody decides yet (`safety.deciders = "none"`) and there is no desk to
// send to: a network's note waits here until there is one (task 7.7).
import { body, challenge, clean, note } from "./note.js";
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

export function reporting(core, pending) {
  const { go, toast, words: W, store, news, device: D, ui } = core;
  const t = W.t;
  const $ = (sel) => document.querySelector(sel);
  const now = () => Math.floor(Date.now() / 1000);
  const keep = (book) => store.set("book", JSON.stringify(book));
  const causes = () => new Map([...document.querySelectorAll('input[name="report-cause"]')].map((i) => [i.value, i.parentElement.textContent.trim()]));
  let subject = null, sending = false;

  function form() {
    const s = pending();
    if (!s) return go("reports", true);
    if (s !== subject) {
      subject = s;
      $("#report-form").reset();
      $("#report-state").textContent = "";
    }
    $("#report-about").textContent = s.title;
    $("#report-words").maxLength = RULES.chars;
    $("#report-quote").hidden = s.kind !== "message";
    $("#report-wait").textContent = D.on()
      ? t("Those who decide are not chosen yet: until then your report waits on this phone.")
      : t("This is the demo: nothing is sent.");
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
      const at = now(), words = clean($("#report-words").value, RULES.chars);
      let signed = null;
      if (D.on()) {
        const { account, audience } = D.current();
        const bytes = body({ about: s, cause, words, at, by: account, signer: D.keyRaw() });
        say(t("Confirm that it is you."));
        signed = note(bytes, await D.prove(challenge(bytes, audience), t("Send the report")));
      }
      const keys = keysOf(s);
      const { then, ...about } = s;
      // The newest report about a thing is the one that counts.
      keep([...kept(store).filter((r) => !r.keys.some((k) => keys.includes(k))), { keys, hidden: true, kind: s.kind, title: s.title, cause, words, at, about, note: signed, outcome: null }]);
      say("");
      toast(t("Reported. It is hidden on this phone. The answer comes in News."));
      subject = null;
      go(s.then ?? "reports", true);
    } catch (err) {
      say(ui.plain(err) ?? "");
    } finally {
      sending = false;
      $("#report-send").disabled = false;
    }
  });

  /**
   * What became of the reports. Only the demo answers: on a network the
   * answer of those who decide comes with task 7.7 (a public note about the
   * offer, ADR 0161).
   */
  function look() {
    if (D.on()) return;
    const book = kept(store);
    let changed = false;
    for (const r of book) {
      if (!r.outcome && Date.now() - r.at * 1000 >= DEMO_ANSWER_MS) {
        r.outcome = "down";
        changed = true;
      }
      if (r.outcome && !r.read) {
        news(`outcome-${r.at}`, {
          kind: "arrived", quiet: true, tag: r.outcome, title: t("Your report was looked at"),
          text: outcomeWords(r), do: [{ label: t("Look at it"), go: "reports" }],
        });
      }
    }
    if (changed) keep(book);
  }
  const outcomeWords = (r) => (r.outcome === "down" ? t("„{title}“ was taken down. Thank you.", { title: r.title }) : t("„{title}“ was looked at and left as it is.", { title: r.title }));

  function list() {
    const book = kept(store), words = causes();
    const day = (secs) => new Date(secs * 1000).toLocaleDateString(W.locale, { day: "numeric", month: "long" });
    $("#reports-list").replaceChildren(...[...book].reverse().map((r) => {
      const li = document.createElement("li"), left = document.createElement("span");
      left.className = "words";
      const line = (text, cls) => left.append(Object.assign(document.createElement("span"), { className: cls, textContent: text }));
      line(r.title, "name");
      line(`${words.get(r.cause) ?? ""} · ${day(r.at)}`, "when");
      line(r.outcome ? outcomeWords(r) : t("Waits for those who decide."), "when");
      li.append(left);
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
    if (book.some((r) => r.outcome && !r.read)) {
      for (const r of book) if (r.outcome) { r.read = true; news(`outcome-${r.at}`, null); }
      keep(book);
    }
  }

  return { form, look, list };
}
