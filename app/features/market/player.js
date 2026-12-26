// SPDX-License-Identifier: AGPL-3.0-only
// The player for sound (task 2.82, ADR 0183): bought music and audiobooks,
// and the songs of a listening ticket. It goes on where somebody stopped,
// jumps to chapters, plays faster or slower, and goes on with the next one.
// The buttons on the lock screen and on headphones work too (Media Session).
// Who leaves the screen stops it: nothing sounds that cannot be seen.
import { clock } from "./logic.js";

const RATES = [0.75, 1, 1.25, 1.5, 1.75, 2];
/** Seconds between two notes of where somebody is; so near the end it counts as heard. */
const NOTE = 5, END = 3;
/** After so many seconds the next one is fetched, if it is not on the phone. */
const AHEAD = 5;

/**
 * `play(list, nr, first, replace)`: tracks { title, lang, from, load(tell) → what the
 * engine opened, place() → seconds, setPlace(at), ahead, paint() }; `first`:
 * the opened track `nr`, if it is there. `drawn(track, opened)`: the buttons
 * below are the caller's.
 */
export function player({ core, look: L, drawn }) {
  const { go, words: W, store } = core, t = W.t;
  const $ = (sel) => document.querySelector(sel);
  const sound = new Audio();
  sound.preload = "auto";
  let list = [], nr = -1, open = null, loading = null, url = null, noted = 0, dragging = false, next = null;

  const track = () => list[nr] ?? null;
  const media = globalThis.navigator?.mediaSession;
  const rate = () => { const r = Number(store.get("rate")); return RATES.includes(r) ? r : 1; };
  const length = () => (Number.isFinite(sound.duration) ? sound.duration : 0);

  function note(force = false) {
    if (!open || (!force && Math.abs(sound.currentTime - noted) < NOTE)) return;
    noted = sound.currentTime;
    track().setPlace(length() && noted > length() - END ? 0 : noted);
  }
  function unload() {
    note(true);
    open = null;
    sound.pause();
    sound.removeAttribute("src");
    sound.load(); // only this lets go of what is in memory
    if (url) URL.revokeObjectURL(url);
    url = null;
  }
  /** Everything stops, and nothing is held any more. */
  function stop() {
    unload();
    list = [];
    nr = -1;
    next = null;
    if (media) { media.metadata = null; media.playbackState = "none"; }
  }

  /** What is fetched ahead, so that no gap comes between two songs. */
  function load(at, tell) {
    if (next?.at === at && next.list === list) return next.opened;
    return list[at].load(tell);
  }
  function ahead() {
    const at = nr + 1;
    if (!list[at]?.ahead || next?.at === at) return;
    const opened = list[at].load(() => {});
    next = { at, list, opened };
    // What failed is tried again when it is its turn.
    opened.catch(() => { if (next?.opened === opened) next = null; });
  }

  async function start(at, { begin = null, first = null } = {}) {
    unload();
    nr = at;
    const mine = loading = track();
    draw();
    const bar = $("#player-load"), words = $("#player-note");
    words.textContent = first ? "" : t("One moment …");
    $("#player-again").hidden = true;
    try {
      const got = first ?? await load(at, (share) => { if (track() === mine && !open) { bar.hidden = false; bar.value = share; } });
      if (track() !== mine || !core.shows("player")) return;
      open = got;
      url = URL.createObjectURL(got.blob);
      sound.src = url;
      sound.playbackRate = sound.defaultPlaybackRate = rate();
      const from = begin ?? mine.place();
      noted = from;
      if (from) sound.currentTime = from;
      words.textContent = got.stays === false && mine.keeps ? t("This phone has no room left to keep it.") : "";
      draw();
      if (media) {
        media.metadata = new MediaMetadata({ title: mine.title, artist: got.author ?? "", album: mine.from ?? "" });
      }
      // Without a tap just before, a browser may refuse; then the button does it.
      await sound.play().catch(() => {});
    } catch (e) {
      if (track() !== mine) return;
      words.textContent = L.plain(e) ?? "";
      $("#player-again").hidden = false;
    } finally {
      if (loading === mine) loading = null;
      if (track() === mine) bar.hidden = true;
    }
  }

  // ------------------------------------------------------------ what is drawn

  function draw() {
    const now = track();
    $("#player-title").textContent = now.title;
    $("#player-title").lang = now.lang ?? "";
    $("#player-part").textContent = [now.from, open?.author].filter(Boolean).join(" · ");
    $("#player-box").hidden = !open;
    $("#player-rate").value = String(rate());
    const chapters = open?.chapters ?? [];
    $("#player-chapters-box").hidden = chapters.length < 2;
    $("#player-chapters").replaceChildren(...(chapters.length < 2 ? [] : chapters.map((c, i) => {
      const name = L.el("span", "words", c.title || t("Chapter {n}", { n: i + 1 }));
      if (c.title) name.lang = now.lang ?? "";
      return core.ui.row(() => { sound.currentTime = c.at / 1000; sound.play().catch(() => {}); }, name, L.el("span", "c", clock(c.at / 1000)));
    })));
    const then = list[nr + 1];
    $("#player-next").hidden = !then;
    $("#player-next").textContent = then ? t("Next: {title}", { title: then.title }) : "";
    drawn(now, open);
    drawKey();
    drawTime();
  }
  function drawKey() {
    const on = !sound.paused;
    $("#player-go").textContent = on ? t("Pause") : t("Play");
    if (media) media.playbackState = on ? "playing" : "paused";
  }
  let chapter = -1;
  function drawTime() {
    const at = sound.currentTime, all = length(), bar = $("#player-at");
    if (!dragging) {
      bar.max = String(Math.max(1, Math.floor(all)));
      bar.value = String(Math.floor(at));
      bar.setAttribute("aria-valuetext", t("{at} of {all}", { at: clock(at), all: clock(all) }));
      $("#player-now").textContent = clock(at);
    }
    $("#player-all").textContent = clock(all);
    const here = (open?.chapters ?? []).findLastIndex((c) => c.at / 1000 <= at + 0.2);
    if (here !== chapter) {
      chapter = here;
      [...$("#player-chapters").children].forEach((li, i) => {
        if (i === here) li.firstElementChild.setAttribute("aria-current", "true"); else li.firstElementChild.removeAttribute("aria-current");
      });
    }
  }

  // ------------------------------------------------------------ what is pressed

  const toggle = () => { if (!open) return; if (sound.paused) sound.play().catch(() => {}); else sound.pause(); };
  const jump = (by) => { if (open) { sound.currentTime = Math.min(Math.max(0, sound.currentTime + by), length() || Infinity); drawTime(); note(true); } };
  const onward = () => { if (list[nr + 1]) start(nr + 1, { begin: 0 }); };
  $("#player-go").addEventListener("click", toggle);
  $("#player-back").addEventListener("click", () => jump(-15));
  $("#player-on").addEventListener("click", () => jump(30));
  $("#player-next").addEventListener("click", onward);
  $("#player-again").addEventListener("click", () => { if (track() && loading !== track()) start(nr); });
  $("#player-at").addEventListener("input", (e) => {
    dragging = true;
    $("#player-now").textContent = clock(Number(e.target.value));
    e.target.setAttribute("aria-valuetext", t("{at} of {all}", { at: clock(Number(e.target.value)), all: clock(length()) }));
  });
  $("#player-at").addEventListener("change", (e) => { dragging = false; sound.currentTime = Number(e.target.value); note(true); drawTime(); });
  L.options($("#player-rate"), RATES.map((r) => [r, `${String(r).replace(".", W.decimal)} ×`]), rate());
  $("#player-rate").addEventListener("change", (e) => { store.set("rate", e.target.value); sound.playbackRate = sound.defaultPlaybackRate = rate(); });

  for (const name of ["play", "pause"]) sound.addEventListener(name, () => { drawKey(); if (name === "pause") note(true); });
  for (const name of ["loadedmetadata", "seeked", "durationchange"]) sound.addEventListener(name, () => { chapter = -1; drawTime(); });
  sound.addEventListener("timeupdate", () => {
    if (!open) return;
    drawTime();
    note();
    if (sound.currentTime > AHEAD) ahead();
  });
  sound.addEventListener("ended", () => { track()?.setPlace(0); noted = 0; if (list[nr + 1]) onward(); else drawKey(); });
  sound.addEventListener("error", () => { if (open) $("#player-note").textContent = t("This phone cannot play this sound. Save a copy, and open it with another app."); });
  const keys = { play: () => { if (open) sound.play().catch(() => {}); }, pause: () => sound.pause(), seekbackward: () => jump(-15), seekforward: () => jump(30), nexttrack: onward, previoustrack: () => jump(-Infinity) };
  for (const [name, does] of Object.entries(keys)) try { media?.setActionHandler(name, does); } catch { /* an older browser */ }
  addEventListener("pagehide", () => note(true));
  addEventListener("hashchange", () => { if (location.hash !== "#player" && nr >= 0) stop(); });

  return {
    stop,
    play(all, at, first = null, replace = false) {
      stop();
      list = all;
      nr = at;
      next = first ? { at, list, opened: Promise.resolve(first) } : null;
      go("player", replace);
      // Already there: the hash does not change, so nothing paints.
      if (core.shows("player")) this.render();
    },
    now: track,
    render() { if (nr < 0) return go("library", true); if (!open && loading !== track()) return start(nr); return draw(); },
  };
}
