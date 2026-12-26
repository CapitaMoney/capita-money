// SPDX-License-Identifier: AGPL-3.0-only
// The core of the app (ADR 0034 point 5): the shell and its screens
// (welcome, name, home, news, you, settings, door, locked, scan), the rooms
// for everybody who looks around, with an account or without (ADR 0181),
// and their bar (rooms.js), the one card and the news (notes.js), the lock
// (lock.js), the doors (doors.js), navigation, the account's name,
// storage, the event bus, words and the language (words.js, lang.js), texts as signed Markdown (content.js,
// md.js) and the device on the chain (device.js).
// Everything else is a feature (features/list.js) that gets the core's
// services through install() and nothing more (loader.js).
// Battery: no timers, no polling here.
import * as D from "./device.js";
import { raw, scoped, migrate } from "./store.js";
import { bus as makeBus, scopedBus } from "./bus.js";
import { CORE_SCREENS, assemble, scope, screensOf } from "./loader.js";
import { plain, button, row, para, drawQr } from "./ui.js";
import { scan as readQr } from "./scan.js";
import { theme, labelSizes } from "./theme.js";
import { ROOMS, WORDS, fill, t } from "./words.js";
import { RULES } from "./rules.js";
import { PICTURES, firstScreen, roomForRow, roomOf, roomsOf } from "./rooms.js";
import { notes } from "./notes.js";
import { SAYS, missing } from "./lock.js";
import { openDoors, theDoor } from "./doors.js";
import { language, translate } from "./lang.js";
import { shelf, RULES as TEXT_RULES } from "./content.js";
import { render as renderMd } from "./md.js";
import { FEATURES } from "../features/list.js";

const $ = (sel) => document.querySelector(sel);
const warn = (what) => (e) => console.warn(what, e);

migrate(raw);
D.load();
const events = makeBus();
const coreStore = scoped("core");
// Texts as signed Markdown (content.js): packages kept as "core.content.<book>.<lang>".
// A feature that is on the network of devices may offer to ask peers there.
let textPeers = null;
const books = shelf({ store: coreStore, peers: () => textPeers });

// ------------------------------------------------------------ the account
// Only its name is the core's; what it holds is the features' business.
const MAX_NAME = 40;
const cleanName = (name) => String(name ?? "").replace(/\s+/g, " ").trim().slice(0, MAX_NAME);
function theAccount() {
  try { const a = JSON.parse(coreStore.get("account")); return a && a.v === 1 && a.name ? a : null; } catch { return null; }
}
const account = {
  name: () => theAccount()?.name ?? null,
  exists: () => !!theAccount(),
  /** A new account on this device; features hear core.account.created. */
  create(name) {
    const clean = cleanName(name);
    if (!clean) throw new Error("name");
    coreStore.set("account", JSON.stringify({ v: 1, name: clean }));
    return events.emit("core.account.created", { name: clean });
  },
  rename(name) {
    const clean = cleanName(name);
    if (!clean) return null;
    coreStore.set("account", JSON.stringify({ ...theAccount(), name: clean }));
    events.emit("core.account.renamed", { name: clean }).catch(warn("rename"));
    return clean;
  },
  /** Forgets the account on this device (the demo's "Start again"); features hear core.account.gone. */
  reset() {
    coreStore.del("account");
    coreStore.del("visit");
    wanted = null;
    news.clear();
    events.emit("core.account.gone").catch(warn("account gone"));
  },
};

// ------------------------------------------------------------ navigation
// Hash routes, so the phone's back button works.
const render = {};
const screens = new Map(CORE_SCREENS.map((s) => [s.id, s]));
let startScreen = null, visitScreen = null; // shown once: after a new account, before the first look around
let door = null; // how this person came in (doors.js)
let rooms = []; // the places of the bar: { id, front }
let room = null; // the one the person is in; null = before the rooms
let on = null, beside = null; // the open screen, and on a wide one the list next to it
/** Room for the list beside the open item: a wide window, and letters not so large that the two take each other's place (52 rem: the bar, the list, the item). */
const roomy = () => innerWidth >= RULES.wideFrom && innerWidth >= 52 * parseFloat(getComputedStyle(document.documentElement).fontSize);
let wide = false;

/** Marks what is open and what stands beside it; answers the front screen that came into sight. */
function place(name) {
  const front = rooms.find((r) => r.id === room)?.front ?? null;
  const was = [on, beside];
  on = name;
  beside = wide && front !== null && front !== name && !screens.get(name)?.alone ? front : null;
  for (const el of document.querySelectorAll(".screen")) {
    el.classList.toggle("on", el.dataset.screen === on);
    el.classList.toggle("beside", el.dataset.screen === beside);
  }
  return beside && !was.includes(beside) ? beside : null;
}
/** "on" when `name` is the open screen, "beside" when it stands next to it, else "". */
const shows = (name) => (name === on ? "on" : name === beside ? "beside" : "");
/** The window or the letters (A− A+, on <html>) changed their size. */
function measure() {
  if (wide === (wide = roomy()) || !on) return;
  const came = place(on);
  if (came) paint(came);
}
window.addEventListener("resize", measure);
new MutationObserver(measure).observe(document.documentElement, { attributes: true, attributeFilter: ["style"] });

/** Runs what paints screen `name`, and the rows of its room when it is a front screen. */
function paint(name) {
  render[name]?.();
  if (screens.get(name)?.front) paintRows(screens.get(name).room);
}
function show(name) {
  // A screen reader hears the new screen's heading, not every word on it;
  // what changes there afterwards it hears as before.
  const main = $("main");
  main.setAttribute("aria-live", "off");
  room = roomOf(screens, name, room);
  // Until there is an account everything is grey; the colour comes with it (owner O144).
  document.documentElement.classList.toggle("visitor", RULES.visitorGrey && !account.exists());
  const came = place(name);
  paintBar();
  if (came) paint(came);
  paint(name);
  paintLocks();
  window.scrollTo(0, 0);
  // The keyboard goes on from the top of the new screen.
  const heading = $(".screen.on :is(h1,h2)");
  if (heading) {
    heading.tabIndex = -1;
    if (shown) heading.focus({ preventScroll: true });
    const words = heading.textContent.trim();
    document.title = !words || words === WORDS.app ? WORDS.app : `${words} – ${WORDS.app}`;
  }
  if (!shown) window.dispatchEvent(new Event("capita-open")); // opening.js steps aside
  shown = true;
  setTimeout(() => main.setAttribute("aria-live", "polite"), 1000);
  const first = document.querySelector(`.screen.on input`);
  if (first && name === "name") setTimeout(() => first.focus(), 250);
}
let shown = false;
/** Steps on the way to something: Back never leads into them again. */
const passing = (name) => name === "locked" || (name !== "welcome" && screens.get(name)?.room === null);
/** Opens a screen, or one of the ways `target` knows. */
function go(way, replace = false) {
  const name = target(way);
  if (replace || passing(on)) location.replace(`#${name}`); else location.hash = name;
}
const memberScreen = () => rooms.find((r) => r.id === RULES.startMember)?.front ?? "home";
function route() {
  const has = account.exists();
  const want = location.hash.slice(1) || (has ? memberScreen() : coreStore.get("visit") ? target("first") : "welcome");
  if (task.screen && task.screen !== want) { task.leave?.(); stopTask(); }
  if (!screens.has(want)) return go(has ? memberScreen() : "welcome", true);
  const need = screens.get(want).account;
  // What needs an account says so, and leads there and back (lock.js).
  if (!has && need === "need") { wanted = { what: null, screen: want }; return go("locked", true); }
  if (has && need === "none") return go(memberScreen(), true);
  show(want);
  if (has && (want === "home" || want === "news" || !looked)) look();
}
window.addEventListener("hashchange", route);
document.addEventListener("click", (e) => {
  const to = e.target.closest("[data-go],[data-back]");
  if (!to) return;
  if (to.hasAttribute("data-back")) return history.length > 1 ? history.back() : go(rooms.find((r) => r.id === room)?.front ?? "home");
  if (to.closest(".raeume")) wanted = null; // on the way to something else
  go(to.dataset.go);
});
/**
 * The ways a button names besides screens: "look" = look around, by the
 * screen shown once before it; "first" = where a new person lands; "join" =
 * to an account, and back here; "onward" = back to what was locked, else
 * Money (or where a new person lands).
 */
function target(name) {
  switch (name) {
    case "look": return (!coreStore.get("visit") && visitScreen) || target("first");
    case "first":
      if (!account.exists()) coreStore.set("visit", "1");
      return firstScreen(screens, rooms, door, filled);
    case "join":
      if (on !== "locked") wanted = { what: null, screen: on }; // there it is known already
      return joinScreen();
    case "onward": {
      const back = wanted && !locked(wanted.what) ? wanted.screen : memberScreen();
      wanted = null;
      return back;
    }
    default: return name;
  }
}

// ------------------------------------------------------------ the bar with the rooms (rooms.js)
const SVG = "http://www.w3.org/2000/svg";
function picture(name) {
  const svg = document.createElementNS(SVG, "svg"), path = document.createElementNS(SVG, "path");
  svg.setAttribute("viewBox", "0 0 24 24");
  svg.setAttribute("aria-hidden", "true");
  svg.setAttribute("class", "bild");
  path.setAttribute("d", PICTURES[name]);
  svg.append(path);
  return svg;
}
const rows = []; // { room, label, go, lock?, visible? } of all features, in the order of the list
const states = { steps: {}, filled: {} }; // what features answer (loader.js)
const filled = (id) => states.filled[id]?.() ?? true;
function buildBar() {
  rooms = roomsOf(screens, door?.hidden);
  $("#places").replaceChildren(...rooms.map(({ id, front }) => {
    const b = Object.assign(document.createElement("button"), { type: "button" });
    b.dataset.go = front;
    b.dataset.room = id;
    b.append(picture(id), Object.assign(document.createElement("span"), { textContent: t(ROOMS[id]) }));
    return b;
  }));
  if (!$("#bar-news svg")) $("#bar-news").prepend(picture("news"));
}
function paintBar() {
  const there = room !== null && !screens.get(on)?.alone;
  $("#rooms").hidden = !there;
  document.body.classList.toggle("in-rooms", there);
  // One calm line for who has no account (M21).
  $("#join-line").hidden = account.exists();
  $("#join-line").textContent = onlyName() ? t("With an account of your own you can take part.") : t("With your e-mail you can take part.");
  for (const b of $("#places").children) {
    if (b.dataset.room === room) b.setAttribute("aria-current", "page"); else b.removeAttribute("aria-current");
  }
  // The fixed bar: back where the screen has a way back, the news everywhere else.
  $("#bar-back").hidden = !$(".screen.on > .back");
  $("#bar-news").hidden = !there || !account.exists();
  paintBell();
}
/** The rows of a room on its front screen: what features offer there. */
function paintRows(id) {
  const box = $(`[data-rows="${id}"]`);
  if (!box) return;
  const mine = rows.filter((e) => roomForRow(rooms, e.room) === id && (!e.visible || e.visible()));
  box.replaceChildren(...mine.map((e) => {
    const li = row(() => {}, t(e.label)), b = li.firstElementChild;
    b.dataset.go = e.go;
    if (e.lock) b.dataset.lock = e.lock;
    return li;
  }));
  box.hidden = !mine.length;
}

// ------------------------------------------------------------ one lock for everything (lock.js)
let wanted = null; // { what, screen }: what the person wanted when it was locked
const stepScreens = { email: "name" }; // step → the screen where it is done; features add theirs
/** Whether nothing is asked for but a name: the address is confirmed, or nobody here asks for one. */
const onlyName = () => states.steps.email?.() ?? true;
/** The e-mail step ends with an account; who has shown an ID needs no address any more. */
const reached = (step) => (step === "email" ? account.exists() && (onlyName() || !!states.steps.id?.()) : !!states.steps[step]?.());
/** The step missing for `what`; null = for an account, whatever it is wanted for. */
const locked = (what) => (what ? missing(what, { reached }) : account.exists() ? null : "email");
/** Where the e-mail step goes on. */
const joinScreen = () => (!account.exists() && onlyName() ? "name" : stepScreens.email);
function paintLocks() {
  for (const el of document.querySelectorAll("[data-lock]")) lockOn(el, el.dataset.lock);
  // A way to what needs an account: route() says why it does not open.
  for (const el of document.querySelectorAll(".screen [data-go]:not([data-lock])")) grey(el, !account.exists() && screens.get(el.dataset.go)?.account === "need");
}
/** Puts lock `what` on a button whose meaning changes, or takes it off with null. */
function lockOn(el, what) {
  if (what) el.dataset.lock = what; else delete el.dataset.lock;
  grey(el, !!what && !!locked(what));
}
function grey(el, shut) {
  if (el.classList.contains("locked") === shut) return;
  el.classList.toggle("locked", shut);
  if (shut) el.setAttribute("aria-describedby", "locked-word"); else el.removeAttribute("aria-describedby");
}
// Before anything else hears the tap: what is locked does nothing but say why.
document.addEventListener("click", (e) => {
  const el = e.target.closest?.("[data-lock]");
  if (!el || !locked(el.dataset.lock)) return;
  e.preventDefault();
  e.stopImmediatePropagation();
  wanted = { what: el.dataset.lock, screen: el.closest(".screen")?.dataset.screen ?? on };
  go("locked");
}, true);
render.locked = () => {
  if (!wanted) return go("home", true);
  const step = locked(wanted.what);
  if (!step) return go(target("onward"), true);
  const [title, text, button] = SAYS[step === "email" && !account.exists() && onlyName() ? "account" : step];
  $("#locked-title").textContent = t(title);
  $("#locked-text").textContent = t(text);
  const way = step === "email" ? joinScreen() : stepScreens[step];
  $("#locked-go").hidden = !button || !way;
  $("#locked-go").textContent = button ? t(button) : "";
  $("#locked-go").dataset.go = way ?? "home";
};

// ------------------------------------------------------------ the one card and the news (notes.js)
const news = notes({ store: coreStore, changed: () => { if (shown) paintNews(); } });
/** Features look what is new: when the app opens or comes back, on Money and on News. */
let looked = 0;
function look() {
  looked = Date.now();
  events.emit("core.look").catch(warn("look")).then(paintNews);
}
document.addEventListener("visibilitychange", () => {
  if (document.visibilityState === "visible" && shown && account.exists() && Date.now() - looked > 60000) look();
});
function paintBell() {
  const n = account.exists() ? news.fresh() : 0;
  $("#news-count").hidden = !n;
  $("#news-count").textContent = n > 9 ? "9+" : String(n);
  $("#bar-news").setAttribute("aria-label", n ? t("News: {n} new", { n }) : t("News"));
}
function paintNews() {
  const card = $("#card"), top = news.card();
  if (shows("home")) {
    card.hidden = !top;
    if (top) drawNote(card, top); else card.replaceChildren();
    if (top && document.visibilityState === "visible") news.see([top.key]);
  }
  if (shows("news")) {
    const list = news.list();
    $("#news-none").hidden = list.length > 0;
    $("#news-list").replaceChildren(...list.map((n) => drawNote(Object.assign(document.createElement("li"), { className: "card note" }), n)));
    if (document.visibilityState === "visible") news.see(list.map((n) => n.key));
  }
  paintBell();
  paintLocks();
}
const running = new Set(); // buttons of notes at work: "<key> <n>"
/** Built from text nodes: nothing of a person's data is ever read as markup. */
function drawNote(el, n) {
  el.dataset.note = n.key;
  const title = para(n.title, "title");
  el.replaceChildren(title, ...[n.text, ...(n.more ?? [])].filter(Boolean).map((x, i) => para(x, i ? "fine" : "")));
  if (!n.do?.length) return el;
  const box = Object.assign(document.createElement("div"), { className: "row" });
  n.do.forEach((d, i) => {
    const id = `${n.key} ${i}`;
    const b = button(d.label, !i && !d.plain, async () => {
      if (d.go) return;
      // What the note does now, not when it was drawn.
      const now = news.list().find((x) => x.key === n.key)?.do?.[i];
      if (!now?.run || running.has(id)) return;
      running.add(id);
      b.disabled = true;
      try { await now.run(); } catch (e) { const why = plain(e); if (why) toast(why); } finally { running.delete(id); paintNews(); }
    });
    if (d.go) b.dataset.go = d.go;
    b.disabled = running.has(id);
    box.append(b);
  });
  el.append(box);
  return el;
}

// One task at a time runs behind a screen (a check, a wait, the camera);
// leaving that screen stops it, and calls its `leave` first.
const task = { ctl: null, screen: null, leave: null };
function stopTask() { task.ctl?.abort(); task.ctl = null; task.screen = null; task.leave = null; }
function runTask(screen, leave = null) {
  stopTask();
  task.ctl = new AbortController();
  task.screen = screen;
  task.leave = leave;
  return task.ctl.signal;
}

// Screens that act on the chain need the test network and this device's key.
const needNet = (fn) => (...args) => {
  if (D.on() && D.hasKey()) return fn(...args);
  toast(D.on() ? t("Open your account first.") : t("Connect to the test network first."));
  go(D.on() ? "home" : "network", true);
};

// ------------------------------------------------------------ toast
let toastTimer = 0;
function toast(text) {
  const t = $("#toast");
  t.textContent = text;
  t.hidden = false;
  clearTimeout(toastTimer);
  toastTimer = setTimeout(() => { t.hidden = true; }, 3200);
}

// ------------------------------------------------------------ first minute
$("#name-form").addEventListener("submit", (e) => {
  e.preventDefault();
  const name = cleanName($("#name-input").value);
  if (!name) return $("#name-input").focus();
  account.create(name).catch(warn("new account"));
  coreStore.del("visit");
  go(startScreen ?? "onward", true);
  // On a test network the device makes its key now and opens the account.
  if (D.on() && !D.hasKey()) {
    D.makeKey(name).then(() => D.ensureOpen()).then(() => events.emit("core.key.ready"))
      .catch(() => toast(t("Not connected yet – {app} tries again when you verify.")));
  }
});

// ------------------------------------------------------------ core screens
// Features paint their parts of these when they hear core.screen.<name>.
const screenEvent = (name) => events.emit(`core.screen.${name}`).catch(warn(name));
render.welcome = () => {
  // The door the person came through: its sentence, its picture.
  if (door) $("#welcome-lead").textContent = t(door.sentence);
  if (door?.picture) $("#welcome-mark").replaceChildren(picture(door.picture));
  screenEvent("welcome");
};
render.name = () => { if (!onlyName()) go(joinScreen(), true); };
render.home = () => { screenEvent("home"); paintNews(); };
render.news = () => paintNews();
render.you = () => { $("#you-name").textContent = account.name() ?? t(ROOMS.you); screenEvent("you"); };
render.settings = () => {
  $("#rename-card").hidden = !account.exists();
  $("#rename").value = account.name() ?? "";
  screenEvent("settings");
};
rows.push({ room: "you", label: "Settings", go: "settings" }, { room: "you", label: "Other ways in", go: "door" });
render.door = async () => {
  const doors = await openDoors();
  $("#door-list").replaceChildren(...doors.map((d) => {
    const words = Object.assign(document.createElement("span"), { textContent: t(d.name) });
    words.append(Object.assign(document.createElement("span"), { className: "when", textContent: t(d.sentence) }));
    const li = row(() => {
      coreStore.set("door", d.id);
      door = d;
      buildBar();
      go(target("first"));
    }, words);
    if (d.id === door?.id) li.firstElementChild.setAttribute("aria-current", "true");
    return li;
  }));
};
$("#rename").addEventListener("change", (e) => {
  const n = account.rename(e.target.value);
  if (n) toast(t("Name changed")); else e.target.value = account.name() ?? "";
});

// ------------------------------------------------------------ scanning a code
let scanned = null; // what to do with an accepted code
let scanBack = "helper"; // where a code that does not fit leads back to
async function scanner() {
  const signal = runTask("scan");
  try {
    const text = await readQr($("#scan-video"), (t) => !!D.readCode(t), signal);
    const code = D.readCode(text);
    if (!code.sameService) { toast(t("This code belongs to another test network.")); return go(scanBack, true); }
    scanned?.(code);
  } catch (e) {
    const why = plain(e);
    if (why && !signal.aborted) $("#scan-sub").textContent = e?.name === "NotAllowedError" ? t("The camera is needed to read the code.") : why;
  }
}
/** Opens the camera for a Capita code; `then(code)` gets what D.readCode read. */
function startScan(title, sub, then, back = "helper") {
  $("#scan-title").textContent = title;
  $("#scan-sub").textContent = sub;
  scanned = then;
  scanBack = back;
  go("scan");
}
render.scan = needNet(scanner);

// ------------------------------------------------------------ features
function services(id, m, offs) {
  const b = scopedBus(events, id, m.events);
  const all = {
    go, toast, need: needNet, scan: startScan, shows,
    /** `news(name, note)`: hands in a piece of news, or takes it back with null (notes.js). */
    news: (name, note) => news.set(`${id}.${name}`, note),
    store: scoped(id),
    bus: Object.freeze({ on: (name, fn) => { const off = b.on(name, fn); offs.push(off); return off; }, emit: b.emit }),
    "task.run": runTask, "task.stop": stopTask, "task.running": () => task.screen,
    /** The screens the door of this person puts first on the tour (doors/<id>.json). */
    "door.tour": () => door?.tour ?? [],
    "account.name": account.name, "account.exists": account.exists, "account.create": account.create, "account.reset": account.reset,
    "ui.plain": plain, "ui.button": button, "ui.row": row, "ui.para": para, "ui.drawQr": drawQr, "ui.lock": lockOn,
    words: WORDS,
    "content.book": books.book, "content.page": books.page,
    "content.render": (el, md, onPage) => renderMd(el, fill(md), onPage),
    /** `make(rules)` → what the shelf asks when the web's mirrors do not answer (content.js, `peers`). */
    "content.offerPeers": (make) => { textPeers = make(TEXT_RULES); },
    // A key alone is none yet: linking to an account may have been broken off.
    "device.ready": () => D.on() && D.hasKey() && account.exists(),
  };
  for (const [k, v] of Object.entries(D)) all[`device.${k}`] = v;
  // features drop what belonged to the account before it is gone
  all["device.forget"] = async () => { await events.emit("core.network.left").catch(warn("leave")); await D.forget(); news.clear(); };
  return all;
}
function insert(html, into) {
  const box = document.createElement("template");
  box.innerHTML = html;
  translate(box.content); // the app's language, and {app}, {units}: the names (lang.js, words.js)
  const nodes = [...box.content.childNodes];
  into.append(...nodes);
  return nodes;
}
async function loadFeatures() {
  const modules = {};
  // Side by side: one after the other, a slow network makes each wait for the one before.
  await Promise.all(FEATURES.map(async (id) => {
    try { modules[id] = await import(`../features/${id}/index.js`); } catch (e) { console.warn(`feature ${id} not loaded`, e); }
  }));
  const put = assemble(FEATURES, modules);
  for (const s of put.skipped) console.warn(`feature ${s.id} not loaded: ${s.why}`);
  for (const { id, manifest: m, module: mod } of put.features) {
    const added = [];
    const offs = []; // what it hears, stopped again if it fails to install
    try {
      for (const css of m.styles ?? []) {
        added.push(document.head.appendChild(Object.assign(document.createElement("link"), { rel: "stylesheet", href: `features/${id}/${css}` })));
      }
      added.push(...insert(mod.html ?? "", $("main")));
      for (const slot of m.parts ?? []) added.push(...insert(mod.parts[slot], $(`[data-slot="${slot}"]`)));
      const f = { ...mod.install(scope(m, services(id, m, offs))) };
      for (const s of screensOf(m)) screens.set(s.id, s);
      Object.assign(render, f.render ?? {});
      rows.splice(-2, 0, ...(f.entries ?? m.entries ?? [])); // before the core's own, which close the list
      const { email, ...others } = { ...m.steps }, { email: has, ...rest } = { ...f.steps };
      Object.assign(stepScreens, others, RULES.joinEmail && email ? { email } : {});
      f.steps = { ...rest, ...(RULES.joinEmail && has ? { email: has } : {}) };
      for (const k of Object.keys(states)) Object.assign(states[k], f[k] ?? {});
      if (m.start && !startScreen) startScreen = m.start;
      if (m.visit && RULES.ageWheel && !visitScreen) visitScreen = m.visit;
    } catch (e) {
      added.forEach((n) => n.remove());
      offs.forEach((off) => off());
      console.warn(`feature ${id} not loaded`, e);
    }
  }
}

// ------------------------------------------------------------ start
export function start() {
  theme();
  // The language first: no screen shows before the features are placed (route).
  // The standard door says what the page says already, so nobody waits for
  // it; another one is there before the first screen.
  const came = theDoor(coreStore).then((d) => { door = d; if (shown && d?.hidden.length) { buildBar(); paintBar(); } });
  const wait = [loadFeatures];
  if (coreStore.get("door") && coreStore.get("door") !== RULES.door) wait.push(() => came);
  measure();
  language().finally(() => { labelSizes(); Promise.allSettled(wait.map((f) => f())).then(() => { buildBar(); route(); }); });
  if ("serviceWorker" in navigator && location.protocol === "https:") {
    navigator.serviceWorker.register("sw.js").catch(() => {});
    // A new release took over (sw.js): in the first seconds after opening,
    // show it at once instead of the old copy; later it waits for the next
    // opening, so nobody loses what they are typing.
    const opened = Date.now(), had = !!navigator.serviceWorker.controller;
    navigator.serviceWorker.addEventListener("controllerchange", () => {
      if (had && Date.now() - opened < 10000) location.reload();
    });
  }
}
