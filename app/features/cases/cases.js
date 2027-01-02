// SPDX-License-Identifier: AGPL-3.0-only
// The screens of the cases and what is new about them (ADR 0196).
//
// Kept on the phone, "cases.book": [{ name, subject, role, title, item,
// seller, came (a key of OUTCOMES, or null while it is open), at (when it
// came), read }]: the ledger forgets a case once it is decided, and the
// outcome is read from what it was about.
import { nameOf } from "../../chain/deciders.js";
import { ABOUT, ANSWERS, BEFORE, BOARD, CAUSES, OUTCOMES, REPORTED, SIDES } from "./names.js";
import { RULES } from "./rules.js";
import { kept } from "./index.js";
import { onLedger } from "./ledger.js";
import * as C from "../../chain/calls.js";
import { fromHex } from "../../chain/keys.js";
import { demo } from "./demo.js";

const DAY = 86400;
const now = () => Math.floor(Date.now() / 1000);

/** Whether who decides should wait for words that are not there yet: until when (seconds), or null. */
export const waitsUntil = (c, at = now()) => {
  const until = c.opened + RULES.waitForWords * DAY;
  return c.silent > 0 && at < until && (c.until === null || until < c.until) ? until : null;
};

export function casework(core, { words: hearing, seal, asked, ask, any }) {
  const { go, toast, words: W, store, news, device: D, ui, shows } = core;
  const t = W.t;
  const $ = (sel) => document.querySelector(sel);
  const make = (tag, cls, text) => Object.assign(document.createElement(tag), { className: cls ?? "", textContent: text ?? "" });
  const source = () => (D.on() ? (real ??= onLedger({ D, words: hearing, seal })) : (made ??= demo({ store, t })));
  const keep = (book) => store.set("book", JSON.stringify(book));
  const note = (name, more) => keep(kept(store).map((k) => (k.name === name ? { ...k, ...more } : k)));
  const day = (secs) => new Date(secs * 1000).toLocaleDateString(W.locale, { day: "numeric", month: "long" });
  const why = (code) => ({ refused: t("The ledger did not take it. Look at it once more."), "no-market": t("This works only together with the market.") })[code];
  const plain = async (e) => (why(e?.code) ? why(e.code) : e?.code ? (await hearing().catch(() => null))?.plain(e) ?? null : ui.plain(e));
  let real = null, made = null, shown = null, report = null;
  /** Reports this member of the board has seen to, by their names. */
  const done = () => { try { return JSON.parse(store.get("done") ?? "[]"); } catch { return []; } };
  /** What was reported to the board, as far as this member has not seen to it; null for everybody else. */
  async function reported() {
    const r = await source().reported(), seen = done();
    return r && { ...r, all: r.all.filter((x) => !seen.includes(x.name)) };
  }

  /** All open cases of this person; the book takes in the new ones and notes what came of those that are gone. */
  async function open() {
    const s = source(), all = await s.all(), book = kept(store);
    for (const c of all.filter((x) => !x.before)) {
      const at = book.findIndex((k) => k.name === c.name), old = at < 0 ? null : book[at];
      if (old && !old.came) continue;
      const { item, seller } = await s.facts(c);
      const fresh = { name: c.name, subject: c.subject, role: c.role, title: old?.title ?? null, item, seller, came: null, at: null, read: false };
      if (old) book[at] = fresh; else book.push(fresh);
    }
    for (const k of book) {
      // Drawn and then replaced: nothing to tell. Else the outcome, once there is one.
      if (k.came || all.some((c) => c.name === k.name) || await s.one(k.subject)) continue;
      const came = await s.cameOf(k);
      if (came) Object.assign(k, { came, at: now() });
      else k.came = "";
    }
    keep(book.filter((k) => k.came !== "" && !(k.at && now() - k.at > RULES.keep * DAY)));
    any(all.length > 0);
    return all;
  }

  const waiting = (all) => all.filter((c) => c.role !== "party" && c.mine === null);

  /** News, and the words on their way: those who decide may have changed since. */
  async function look() {
    const all = await open();
    const tag = (list) => list.map((c) => c.name).sort().join();
    const see = [{ label: t("Look at it"), go: "cases" }];
    const drawn = waiting(all).filter((c) => c.jury), board = waiting(all).filter((c) => !c.jury), say = all.filter((c) => c.role === "party" && !c.spoke && !c.before);
    const before = all.filter((c) => c.before);
    news("drawn", drawn.length ? { kind: "person", tag: tag(drawn), title: t("You were drawn to help decide"), text: t("Two people do not agree. {n} members drawn by chance say who is right, and you are one of them.", { n: drawn[0].seats }), do: see } : null);
    news("board", board.length ? { kind: "person", tag: tag(board), title: board.length === 1 ? t("A case waits for the board") : t("{n} cases wait for the board", { n: board.length }), text: t("Both sides can be read there."), do: see } : null);
    news("say", say.length ? { kind: "person", tag: tag(say), title: t("Others decide about something of yours"), text: t("Say your side, so that they know both."), do: see } : null);
    if (before.length) {
      const [c] = before, name = await nameFor(c);
      news("asked", {
        kind: "person", tag: tag(before), title: t("Somebody says a work of yours is not yours"),
        text: c.until ? t("„{title}“: you can answer until {day}.", { title: name, day: day(c.until) }) : t("„{title}“: say your side, and others decide.", { title: name }), do: see,
      });
    } else news("asked", null);
    await stopped(all);
    const some = await reported().catch((e) => { console.warn("cases", e); return null; });
    any(all.length > 0 || some !== null);
    news("reported", some && (some.all.length || !some.key) ? {
      kind: "person", tag: some.key ? some.all.map((r) => r.name).join() : "key",
      title: !some.key ? t("You are on the board") : some.all.length === 1 ? t("Something was reported to the board") : t("{n} things were reported to the board", { n: some.all.length }),
      text: some.key ? t("Look at it, and let the board decide where it is needed.") : t("Reports come sealed to the board. Your phone needs a key of its own to read them."), do: see,
    } : null);
    for (const k of kept(store)) if (k.came && !k.read) news(`came-${k.name}`, { kind: "arrived", quiet: true, tag: k.came, title: t("It is decided"), text: `${titleOf(k)}: ${t(OUTCOMES[k.came])}`, do: see });
    if (!D.on()) return;
    for (const c of all) if (!c.before && (c.spoke || c.role !== "party")) await source().papers(c.subject).catch((e) => console.warn("cases", e));
  }

  /** The own account is locked since its move to another phone was stopped: others decide, once somebody asks them. */
  async function stopped(all) {
    if (!D.on()) return;
    const id = D.current().account, account = C.decodeAccount(await D.read(C.at.capitaAccount(fromHex(id))));
    const alone = account?.status === "disputed" && !all.some((c) => c.subject.kind === "move");
    news("stopped", alone ? {
      kind: "safety", title: t("The move of your account was stopped"), text: t("It is locked until others have decided to whom it belongs."),
      do: [{ label: t("Let others decide"), run: async () => { ask({ subject: { kind: "move", id } }); go("case"); } }],
    } : null);
  }

  const titleOf = (c) => (c.title ?? kept(store).find((k) => k.name === c.name)?.title) || t(ABOUT[c.subject.kind][0]);
  /** What a work of this person is called, which nobody opened a case about yet. */
  const nameFor = async (c) => (await hearing().then((h) => h.title(c.item)).catch(() => null)) ?? titleOf(c);
  const seenBy = (c) => (c.role === "party" ? (c.spoke ? t("You have said your side.") : t("You have not said your side yet.")) : c.counting ? t("All have answered. Their answers are being counted.") : c.mine !== null ? t("You have answered.") : c.until ? t("Your answer counts until {day}.", { day: day(c.until) }) : t("Waits for your answer."));

  async function list() {
    const all = await open().catch(async (e) => { $("#cases-note").textContent = await plain(e) ?? ""; return null; });
    if (!all || !shows("cases")) return;
    const row = async (c) => {
      const title = c.before ? await nameFor(c) : titleOf(c);
      const words = make("span", "words");
      words.append(make("span", "name", title), make("span", "when", c.before ? t(BEFORE[c.before], { day: c.until ? day(c.until) : "" }) : seenBy(c)));
      return ui.row(() => { ask(c.before ? { subject: c.subject, title, about: { seller: c.seller, item: c.item } } : { subject: c.subject }); go("case"); }, words);
    };
    const past = kept(store).filter((k) => k.came).sort((a, b) => b.at - a.at);
    const fill = (id, rows) => { $(`#cases-${id}-box`).hidden = !rows.length; $(`#cases-${id}`).replaceChildren(...rows); };
    const [duty, own] = await Promise.all([(c) => c.role !== "party", (c) => c.role === "party"].map((f) => Promise.all(all.filter(f).map(row))));
    fill("duty", duty);
    fill("own", own);
    reported().then((some) => {
      $("#cases-key").hidden = !some || some.key;
      fill("reported", (some?.all ?? []).map((r) => {
        const words = make("span", "words");
        words.append(make("span", "name", titleFor(r)), make("span", "when", `${causesOf(r)} · ${day(r.since)}`));
        return ui.row(() => { report = r; go("reported"); }, words);
      }));
    }).catch(async (e) => { $("#cases-note").textContent = await plain(e) ?? ""; });
    fill("past", past.map((k) => {
      const li = make("li"), words = make("span", "words");
      words.append(make("span", "name", titleOf(k)), make("span", "when", `${t(OUTCOMES[k.came])} · ${day(k.at)}`));
      li.append(words);
      return li;
    }));
    $("#cases-note").textContent = all.length || past.length ? "" : t("There is no case of yours.");
    for (const k of past) if (!k.read) { note(k.name, { read: true }); news(`came-${k.name}`, null); }
  }

  // ------------------------------------------- what was reported to the board
  const titleFor = (r) => r.title || t(REPORTED[r.about.kind]);
  const causesOf = (r) => [...new Set(r.reports.map((x) => t(CAUSES[x.cause] ?? CAUSES.other)))].join(", ");
  /** One of them: what is said, and for an offer the way to a decision. */
  function one_report() {
    if (!report) return go("cases", true);
    const r = report;
    $("#reported-title").textContent = titleFor(r);
    $("#reported-what").textContent = `${t(REPORTED[r.about.kind])} · ${r.reports.length === 1 ? t("One person reported it.") : t("{n} people reported it.", { n: r.reports.length })}`;
    const all = r.reports.map((x) => {
      const box = make("div", "fields");
      box.append(make("h3", "section", t(CAUSES[x.cause] ?? CAUSES.other)), make("p", "fine", `${day(x.at)} · ${x.verified ? t("A verified person") : t("Somebody who has not shown an ID")}`));
      if (x.words) box.append(make("p", "long", x.words));
      return box;
    });
    if (r.about.kind === "message" && r.about.text) { const quote = make("div", "card"); quote.append(make("p", "label", t("The message, as the person who reported it copied it")), make("p", "long", r.about.text)); all.unshift(quote); }
    if (r.offer) all.unshift(offerOf(r.offer));
    $("#reported-words").replaceChildren(...all);
    $("#reported-case").hidden = !r.hash;
    $("#reported-note").textContent = r.hash ? t("If the board takes it down, no phone shows it any more.") : r.about.kind === "offer" ? t("This offer is not for sale any more.") : t("The board can read this. People, rooms and messages it cannot take away yet.");
  }
  $("#reported-case").addEventListener("click", () => {
    const r = report;
    const said = r.reports.map((x) => [t(CAUSES[x.cause] ?? CAUSES.other), x.words].filter(Boolean).join(": ")).join("\n\n");
    ask({ subject: { kind: "offer", id: r.hash }, title: titleFor(r), about: { seller: r.about.seller, item: r.about.id }, text: said.slice(0, 4000), others: r.others });
    go("case");
  });
  $("#reported-done").addEventListener("click", () => {
    store.set("done", JSON.stringify([...done(), report.name].slice(-500)));
    report = null;
    go("cases", true);
    look();
  });
  $("#cases-key-go").addEventListener("click", async () => {
    const b = $("#cases-key-go");
    b.disabled = true;
    $("#cases-note").textContent = t("One moment …");
    try { await source().makeReady(); await list(); } catch (e) { $("#cases-note").textContent = await plain(e) ?? ""; } finally { b.disabled = false; }
  });

  /** What a button beside a quarrel may say: "none" (nobody opened a case), "say" (the own side is missing), "open". */
  async function state(subject) {
    const c = await source().one(subject);
    return !c ? "none" : c.role === "party" && !c.spoke ? "say" : "open";
  }

  const offerOf = (o) => {
    const box = make("div", "card"), amount = new Intl.NumberFormat(W.locale, { minimumFractionDigits: 2 }).format((o.price ?? 0) / 100);
    box.append(make("p", "label", t("What was offered")), make("p", "name", o.title), make("p", "fine", t("{amount} {units}", { amount })));
    if (o.text) box.append(make("p", "long", o.text));
    return box;
  };
  const wordsOf = (c, one) => {
    const box = make("div", "fields"), who = one.mine ? t("You") : one.side === null ? t(BOARD) : t(SIDES[c.subject.kind][one.side]);
    box.append(make("h3", "section", who));
    if (one.words) {
      box.append(make("p", "long", one.words.text));
      if (one.words.offer && !one.mine) box.append(offerOf(one.words.offer));
    } else box.append(make("p", "fine", c.role === "party" ? t("Has written. Only who decides can read it.") : t("The words are on their way. They come as soon as a phone that has them is online.")));
    return box;
  };

  /** The open case, or the one about to be opened (`asked`). */
  async function one() {
    const of = asked();
    if (!of) return go("cases", true);
    const name = nameOf(of.subject), same = shown === name, still = () => shows("case") && asked() === of;
    shown = name;
    $("#case-title").textContent = titleOf({ ...of, name });
    $("#case-question").textContent = t(ABOUT[of.subject.kind][1]);
    if (!same) {
      for (const id of ["who", "note", "rule"]) $(`#case-${id}`).textContent = "";
      for (const id of ["ready", "say", "answer"]) $(`#case-${id}`).hidden = true;
      $("#case-words").replaceChildren();
      $("#case-text").value = of.text ?? "";
    }
    try {
      const s = source(), c = await s.one(of.subject);
      if (!still()) return;
      const decides = !!c && c.role !== "party";
      $("#case-who").textContent = !c ? t("A board of the community decides, or {n} members drawn by chance. No names are shown.", { n: RULES.seats })
        : c.counting ? t("{n} members drawn by chance have answered. Their answers are being counted.", { n: c.seats })
        : c.jury ? t("{n} members drawn by chance decide. {done} have answered.", { n: c.seats, done: c.answered }) : t("The board decides. {done} have answered.", { done: c.answered });
      $("#case-say").hidden = decides || !!c?.spoke;
      $("#case-say-go").textContent = c ? t("Send my side") : t("Let others decide");
      if (!c) return;
      const ready = !decides || await s.ready();
      if (!still()) return;
      $("#case-ready").hidden = ready;
      $("#case-answer").hidden = !decides || !ready || (c.jury && c.mine !== null);
      $("#case-decline").hidden = !c.jury;
      if (decides && c.mine !== null) $("#case-note").textContent = c.jury ? t("You have answered. Thank you.") : t("You have answered. While it is open, you can think again.");
      if (decides && $("#case-answers").dataset.of !== name) {
        $("#case-answers").dataset.of = name;
        $("#case-answers").replaceChildren(...ANSWERS[c.subject.kind].map((text, i) => {
          const label = make("label", "choice");
          label.append(Object.assign(document.createElement("input"), { type: "radio", name: "case-answer", value: i, required: true, checked: c.mine === i }), ` ${t(text)}`);
          return label;
        }));
      }
      const wait = decides && c.mine === null ? waitsUntil(c) : null;
      $("#case-rule").textContent = [
        wait ? t("One side has not written yet. It is fair to wait until {day}.", { day: day(wait) }) : "",
        c.jury ? t("The answer in the middle counts. Yours stays secret: only the sum of all answers is opened, once everybody has answered. It cannot be changed.")
          : t("The answer in the middle counts. What you say stands on the ledger until it is decided, without your name."),
      ].filter(Boolean).join(" ");
      if (!ready) return;
      const papers = await s.papers(c.subject);
      if (still() && papers) $("#case-words").replaceChildren(...papers.map((p) => wordsOf(c, p)));
    } catch (e) {
      if (still()) $("#case-note").textContent = await plain(e) ?? "";
    }
  }

  /** What a button asks for, once; then the screen anew. */
  async function step(buttons, job, done) {
    if (buttons.some((b) => b.disabled)) return;
    const of = asked();
    buttons.forEach((b) => { b.disabled = true; });
    $("#case-note").textContent = t("One moment …");
    try {
      await job(of);
      if (asked() === of) $("#case-note").textContent = "";
      if (done) toast(done);
      await one();
      await look();
      return true;
    } catch (e) {
      if (asked() === of) $("#case-note").textContent = await plain(e) ?? "";
    } finally { buttons.forEach((b) => { b.disabled = false; }); }
  }
  $("#case-ready-go").addEventListener("click", () => step([$("#case-ready-go")], () => source().makeReady()));
  $("#case-say").addEventListener("submit", (e) => {
    e.preventDefault();
    const text = $("#case-text").value.trim();
    if (!text) return $("#case-text").focus();
    step([$("#case-say-go")], async (of) => {
      await source().speak(of.subject, text, of.about, of.others);
      $("#case-text").value = "";
      await open();
      if (of.title) note(nameOf(of.subject), { title: of.title });
    }, t("Sent. What is decided stands in News."));
  });
  const both = [$("#case-answer-go"), $("#case-decline")];
  const answer = (said, words) => step(both, (of) => source().answer(of.subject, said, of.jury), words).then((done) => { if (done && asked() && !shows("cases")) go("cases", true); });
  $("#case-answer").addEventListener("submit", (e) => {
    e.preventDefault();
    const said = document.querySelector('input[name="case-answer"]:checked')?.value;
    if (said !== undefined) answer(Number(said), t("Thank you. Your answer counts."));
  });
  $("#case-decline").addEventListener("click", () => answer(null, t("Somebody else is drawn.")));

  return {
    look, list, one, state, report: one_report,
    forget() {
      shown = real = made = report = null;
      $("#case-text").value = "";
      $("#case-words").replaceChildren();
    },
  };
}
