// SPDX-License-Identifier: AGPL-3.0-only
// Selling files (ADR 0182): the way of many files onto the shelf (upload.js,
// ADR 0151), packages (ADR 0152) and listening tickets (ADR 0154).
import { parseCents } from "./logic.js";
import { LABELS, STATES, AGE_WORDS } from "./names.js";


export function files(ctx) {
  const { core, engine, look: L } = ctx;
  const { toast, words: W } = core;
  const t = W.t;
  const $ = (sel) => document.querySelector(sel);

  // ------------------------------------------------------------ files on their way

  let picked = [], watched = null;
  const queueOf = async () => {
    const e = await engine();
    if (watched !== e) { watched = e; e.upload.watch((list) => { if (watched === e && core.shows("upload")) drawQueue(e, list); }); }
    return e.upload;
  };
  function drawPicked() {
    $("#upload-word").textContent = picked.length ? t("Pick other files") : t("Pick files");
    $("#upload-button").classList.toggle("primary", !picked.length);
    $("#upload-picked").textContent = !picked.length ? "" : picked.length === 1 ? picked[0].name : t("{n} files, from {first} to {last}", { n: picked.length, first: picked[0].name, last: picked.at(-1).name });
    $("#upload-all").hidden = !picked.length;
    $("#upload-step-box").hidden = picked.length < 2;
    $("#upload-add").textContent = picked.length === 1 ? t("Get this file ready") : t("Get {n} files ready", { n: picked.length });
    stepWords();
  }
  function stepWords() {
    const n = parseCents($("#upload-price").value) ?? 1;
    $("#upload-step-word").textContent = t("One cent more for each: {a}, {b}, {c} …", { a: L.amount(n), b: L.amount(n + 1), c: L.amount(n + 2) });
  }
  $("#upload-price").addEventListener("input", stepWords);
  $("#upload-files").addEventListener("change", () => {
    if (!$("#upload-files").files.length) return;
    picked = [...$("#upload-files").files];
    $("#upload-files").value = "";
    drawPicked();
    $("#upload-price").focus();
  });
  $("#upload-form").addEventListener("submit", async (ev) => {
    ev.preventDefault();
    const price = parseCents($("#upload-price").value), note = $("#upload-note");
    if (!price) { note.textContent = t("Say a price above zero."); return $("#upload-price").focus(); }
    if (!$("#upload-true").checked) { note.textContent = t("Say first that you may offer it and that you describe it truly."); return $("#upload-true").focus(); }
    const code = $("#upload-category").value, age = $("#upload-age").value, label = $("#upload-label").value;
    const done = await L.step($("#upload-add"), note, async () => {
      const q = await queueOf();
      await q.add(picked, {
        price: picked.length > 1 && $("#upload-step").checked ? { from: price, by: 1 } : price, text: $("#upload-text").value.trim(), lang: W.lang, declared: true,
        category: code ? Number(code) : undefined, age: age ? Number(age) : null, label: label ? Number(label) : null, sample: $("#upload-sample").checked ? "auto" : "none",
      });
      return true;
    });
    if (!done) return;
    picked = [];
    $("#upload-true").checked = false;
    drawPicked();
    await upload();
    $("#upload-run").focus();
  });

  /** A file of the queue: what it is, where it stands, and the one thing to do about it. */
  function queued(e, r) {
    const li = L.el("li"), words = L.el("span", "words"), top = L.el("div", "top"), more = L.el("div", "row"), note = $("#upload-note");
    const state = r.state === "refused" || r.why ? null : t(STATES[r.state] ?? STATES.waiting);
    words.append(L.el("span", "name", r.title), L.el("span", "when", state ?? L.plain({ code: r.why, about: r.about }) ?? ""));
    if (r.due) words.append(L.el("span", "when", t("Until {day} you can say that it is yours.", { day: L.day(r.due) })));
    if (r.lowered) words.append(L.el("span", "when", t("In the 1-cent corner it may cost {amount} at most.", { amount: L.amount(r.price) })));
    top.append(words, L.el("span", "c", r.price ? L.amount(r.price) : "–"));
    const add = (text, run) => {
      const b = L.make("button", { type: "button", className: "btn small", textContent: text });
      b.setAttribute("aria-label", `${text}: ${r.title}`);
      b.addEventListener("click", async () => { if (await L.step(b, note, run)) upload(); });
      more.append(b);
    };
    if (r.why === "doubt") add(t("It is something else: go on"), () => e.upload.change(r.n, { sure: true }));
    if (["same-file", "alike", "missed"].includes(r.held)) {
      const text = L.make("textarea", { className: "field small", rows: 2, maxLength: 1000 });
      text.setAttribute("aria-label", t("Why is it yours?"));
      text.placeholder = t("Why is it yours?");
      more.append(text);
      add(t("It is mine"), async () => { if (!text.value.trim()) { text.focus(); return false; } return e.upload.object(r.n, text.value.trim()); });
    }
    if (["objected", "late"].includes(r.held)) {
      const b = L.make("button", { type: "button", className: "btn small", hidden: true });
      more.append(b);
      ctx.quarrel(b, { kind: r.held === "late" ? "late" : "work", id: r.number }, { title: r.title, about: { seller: ctx.me(), item: r.item }, text: async () => r.words }, () => true);
    }
    if (r.state === "done" || r.state === "refused") add(t("Off this list"), async () => { await e.upload.remove(r.n); return true; });
    li.append(top, more);
    return li;
  }
  function drawQueue(e, list) {
    // Somebody writes in one of the rows: painted again when they are done.
    if (document.activeElement?.closest("#upload-list textarea")) return;
    const open = list.filter((r) => !["done", "refused"].includes(r.state)), running = e.upload.isRunning();
    $("#upload-queue").hidden = !list.length;
    $("#upload-list").replaceChildren(...list.map((r) => queued(e, r)));
    $("#upload-again").hidden = !list.some((r) => r.needsFile);
    $("#upload-run").hidden = !open.length;
    $("#upload-run").textContent = running ? t("Pause") : t("Put them on sale");
    core.ui.lock($("#upload-run"), e.isOpen() ? null : "closed");
    $("#upload-confirm").hidden = !open.length;
    $("#upload-confirm").textContent = t("You confirm twice for every {n} files.", { n: ctx.rules.openOffers });
  }
  $("#upload-run").addEventListener("click", async () => {
    const q = await queueOf().catch((e) => void L.say(e)), note = $("#upload-note");
    if (!q) return;
    if (q.isRunning()) { note.textContent = t("One moment …"); await q.stop(); note.textContent = ""; return upload(); }
    note.textContent = t("Keep the app open while the files are on their way.");
    const run = q.run();
    upload();
    try {
      await run;
      ctx.active();
      note.textContent = "";
    } catch (e) { note.textContent = L.plain(e) ?? ""; }
    upload();
  });
  $("#upload-missing").addEventListener("change", async () => {
    const some = [...$("#upload-missing").files];
    $("#upload-missing").value = "";
    try {
      const n = await (await queueOf()).again(some);
      $("#upload-note").textContent = n ? "" : t("None of these is one of the missing files.");
    } catch (e) { L.say(e); }
    upload();
  });
  async function upload() {
    const works = ctx.categories("work").map(([v, name]) => [v, t(name)]);
    if (!$("#upload-category").options.length) {
      L.options($("#upload-category"), [["", t("By the kind of file")], ...works]);
      L.options($("#upload-label"), [["", t("No, it is whole")], ...Object.entries(LABELS).map(([v, name]) => [v, t(name)])]);
      L.options($("#upload-age"), [["", t(AGE_WORDS[""])], ...ctx.rules.ages.map((a) => [a, a ? t("from {n} years", { n: a }) : t(AGE_WORDS[0])])]);
    }
    if (!$("#upload-price").value) $("#upload-price").value = L.amount(1);
    drawPicked();
    const state = $("#upload-state");
    try {
      const e = await engine(), q = await queueOf(), [list, how] = [await q.list(), await e.selling()];
      if (!core.shows("upload")) return;
      // Before the first file: what the money of somebody without an ID does (ADR 0153).
      const corner = how === "corner" ? t("Without an ID you sell in the 1-cent corner. What you earn waits {n} days for your ID; after that it goes back to the buyers.", { n: ctx.rules.corner.showIdWithinDays }) : null;
      const text = !e.isOpen() ? t("Files go on sale when the market is open. You can look at how it works.") : corner ?? (how === "freely" ? "" : L.plain({ code: how }));
      state.hidden = !text;
      state.textContent = text;
      drawQueue(e, list);
    } catch (e) { state.hidden = false; state.textContent = L.plain(e) ?? ""; }
  }

  // ------------------------------------------------------------ packages

  let works = [];
  const chosen = () => [...document.querySelectorAll("#packages-works input:checked")].map((i) => i.value);
  function together() {
    const ids = chosen(), all = works.filter((w) => ids.includes(w.id)).reduce((n, w) => n + w.price, 0);
    $("#packages-alone").textContent = ids.length < 2 ? t("Choose at least two of your files for a package.") : t("One by one they cost {amount} {units}.", { amount: L.amount(all) });
    return all;
  }
  $("#packages-works").addEventListener("change", together);
  function propose(p) {
    for (const i of document.querySelectorAll("#packages-works input")) i.checked = p.works.includes(i.value);
    $("#packages-price").value = L.amount(p.price);
    together();
    $("#packages-title").focus();
  }
  $("#packages-form").addEventListener("submit", async (ev) => {
    ev.preventDefault();
    const ids = chosen(), title = $("#packages-title").value.trim(), price = parseCents($("#packages-price").value), note = $("#packages-note");
    if (ids.length < 2) return void together();
    if (!title) return $("#packages-title").focus();
    if (!price) return $("#packages-price").focus();
    if (!$("#packages-true").checked) return $("#packages-true").focus();
    if (await L.step($("#packages-go"), note, async () => (await engine()).pack({ works: ids, title, price, declared: true }))) {
      toast(t("On the shelf."));
      for (const id of ["#packages-title", "#packages-price"]) $(id).value = "";
      $("#packages-true").checked = false;
      packages();
    }
  });
  async function packages() {
    const note = $("#packages-note");
    note.textContent = t("One moment …");
    try {
      const e = await engine(), [ideas, own, songs] = await Promise.all([e.suggest(), e.own(), e.listenable()]);
      if (!core.shows("packages")) return;
      works = own.filter((o) => !o.removed && o.offer.work && !o.offer.ticket && !o.offer.parts.length).map((o) => o.offer);
      note.textContent = works.length < 2 ? t("A package needs at least two of your files on the shelf.") : "";
      $("#packages-ideas-box").hidden = !ideas.length;
      $("#packages-ideas").replaceChildren(...ideas.map((p) => core.ui.row(() => propose(p), L.el("span", "words", t("{n} files", { n: p.works.length })), L.el("span", "c", t("{amount} {units}", { amount: L.amount(p.price) })))));
      const was = chosen();
      $("#packages-form").hidden = works.length < 2;
      $("#packages-works").replaceChildren(...works.map((w) => L.make("label", { className: "choice" }, L.make("input", { type: "checkbox", value: w.id, checked: was.includes(w.id) }), L.el("span", "", `${w.title} · ${L.amount(w.price)}`))));
      together();
      // -------------------------------------------------------- listening tickets
      const ready = songs.filter((s) => s.ready).length, there = own.some((o) => o.offer.ticket && !o.removed);
      $("#tickets-box").hidden = !songs.length;
      $("#tickets-songs").textContent = t("{ready} of your {n} songs have a copy for listening.", { ready, n: songs.length });
      $("#tickets-prepare").hidden = ready === songs.length;
      $("#tickets-form").hidden = !ready || there;
      const p = e.ticketProposal();
      $("#tickets-minutes").value ||= p.minutes;
      $("#tickets-price").value ||= L.amount(p.price);
      $("#tickets-note").textContent = there ? t("Your ticket is on the shelf.") : "";
    } catch (err) { note.textContent = L.plain(err) ?? ""; }
  }
  $("#tickets-prepare").addEventListener("click", async () => {
    const done = await L.step($("#tickets-prepare"), $("#tickets-note"), async () => (await engine()).prepareListening(), t("The copies are being made. That takes a while; keep the app open."));
    if (!done) return;
    await packages();
    if (done.left.length) $("#tickets-note").textContent = t("Left out: {n}. Either they are no songs, or their key is on another phone.", { n: done.left.length });
  });
  $("#tickets-form").addEventListener("submit", async (ev) => {
    ev.preventDefault();
    const minutes = Number($("#tickets-minutes").value), price = parseCents($("#tickets-price").value);
    if (!Number.isInteger(minutes) || minutes < 1 || minutes > ctx.rules.tickets.longestMinutes) return $("#tickets-minutes").focus();
    if (!price) return $("#tickets-price").focus();
    if (await L.step($("#tickets-go"), $("#tickets-note"), async () => (await engine()).offerTicket({ title: t("Listening ticket, {n} minutes", { n: minutes }), minutes, price, declared: true }))) { toast(t("On the shelf.")); packages(); }
  });

  return {
    forget() { picked = []; works = []; watched = null; $("#upload-list").replaceChildren(); $("#packages-works").replaceChildren(); },
    render: { upload, packages },
  };
}
