// SPDX-License-Identifier: AGPL-3.0-only
// How the core puts features together (ADR 0034 point 5) – without a
// screen, so tests run it as the app does. A feature is a folder
// features/<id>/ whose index.js exports:
//   manifest  – what it is and what it needs (checked here):
//     id        its folder's name; the prefix of its storage and its events
//     title     a name for people
//     room      the room its screens are in (rooms.js, ADR 0180)
//     screens   its screens: "name", or { id, account, room, front, alone } where
//               account is "need" (default: only with an account; others
//               are told what opens it), "none" (only before one, like the
//               first-minute screens) or "any" (everybody may look: what is
//               public);
//               room only if it is another one than the feature's; front:
//               this is the room's front screen, where the bar leads;
//               alone: the bar steps aside, a slip of the thumb must not
//               end what runs there (a call, a check, the camera)
//     start     a screen of its own shown once, right after a new account
//     visit     a screen of its own shown once, before somebody without an
//               account looks around for the first time
//     entries   rows on the front screens of the rooms: { room, label, go,
//               lock? } (a room that is not there: the row stands in You)
//     steps     { step: screen }: where a step that opens something is done
//               (lock.js: "email", "id")
//     parts     the slots of core screens it fills (SLOTS)
//     rules     the namespaces of rules/alpha.toml whose values it follows
//     uses      the core services it gets (SERVICES; "ui" = every "ui.*")
//     events    { on: [...], emit: [...] }: what it hears and sends (bus.js)
//     styles    its own style sheets, next to index.js
//   html      its screens (<section class="screen" data-screen="…">)
//   parts     { slot: html } for the slots named in the manifest
//   install(core) – called once its html is in place; answers { render:
//               { screen: fn }, entries?, steps?, filled? }: an
//               entry may carry visible() – the core shows it only then;
//               steps { id: () => whether this person has done it }; filled
//               { room: () => whether there is something in it }.
// The core loads the features named in features/list.js, in that order.
// A feature that does not pass is left out and the rest still load.

import { ID } from "./store.js";
import { CORE_EVENTS, EVENT } from "./bus.js";
import { STAY, isRoom } from "./rooms.js";
import { STEPS } from "./lock.js";
import { RULES } from "./rules.js";

/** The core's own screens. */
export const CORE_SCREENS = Object.freeze([
  { id: "welcome", account: "none", room: null },
  { id: "name", account: "none", room: null },
  { id: "home", account: "any", room: "money", front: true },
  { id: "you", account: "any", room: "you", front: true },
  { id: "settings", account: "any", room: "you" },
  { id: "door", account: "any", room: "you" },
  { id: "news", account: "need", room: STAY },
  { id: "locked", account: "any", room: STAY },
  { id: "scan", account: "need", room: STAY, alone: true },
]);

/** Places on core screens that features fill (data-slot in index.html), in screen order. */
export const SLOTS = Object.freeze([
  "welcome.join", "welcome.end",
  "home.top", "home.bottom",
  "you.top",
  "settings.cards", "settings.about", "settings.more", "settings.end",
]);

/** The core's services, by name; "device.*" are the exports of core/device.js plus "device.ready". */
export const SERVICES = Object.freeze([
  "go", "toast", "need", "scan", "store", "bus", "news", "shows",
  "task.run", "task.stop", "task.running",
  "account.name", "account.exists", "account.create", "account.reset",
  "ui.plain", "ui.button", "ui.row", "ui.para", "ui.drawQr", "ui.lock",
  "words",
  "content.book", "content.page", "content.render", "content.offerPeers",
  "device.ready",
  "door.tour",
]);

const ACCOUNT = ["need", "none", "any"];

/** A feature's screens as { id, account, room, front }. */
export function screensOf(m) {
  return (m.screens ?? []).map((s) => ({ account: "need", room: m.room ?? null, front: false, ...(typeof s === "string" ? { id: s } : s) }));
}

/** Throws with a plain reason if the manifest is not one the core can load as `id`. */
export function checkManifest(m, id) {
  const no = (why) => { throw new Error(`${id}: ${why}`); };
  if (!m || typeof m !== "object") no("no manifest");
  if (!ID.test(id) || m.id !== id) no(`manifest id "${m.id}" is not the folder's name`);
  if (typeof m.title !== "string" || !m.title) no("no title");
  const own = screensOf(m);
  for (const s of own) {
    if (!ID.test(s.id)) no(`screen "${s.id}" is not a name`);
    if (!ACCOUNT.includes(s.account)) no(`screen "${s.id}": account must be one of ${ACCOUNT.join(", ")}`);
    if (!isRoom(s.room)) no(`screen "${s.id}": no room "${s.room}"`);
    if (s.room === null && s.account === "need" && s.id !== m.start) no(`screen "${s.id}" is in no room`);
    if (s.front && !RULES.rooms.includes(s.room)) no(`screen "${s.id}" is the front of no room`);
    if (s.front && s.account !== "any") no(`screen "${s.id}" is the front of a room, but not for everybody`);
  }
  const mine = new Set(own.map((s) => s.id));
  if (mine.size !== own.length) no("a screen is named twice");
  if (m.start !== undefined && !mine.has(m.start)) no(`start "${m.start}" is not its own screen`);
  if (m.visit !== undefined && !own.some((s) => s.id === m.visit && s.account === "none")) no(`visit "${m.visit}" is not its own screen for people without an account`);
  for (const e of m.entries ?? []) {
    if (!RULES.rooms.includes(e.room)) no(`entry "${e.label}": no room "${e.room}"`);
    if (!mine.has(e.go)) no(`entry "${e.label}" leads to "${e.go}", not its own screen`);
    if (e.lock !== undefined && !(e.lock in RULES.unlock)) no(`entry "${e.label}": no lock "${e.lock}"`);
  }
  for (const [step, screen] of Object.entries(m.steps ?? {})) {
    if (!STEPS.includes(step)) no(`no step "${step}"`);
    if (!mine.has(screen)) no(`step "${step}" is done on "${screen}", not its own screen`);
  }
  for (const p of m.parts ?? []) if (!SLOTS.includes(p)) no(`no slot "${p}"`);
  for (const r of m.rules ?? []) if (!/^[a-z][a-z0-9_]*$/.test(r)) no(`rule namespace "${r}" is not a name`);
  for (const u of m.uses ?? []) {
    const known = SERVICES.includes(u) || u.startsWith("device.") || SERVICES.some((s) => s.startsWith(`${u}.`));
    if (!known) no(`no core service "${u}"`);
  }
  for (const [way, names] of Object.entries(m.events ?? {})) {
    if (way !== "on" && way !== "emit") no(`events.${way}: only "on" and "emit"`);
    for (const n of names) {
      if (!EVENT.test(n)) no(`event "${n}" is not "<owner>.<what>"`);
      if (n.startsWith("core.") && (way === "emit" || !CORE_EVENTS.includes(n))) no(`event "${n}" is not one the core sends`);
    }
  }
  if (m.uses?.includes("bus") !== !!(m.events?.on?.length || m.events?.emit?.length)) no('"bus" in uses goes with declared events');
}

/**
 * Puts the features of `list` together. `modules` maps an id to its loaded
 * index.js (missing = it did not load). Answers the features that pass, in
 * list order, the screens with their owners, the first start screen, and
 * those left out with the reason.
 */
export function assemble(list, modules) {
  const screens = new Map(CORE_SCREENS.map((s) => [s.id, { front: false, ...s, owner: "core" }]));
  const features = [];
  const skipped = [];
  const seen = new Set();
  for (const id of list) {
    try {
      if (seen.has(id)) throw new Error(`${id}: listed twice`);
      seen.add(id);
      const mod = modules[id];
      if (!mod) throw new Error(`${id}: did not load`);
      const m = mod.manifest;
      checkManifest(m, id);
      if (typeof mod.install !== "function") throw new Error(`${id}: no install()`);
      const own = screensOf(m);
      const taken = own.find((s) => screens.has(s.id));
      if (taken) throw new Error(`${id}: screen "${taken.id}" belongs to ${screens.get(taken.id).owner}`);
      const front = own.find((s) => s.front && [...screens.values()].some((o) => o.front && o.room === s.room));
      if (front) throw new Error(`${id}: the room "${front.room}" has its front screen`);
      const html = mod.html ?? "";
      for (const s of own) if (!html.includes(`data-screen="${s.id}"`)) throw new Error(`${id}: no html for screen "${s.id}"`);
      for (const p of m.parts ?? []) if (typeof mod.parts?.[p] !== "string") throw new Error(`${id}: no html for slot "${p}"`);
      for (const p of Object.keys(mod.parts ?? {})) if (!(m.parts ?? []).includes(p)) throw new Error(`${id}: slot "${p}" not in its manifest`);
      for (const s of own) screens.set(s.id, { ...s, owner: id });
      features.push({ id, manifest: m, module: mod });
    } catch (e) {
      skipped.push({ id, why: e.message });
    }
  }
  const start = features.find((f) => f.manifest.start)?.manifest.start ?? null;
  return { features, screens, start, skipped };
}

/**
 * The core as one feature sees it: only the services its manifest names.
 * `services` maps every service name to its value ("device.read" → fn).
 */
export function scope(m, services) {
  const out = {};
  const put = (name) => {
    const path = name.split(".");
    let at = out;
    for (const p of path.slice(0, -1)) at = at[p] ??= {};
    at[path.at(-1)] = services[name];
  };
  for (const u of m.uses ?? []) {
    if (u in services) { put(u); continue; }
    const group = Object.keys(services).filter((s) => s.startsWith(`${u}.`));
    if (!group.length) throw new Error(`${m.id}: no core service "${u}"`);
    group.forEach(put);
  }
  for (const v of Object.values(out)) if (v && typeof v === "object" && !Object.isFrozen(v)) Object.freeze(v);
  return Object.freeze(out);
}
