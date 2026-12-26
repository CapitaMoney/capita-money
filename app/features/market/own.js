// SPDX-License-Identifier: AGPL-3.0-only
// The library on the screen (task 2.82, ADR 0183): the list of what was
// bought, a work opened – sound in the player (player.js), pictures, films,
// texts, books and PDFs in the viewer –, and listening tickets. What no part
// of the app can show, can be saved and opened with another app.
import { fileName, shownAs } from "./logic.js";
import { FILE_KINDS } from "./names.js";
import { player } from "./player.js";
import { save } from "./save.js";
import { shown } from "./shown.js";

export function owning(ctx) {
  const { core, engine, look: L } = ctx;
  const { go, toast, ui, words: W } = core, t = W.t;
  const $ = (sel) => document.querySelector(sel);
  const still = (name) => core.shows(name) !== "";
  /** Asked, then pressed once more: a second tap that came too fast to have read it does not count. */
  const READ = 700;
  const meant = (since) => performance.now() - since > READ;

  let work = null; // the work that is open in the viewer: a row of `library()`
  let view = null; // what shows it (shown.js)
  let file = null; // the opened file: { blob, … }
  let painting = null; // which painting of the viewer counts
  let ticket = null; // the listening ticket that is open: { order, offer, … }

  const titleOf = (w) => w.title ?? t("Part {n}", { n: w.nr });
  const size = (bytes) => t("{n} MB", { n: Math.max(0.1, bytes / 1e6).toFixed(1).replace(".", W.decimal) }).replace(" ", "\u00a0");

  // ------------------------------------------------------------ the list

  function state(w) {
    if (w.here) return t(FILE_KINDS[shownAs(w.ending).kind]);
    if (!w.key) return t("The key has not come yet");
    return w.bytes ? t("Not on this phone yet: {size}", { size: size(w.bytes) }) : t("Not on this phone yet");
  }
  function row(w, open) {
    const words = L.el("span", "words"), name = L.el("span", "name", titleOf(w));
    if (w.title) name.lang = w.lang ?? "";
    words.append(name, L.el("span", "when", [w.from && t("from „{title}“", { title: w.from }), state(w)].filter(Boolean).join(" · ")));
    return ui.row(open, L.drawing({ kind: "work", category: w.category }), words);
  }
  /** What was reported stays out of the library until it is shown again (screen "reports"). */
  async function unreported(all) {
    const gone = await ctx.hidden();
    if (!gone) return { ...all, reported: 0 };
    const keep = (x, id) => !gone.has(`offer:${x.seller}/${id}`);
    // a reported package takes its works with it
    const works = all.works.filter((w) => keep(w, w.item) && (!w.pack || keep(w, w.pack))), tickets = all.tickets.filter((x) => keep(x, x.offer.id));
    return { ...all, works, tickets, reported: all.works.length - works.length + all.tickets.length - tickets.length };
  }
  let drawn = ""; // what the list shows; nothing is painted twice
  function draw(all) {
    const now = JSON.stringify([all, W.lang]), was = document.activeElement?.closest?.("[data-work]")?.dataset.work;
    if (now === drawn && $("#library-works").children.length + $("#library-tickets").children.length) return;
    drawn = now;
    const named = (li, name) => { li.dataset.work = name; return li; };
    $("#library-works").replaceChildren(...all.works.map((w) => named(row(w, () => openWork(w, all.works)), `${w.order}-${w.item}`)));
    $("#library-tickets-box").hidden = !all.tickets.length;
    $("#library-tickets").replaceChildren(...all.tickets.map((x) => {
      const words = L.el("span", "words"), name = L.el("span", "name", x.offer.title);
      name.lang = x.offer.lang;
      words.append(name, L.el("span", "when", t("Listening ticket, {n} minutes", { n: x.offer.ticket })));
      return named(ui.row(() => openTicket(x), L.drawing(x.offer), words), x.order);
    }));
    $("#library-fetch").hidden = !all.works.some((w) => w.key && !w.here);
    $("#library-reported").hidden = !all.reported;
    $("#library-reported").textContent = all.reported === 1 ? t("One thing you reported is hidden") : t("{n} things you reported are hidden", { n: all.reported });
    $("#library-elsewhere").hidden = !all.elsewhere;
    $("#library-elsewhere").textContent = all.elsewhere === 1 ? t("One more file was bought on another phone of yours. „Bought on another phone“ brings it here.") : t("{n} more files were bought on another phone of yours. „Bought on another phone“ brings them here.", { n: all.elsewhere });
    // A list painted anew by a late answer gives the keyboard its place back.
    if (was) [...$("#library-works").children, ...$("#library-tickets").children].find((li) => li.dataset.work === was)?.firstElementChild.focus({ preventScroll: true });
  }
  let turn = 0;
  async function paint() {
    const note = $("#library-note"), mine = ++turn, here = () => mine === turn && still("library");
    const says = (all) => { note.textContent = all.works.length || all.tickets.length || all.elsewhere ? "" : t("Nothing here yet. Music, books, pictures and films you buy stand here and stay."); };
    note.textContent = t("One moment …");
    try {
      const e = await engine(), known = await unreported(await e.library(false));
      if (!here()) return;
      $("#library-demo").hidden = !e.isPlay;
      draw(known);
      if (known.works.length || known.tickets.length) note.textContent = "";
      // Then what the ledger says, and the keys that came since.
      let all = await unreported(await e.library());
      if (!here()) return;
      draw(all);
      says(all);
      if (!all.asked && !all.works.some((w) => !w.key)) return;
      await e.fetchKeys();
      all = await unreported(await e.library());
      if (here()) { draw(all); says(all); }
    } catch (e) { if (here()) note.textContent = L.plain(e) ?? ""; }
  }

  // ------------------------------------------------------------ a work

  /** A work as the player takes it; what is not on this phone is not fetched ahead. */
  const track = (w) => ({
    work: w, title: titleOf(w), lang: w.lang, from: w.from, keeps: true, ahead: w.here,
    load: async (tell) => (await engine()).openWork(w.order, w.item, tell),
    place: () => places?.placeIn(w.order, w.item) ?? 0,
    setPlace: (at) => places?.setPlace(w.order, w.item, at),
  });
  /** The engine that knows where somebody stopped; there once a work was opened. */
  let places = null;
  /** The sounds of the same purchase, one after the other. */
  function playFrom(w, all, first = null, replace = false) {
    const together = w.from ? all.filter((x) => x.order === w.order && (x === w || (x.here && shownAs(x.ending).kind === "sound"))) : [w];
    sound.play(together.map(track), together.indexOf(w), first, replace);
  }
  let shelf = [], stop = null; // stops what is being opened
  async function openWork(w, all = [w]) {
    try { places = await engine(); } catch (e) { return void L.say(e); }
    shelf = all;
    if (w.here && shownAs(w.ending).kind === "sound") return playFrom(w, all);
    close();
    work = w;
    go("viewer");
    if (core.shows("viewer")) paintWork();
  }
  function close() {
    if (view?.player && work && file) noteFilm();
    stop?.abort();
    view?.close();
    view = file = null;
    $("#viewer-shown").replaceChildren();
  }
  function noteFilm() {
    const v = view.player;
    if (!v.currentTime) return;
    places.setPlace(work.order, work.item, v.duration && v.currentTime > v.duration - 3 ? 0 : v.currentTime);
  }
  async function paintWork() {
    if (!work) return go("library", true);
    if (view) return;
    const w = work, me = (painting = {}), note = $("#viewer-note"), bar = $("#viewer-load");
    const over = () => painting !== me || work !== w;
    $("#viewer-title").textContent = titleOf(w);
    $("#viewer-title").lang = w.title ? w.lang ?? "" : "";
    $("#viewer-part").textContent = w.from ?? "";
    $("#viewer-do").hidden = $("#viewer-hosts").hidden = $("#viewer-larger").hidden = $("#viewer-again").hidden = true;
    larger(false);
    note.textContent = w.here ? t("One moment …") : t("Fetching it, and looking whether it is safe …");
    bar.value = 0;
    buttons("viewer", w, null); // the „…" is about this one, also while it loads or if it cannot be opened
    try {
      const got = await (await engine()).openWork(w.order, w.item, (share) => { if (!over() && !file) { bar.hidden = false; bar.value = share; } });
      if (over()) return;
      Object.assign(w, { here: got.stays, ending: got.ending, key: true });
      if (!still("viewer")) { work = null; return; }
      if (got.kind === "sound") { work = null; return playFrom(w, shelf, got, true); }
      file = got;
      note.textContent = got.stays ? "" : t("This phone has no room left to keep it.");
      if (got.kind === "other") note.textContent = t("The app cannot show {kind} yet. Save a copy, and open it with another app.", { kind: got.ending.toUpperCase() });
      else {
        stop = new AbortController();
        const now = await shown(L, t, got, { signal: stop.signal, label: titleOf(w), lang: w.lang, store: core.store, place: places.placeIn(w.order, w.item), setPlace: (at) => places?.setPlace(w.order, w.item, at) });
        if (over()) return now.close();
        view = now;
        $("#viewer-shown").dataset.kind = got.kind;
        $("#viewer-shown").replaceChildren(now.el);
        if (got.kind === "picture") { $("#viewer-larger").hidden = false; }
        now.player?.addEventListener("loadedmetadata", () => { const at = places.placeIn(w.order, w.item); if (at) now.player.currentTime = at; }, { once: true });
        for (const name of ["pause", "seeked"]) now.player?.addEventListener(name, () => { if (view === now) noteFilm(); });
        (now.player ?? now.el).addEventListener("error", () => { if (view === now) note.textContent = t("This phone cannot show it. Save a copy, and open it with another app."); });
      }
      buttons("viewer", w, got);
      $("#viewer-hosts").hidden = !got.hosts?.length;
      $("#viewer-hosts").textContent = got.hosts?.length ? t("Links in it lead to: {list}", { list: got.hosts.join(", ") }) : "";
    } catch (e) {
      if (over()) return;
      note.textContent = L.plain(e) ?? "";
      $("#viewer-again").hidden = false;
    } finally { if (painting === me) bar.hidden = true; }
  }
  $("#viewer-again").addEventListener("click", paintWork);
  function larger(yes) {
    const box = $("#viewer-shown");
    box.classList.toggle("larger", yes);
    $("#viewer-larger").textContent = yes ? t("Fit it to the screen") : t("Show it larger");
    // What can be moved sideways has to be reached with the keyboard too.
    if (yes) { box.tabIndex = 0; box.setAttribute("role", "group"); box.setAttribute("aria-label", titleOf(work)); } else { box.removeAttribute("tabindex"); box.removeAttribute("role"); box.removeAttribute("aria-label"); }
  }
  $("#viewer-larger").addEventListener("click", () => larger(!$("#viewer-shown").classList.contains("larger")));
  addEventListener("hashchange", () => { if (location.hash !== "#viewer" && work) { close(); work = null; } });

  // ------------------------------------------------------------ a copy, and room on the phone
  // The same two buttons below the player and below the viewer.

  const open = {}; // screen → { w, got }
  function buttons(screen, w, got) {
    open[screen] = w && got ? { w, got } : null;
    // Reporting a bought work: what it is, and from whom (ADR 0184).
    ctx.reportMenu(screen, w && w.seller && (() => ({ kind: "offer", seller: w.seller, id: w.item, seen: "", title: titleOf(w), then: "library" })));
    $(`#${screen}-do`).hidden = !open[screen];
    $(`#${screen}-off`).hidden = !got?.stays;
    delete $(`#${screen}-off`).dataset.sure;
  }
  for (const screen of ["viewer", "player"]) {
    const note = $(`#${screen}-note`), off = $(`#${screen}-off`);
    $(`#${screen}-save`).addEventListener("click", async () => {
      const { w, got } = open[screen];
      delete off.dataset.sure;
      const how = await L.step($(`#${screen}-save`), note, () => save(got.blob, fileName(w.title ?? w.from, got.ending)));
      if (how === "saved") toast(t("The copy is saved."));
    });
    off.addEventListener("click", async () => {
      const of = open[screen];
      if (!off.dataset.sure) {
        off.dataset.sure = String(performance.now());
        note.textContent = t("You can fetch it again as long as it is kept in the market; after that it is gone. Press once more to take it off this phone.");
        return;
      }
      if (!meant(Number(off.dataset.sure))) return;
      if (!await L.step(off, note, async () => { await (await engine()).offPhone(of.w.order, of.w.item); return true; })) return;
      toast(t("It is off this phone."));
      go("library", true);
    });
  }

  // ------------------------------------------------------------ listening tickets

  async function openTicket(x) {
    ticket = { order: x.order, seller: x.seller, offer: x.offer, songs: null };
    go("ticket");
    if (core.shows("ticket")) paintTicket();
  }
  const left = () => (ticket?.end ? Math.max(0, (ticket.end - Date.now()) / 1000) : ticket?.left ?? 0);
  function drawLeft() {
    if (!ticket?.songs) return;
    const minutes = Math.ceil(left() / 60);
    $("#ticket-left").textContent = !minutes ? t("The time is over. Thank you for listening.") : ticket.end ? (minutes === 1 ? t("One minute left") : t("{n} minutes left", { n: minutes })) : t("{n} minutes, not begun yet", { n: minutes });
  }
  function heard(got) { Object.assign(ticket, { left: got.left, end: got.begun ? Date.now() + got.left * 1000 : null, songs: got.songs }); }
  async function paintTicket() {
    if (!ticket) return go("library", true);
    const mine = ticket, note = $("#ticket-note");
    mine.sure = 0;
    $("#ticket-title").textContent = mine.offer.title;
    $("#ticket-title").lang = mine.offer.lang;
    if (!mine.songs) { $("#ticket-left").textContent = ""; $("#ticket-songs").replaceChildren(); }
    note.textContent = t("One moment …");
    try {
      let got = await (await engine()).listening(mine.order);
      const gone = await ctx.hidden();
      if (ticket !== mine) return;
      if (gone) got = { ...got, songs: got.songs.filter((s) => !gone.has(`offer:${mine.seller}/${s.offer.id}`)) };
      heard(got);
      mine.sure = 0; // the warning goes with the note
      note.textContent = got.songs.length ? "" : t("The seller has no songs in it just now.");
      drawLeft();
      $("#ticket-songs").replaceChildren(...(left() ? got.songs.map((s, i) => {
        const words = L.el("span", "words"), name = L.el("span", "name", s.offer.title);
        name.lang = s.offer.lang;
        words.append(name);
        return ui.row(() => hear(mine, i), L.drawing(s.offer), words);
      }) : []));
    } catch (e) { if (ticket === mine) note.textContent = L.plain(e) ?? ""; }
  }
  function hear(of, i) {
    // The time that begins cannot be stopped again: asked for twice.
    if (!of.end && !of.sure) {
      of.sure = performance.now();
      $("#ticket-note").textContent = t("With the first song the time begins and runs on by the clock, also in a pause. Press once more when you are ready to listen.");
      return;
    }
    if (!of.end && !meant(of.sure)) return;
    sound.play(of.songs.map((s) => ({
      ticket: of, song: s, title: s.offer.title, lang: s.offer.lang, from: of.offer.title, ahead: true,
      load: async (tell) => {
        const got = await (await engine()).song(of.order, s, tell);
        of.end ??= Date.now() + of.left * 1000;
        return got;
      },
      place: () => 0, setPlace() {},
    })), i);
  }
  setInterval(() => { if (ticket && core.shows("ticket") && !document.hidden) drawLeft(); }, 20_000);

  // „Keep this song": bought with the ticket's price off (ADR 0154).
  const keep = $("#player-keep");
  let cost = null, said = 0, paying = false;
  keep.addEventListener("click", async () => {
    const now = sound.now(), { ticket: of, song } = now;
    if (paying) return;
    if (cost === null) {
      const got = await L.step(keep, $("#player-note"), async () => (await engine()).keepCost(song, of.order));
      if (got === undefined || sound.now() !== now) return;
      [cost, said] = [got, performance.now()];
      keep.textContent = t("Buy for {amount} {units}", { amount: L.amount(cost) });
      $("#player-note").textContent = t("The price of the ticket is taken off. You can do this once with each ticket, within {n} days; the ticket cannot be given back afterwards.", { n: ctx.rules.tickets.offWithinDays });
      return;
    }
    if (!meant(said)) return;
    paying = true;
    const price = cost, done = await L.step(keep, $("#player-note"), async () => (await engine()).keep(of.order, song, { cost: price }));
    paying = false;
    if (!done) {
      // The price may be another one now: shown again before anything is paid.
      if (sound.now() === now) { cost = null; keep.textContent = t("Keep this song"); }
      return;
    }
    ctx.active();
    ctx.openSale({ ...done, mine: "bought", offer: song.offer });
    toast(t("Bought. The seller knows."));
  });

  // ------------------------------------------------------------ the player

  const sound = player({ core, look: L, drawn: (track, opened) => {
    buttons("player", track.work ?? null, track.work ? opened : null);
    const { song, ticket: of } = track;
    if (song) ctx.reportMenu("player", () => ({ kind: "offer", seller: of.seller, id: song.offer.id, seen: "", title: song.offer.title, then: "library" }));
    cost = null;
    keep.hidden = !track.ticket || !opened;
    keep.textContent = t("Keep this song");
    if (!keep.hidden) engine().then((e) => ui.lock(keep, e.isOpen() ? "buy" : "closed")).catch(() => {});
  } });

  return {
    /** From a purchase: its work, its ticket, or the list when it holds several. `here()`: whether the person still waits for it. */
    async openBought({ order }, here = () => true) {
      try {
        const { works, tickets } = await unreported(await (await engine()).library(false));
        if (!here()) return undefined;
        const mine = works.filter((w) => w.order === order), x = tickets.find((y) => y.order === order);
        if (x) return openTicket(x);
        return mine.length === 1 ? openWork(mine[0], works) : go("library");
      } catch (e) { return void L.say(e); }
    },
    forget() {
      sound.stop();
      close();
      work = ticket = places = painting = null;
      drawn = "";
      shelf = [];
      open.viewer = open.player = null;
      for (const id of ["#library-works", "#library-tickets", "#ticket-songs"]) $(id).replaceChildren();
      for (const id of ["#viewer-title", "#viewer-part", "#player-title", "#player-part", "#ticket-title"]) $(id).textContent = "";
    },
    render: { library: paint, viewer: paintWork, player: () => sound.render(), ticket: paintTicket },
  };
}
