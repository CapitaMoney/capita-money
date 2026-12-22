// SPDX-License-Identifier: AGPL-3.0-only
// The core of the app (ADR 0034 point 5): the shell and its screens
// (welcome, name, home, settings, scan), navigation, the account's name,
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
import { WORDS, fill, t } from "./words.js";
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
  /** Forgets the account on this device (the demo's "Start again"). */
  reset() { coreStore.del("account"); },
};

// ------------------------------------------------------------ navigation
// Hash routes, so the phone's back button works.
const render = {};
const access = new Map(CORE_SCREENS.map((s) => [s.id, s.account]));
let startScreen = null;
let shown = false;
function show(name) {
  // A screen reader hears the new screen's heading, not every word on it;
  // what changes there afterwards it hears as before.
  const main = $("main");
  main.setAttribute("aria-live", "off");
  document.querySelectorAll(".screen").forEach((el) => el.classList.toggle("on", el.dataset.screen === name));
  // The fixed bar: back where the screen has a way back, settings on home.
  $("#bar-back").hidden = !$(".screen.on > .back");
  $("#bar-settings").hidden = name !== "home";
  render[name]?.();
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
function go(name, replace = false) {
  if (replace) location.replace(`#${name}`); else location.hash = name;
}
function route() {
  const has = account.exists();
  const want = location.hash.slice(1) || (has ? "home" : "welcome");
  if (task.screen && task.screen !== want) { task.leave?.(); stopTask(); }
  const need = access.get(want) ?? "need";
  if (!has && need === "need") return go("welcome", true);
  if (has && need === "none") return go("home", true);
  if (!access.has(want)) return go(has ? "home" : "welcome", true);
  show(want);
}
window.addEventListener("hashchange", route);
document.addEventListener("click", (e) => {
  const t = e.target.closest("[data-go],[data-back]");
  if (!t) return;
  if (t.hasAttribute("data-back")) history.length > 1 ? history.back() : go("home");
  else go(t.dataset.go);
});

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
  go(startScreen ?? "home", true);
  // On a test network the device makes its key now and opens the account.
  if (D.on() && !D.hasKey()) {
    D.makeKey(name).then(() => D.ensureOpen()).then(() => events.emit("core.key.ready"))
      .catch(() => toast(t("Not connected yet – {app} tries again when you verify.")));
  }
});

// ------------------------------------------------------------ core screens
// Features paint their parts of these when they hear core.screen.<name>.
const entries = { home: [], settings: [] };
function paintEntries(box, list, frame = box) {
  box.replaceChildren();
  for (const e of list) {
    if (e.visible && !e.visible()) continue;
    const b = Object.assign(document.createElement("button"), { className: "btn small", textContent: t(e.label) });
    b.dataset.go = e.go;
    box.append(b);
  }
  frame.hidden = !box.children.length;
}
const screenEvent = (name) => events.emit(`core.screen.${name}`).catch(warn(name));
render.welcome = () => screenEvent("welcome");
render.home = () => {
  screenEvent("home");
  paintEntries($("#feature-entries"), entries.home);
};
render.settings = () => {
  $("#rename").value = account.name() ?? "";
  paintEntries($("#settings-entries"), entries.settings, $("#settings-net"));
  screenEvent("settings");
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
    go, toast, need: needNet, scan: startScan,
    store: scoped(id),
    bus: Object.freeze({ on: (name, fn) => { const off = b.on(name, fn); offs.push(off); return off; }, emit: b.emit }),
    "task.run": runTask, "task.stop": stopTask, "task.running": () => task.screen,
    "account.name": account.name, "account.exists": account.exists, "account.create": account.create, "account.reset": account.reset,
    "ui.plain": plain, "ui.button": button, "ui.row": row, "ui.para": para, "ui.drawQr": drawQr,
    words: WORDS,
    "content.book": books.book, "content.page": books.page,
    "content.render": (el, md, onPage) => renderMd(el, fill(md), onPage),
    /** `make(rules)` → what the shelf asks when the web's mirrors do not answer (content.js, `peers`). */
    "content.offerPeers": (make) => { textPeers = make(TEXT_RULES); },
    "device.ready": () => D.on() && D.hasKey(),
  };
  for (const [k, v] of Object.entries(D)) all[`device.${k}`] = v;
  // features drop what belonged to the account before it is gone
  all["device.forget"] = async () => { await events.emit("core.network.left").catch(warn("leave")); await D.forget(); };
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
      const f = mod.install(scope(m, services(id, m, offs))) ?? {};
      for (const s of screensOf(m)) access.set(s.id, s.account);
      Object.assign(render, f.render ?? {});
      entries.home.push(...(f.entries ?? m.entries ?? []));
      entries.settings.push(...(f.settings ?? m.settings ?? []));
      if (m.start && !startScreen) startScreen = m.start;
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
  language().finally(() => { labelSizes(); loadFeatures().finally(route); });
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
