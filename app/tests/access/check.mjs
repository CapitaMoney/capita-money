// SPDX-License-Identifier: AGPL-3.0-only
// Usable for everybody (task 2.20): opens every screen of the app in Chrome
// and looks at it as people do who read with a screen reader, use only the
// keyboard, need large letters or strong contrast, read from right to left,
// have a long name, or sit at a tablet, a computer or a slow phone
// (README.md). Ends with 1 if anything is in the way.
//   npm run access            (from app/; Chrome or Chromium must be there)
//   npm run access -- shots   also keeps a picture of every screen
import { mkdirSync, writeFileSync } from "node:fs";
import { chrome } from "./chrome.mjs";
import { BEFORE, tools, weigh } from "./look.mjs";
import { gone, slow } from "./slow.mjs";
import { rooms } from "./rooms.mjs";
import { joining } from "./joining.mjs";
import { market } from "./market.mjs";
import { library } from "./library.mjs";
import { cardsAndWords } from "./cards.mjs";
import { cases } from "./cases.mjs";
import { quick } from "./quick.mjs";
import { playNetwork, WHO } from "../phones/phone.mjs";

const PORT = Number(process.env.PORT ?? 8140);
const shots = process.argv.includes("shots");
const only = process.argv.find((a) => a.startsWith("only="))?.slice(5).split(",");
const pause = (ms) => new Promise((r) => setTimeout(r, ms));
async function until(check, what, seconds = 40) {
  for (const end = Date.now() + seconds * 1000; ;) {
    const v = await check();
    if (v) return v;
    if (Date.now() > end) throw new Error(`${what}: not within ${seconds} s`);
    await pause(100);
  }
}
/** 40 letters without a break, as long as a name may be. */
const NAME = "Wolfeschlegelsteinhausenbergerdorffmamama".slice(0, 40);

/** How the same screen is looked at: a small phone, large letters, … */
const WAYS = [
  { name: "phone", size: [360, 740] },
  { name: "smallest phone, largest letters", size: [320, 568], letters: 1.6 },
  { name: "right to left", size: [360, 740], dir: "rtl" },
  { name: "right to left, large letters", size: [360, 740], dir: "rtl", letters: 1.4 },
  { name: "phone on its side", size: [740, 360] },
  { name: "tablet", size: [820, 1180] },
  { name: "computer", size: [1440, 900] },
  { name: "small computer, largest letters", size: [1024, 768], letters: 1.6 },
  // last: the words stay long
  { name: "longer words", size: [360, 740], longer: true },
];
const THEMES = { light: ["ruhig-note", "ruhig-hell", "ruhig-hell"], dark: ["ruhig-stahl", "ruhig-dunkel", "ruhig-dunkel"] };

const faults = new Map(); // text → where it was seen
const found = (where, list) => { for (const f of list) faults.set(f, [...(faults.get(f) ?? []), where]); };
const call = (name, ...a) => `window.__look.${name}(${a.map((x) => JSON.stringify(x)).join(",")})`;
const ROLES = new Set(["button", "link", "textbox", "checkbox", "radio", "combobox", "listbox", "slider", "switch", "searchbox", "spinbutton", "image", "DateInput", "Date", "video"]);

async function person(browser, net, languages, connected) {
  const tab = await browser.tab({ before: BEFORE, languages });
  await tab.open(net.address);
  await until(() => tab.js(`document.querySelector(".screen.on")?.dataset.screen === "welcome"`), "the first screen");
  await tab.js(`window.__look = (${tools})()`);
  const at = (name) => until(() => tab.js(`document.querySelector(".screen.on")?.dataset.screen === ${JSON.stringify(name)}`), `screen "${name}"`);
  const on = { tab, who: `${languages.slice(0, 2)}${connected ? ", on a network" : ""}`, at };
  return on;
}

/** Every way of looking at the screen that is open. */
async function look(p, name, blank, lay = true) {
  const { tab } = p, say = (w) => `${name} (${p.who}, ${w})`;
  if (shots) writeFileSync(`shots/${p.who.replace(/\W+/g, "-")}-${name}.png`, Buffer.from(await tab.picture(), "base64"));
  found(say("hands"), await tab.js(call("hands")));
  // What a screen reader is told: Chrome's own tree.
  const { nodes } = await tab.to("Accessibility.getFullAXTree");
  for (const n of nodes) {
    if (n.ignored || !ROLES.has(n.role?.value) || n.name?.value?.trim()) continue;
    const { node } = await tab.to("DOM.describeNode", { backendNodeId: n.backendDOMNodeId });
    const id = node.attributes?.[node.attributes.indexOf("id") + 1];
    found(say("screen reader"), [`has no name: ${n.role.value} ${node.localName}${node.attributes?.includes("id") ? `#${id}` : ""}`]);
  }
  // With the Tab key from the top to the end.
  const count = await tab.js(call("reachable")), reached = new Set();
  for (let i = 0, last = -1; i < count * 4 + 3; i++) {
    await tab.key("Tab");
    let w = await tab.js(call("where"));
    if (w.i >= 0 && !w.free) { // the page may still be on its way there
      await tab.js(`new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(() => r(true))))`);
      w = await tab.js(call("where"));
    }
    if (w.i < 0) { if (w.name) continue; break; }
    if (w.i === last) continue; // a date has a stop for day, month and year
    last = w.i;
    if (reached.has(w.i)) break;
    reached.add(w.i);
    if (!w.ring) found(say("keyboard"), [`no sign that it has the focus: ${w.name}`]);
    if (!w.free) found(say("keyboard"), [`something covers it when it has the focus: ${w.name}`]);
  }
  if (reached.size < count) found(say("keyboard"), await tab.js(`window.__tab.filter((e, i) => e.isConnected && !${JSON.stringify([...reached])}.includes(i)).map((e) => "Tab does not reach it: " + e.tagName.toLowerCase() + "#" + e.id + " " + e.textContent.trim().slice(0, 30))`));
  await tab.js(`document.activeElement?.blur()`);
  // Light and dark: the letters against what lies behind them.
  await tab.js(call("flat", true));
  for (const [theme, [grund, rahmen, paneel]] of Object.entries(THEMES)) {
    await tab.js(`Object.assign(document.documentElement.dataset, ${JSON.stringify({ grund, rahmen, paneel })}), window.scrollTo(0, 0), new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r)))`);
    const list = await tab.js(call("colours"));
    await tab.js(call("letters", false));
    const png = await tab.picture(true);
    await tab.js(call("letters", true));
    found(say(theme), await blank.js(`(${weigh})(${JSON.stringify(png)}, ${JSON.stringify(list)})`));
  }
  await tab.js(call("flat", false));
  if (!lay) return;
  for (const w of WAYS) {
    await tab.resize(w.size);
    await tab.js(`document.documentElement.dir = ${JSON.stringify(w.dir ?? "ltr")}, document.documentElement.style.setProperty("--groesse", ${w.letters ?? 1})`);
    if (w.longer) await tab.js(call("longer", true));
    found(say(w.name), await tab.js(call("layout")));
    if (shots && (w.dir || w.letters)) writeFileSync(`shots/${p.who.replace(/\W+/g, "-")}-${name}-${w.name.replace(/\W+/g, "-")}.png`, Buffer.from(await tab.picture(), "base64"));
  }
  await tab.js(call("longer", false));
  await tab.js(`document.documentElement.dir = "ltr", document.documentElement.style.setProperty("--groesse", 1)`);
  await tab.resize([360, 740]);
}

/** Who looks around: every screen that is open without an account, all grey (ADR 0181). */
async function visitor(browser, net) {
  const p = await person(browser, net, "en-GB", false), { tab } = p, blank = await browser.tab(), seen = [];
  p.who = "looking around";
  await tab.js(`document.querySelector('.screen.on [data-go="look"]').click()`);
  await p.at("age");
  await tab.js(`document.querySelector("#age-go").click()`);
  await p.at("home");
  for (const name of await tab.js(`[...document.querySelectorAll(".screen")].map((e) => e.dataset.screen)`)) {
    if (["welcome", "age", "email", "emailcode", "name", "scan"].includes(name) || (only && !only.includes(name))) continue;
    await tab.js(`location.hash = "home", window.dispatchEvent(new HashChangeEvent("hashchange")), true`);
    await p.at("home");
    await tab.js(`location.hash = ${JSON.stringify(name)}`);
    await pause(250);
    if ((await tab.js(`document.querySelector(".screen.on")?.dataset.screen`)) !== name) continue; // it leads to "locked"
    await look(p, name, blank);
    seen.push(name);
  }
  found(p.who, tab.errors.map((e) => `error: ${e.split("\n").slice(0, 2).join(" ").replace(/\s+/g, " ")}`));
  await tab.close();
  await blank.close();
  return `${p.who}: ${seen.length} screens`;
}

async function walk(browser, net, languages, connected) {
  const p = await person(browser, net, languages, connected), { tab } = p, blank = await browser.tab();
  const again = async (name) => { await tab.js(`location.hash = "home", window.dispatchEvent(new HashChangeEvent("hashchange")), true`); await p.at("home"); await tab.js(`location.hash = ${JSON.stringify(name)}`); };
  const fresh = async () => { // the words are as they were
    await tab.js(`location.reload(), true`).catch(() => {});
    await pause(300);
    await until(() => tab.js(`!!document.querySelector(".screen.on")`).catch(() => false), "the app again");
    await tab.js(`window.__look = (${tools})()`);
  };
  const seen = [];
  const all = await tab.js(`[...document.querySelectorAll(".screen")].map((e) => e.dataset.screen)`);
  const wanted = (name) => !only || only.includes(name);
  // The first minute in every language, once.
  const first = !connected || !languages.startsWith("en");
  if (first && wanted("welcome")) { await look(p, "welcome", blank); await fresh(); }
  await tab.js(`document.querySelector('.screen.on [data-go="look"]').click()`);
  await p.at("age");
  if (first && wanted("age")) await look(p, "age", blank);
  await tab.js(`document.querySelector("#age-skip").click()`);
  await p.at("home");
  await tab.js(`document.querySelector("#join-line").click()`);
  await p.at("email");
  if (first && wanted("email")) await look(p, "email", blank);
  await tab.js(`document.querySelector("#email-to").value = "ada@example.org", document.querySelector("#email-send").click()`);
  await p.at("emailcode");
  if (first && wanted("emailcode")) await look(p, "emailcode", blank);
  await tab.js(`document.querySelector("#emailcode-in").value = JSON.parse(localStorage.getItem("join.waiting")).code, document.querySelector("#emailcode-go").click()`);
  await p.at("name");
  // The field takes the focus by itself a moment after the screen opened.
  await until(() => tab.js(`document.activeElement?.id === "name-input"`), "the focus in the field for the name");
  if (first && wanted("name")) await look(p, "name", blank, false);
  await tab.js(`document.querySelector("#name-input").value = ${JSON.stringify(NAME)}, document.querySelector('.screen.on button[type="submit"]').click()`);
  await p.at("gift");
  await fresh();
  if (connected) {
    await tab.js(`location.hash = "network"`);
    await p.at("network");
    await tab.js(`document.querySelector("#net-node").value = ${JSON.stringify(`${net.address}/rpc`)}, document.querySelector("#net-service").value = ${JSON.stringify(`${net.address}/svc`)}, document.querySelector('#net-form button[type="submit"]').click()`);
    await until(() => tab.js(`!!JSON.parse(localStorage.getItem("core.device") ?? "{}").opened`), "the account on the play network", 60);
    const who = await tab.js(WHO);
    await net.play("verify?born=1990-05-17&ago=3", who);
    await net.play("pay?cents=250", who);
    await net.play("petitions");
  }
  for (const name of all) {
    if (["welcome", "age", "email", "emailcode", "name", "scan"].includes(name) || !wanted(name)) continue; // before the account; the camera
    if (name === "home") await tab.js(`location.hash = "home", window.dispatchEvent(new HashChangeEvent("hashchange")), true`); else await again(name);
    await pause(350);
    const landed = await tab.js(`document.querySelector(".screen.on")?.dataset.screen ?? null`);
    if (landed !== name) {
      // It leads elsewhere without what it needs: looked at as it stands in the page, without its content.
      await tab.js(`document.querySelectorAll(".screen").forEach((e) => e.classList.toggle("on", e.dataset.screen === ${JSON.stringify(name)}))`);
    }
    await look(p, name, blank);
    seen.push(name);
    if (process.env.SAY) console.error(p.who, name, Math.round(performance.now()));
  }
  if (connected) await gone(p, seen, found);
  found(p.who, tab.errors.map((e) => `error: ${e.split("\n").slice(0, 2).join(" ").replace(/\s+/g, " ")}`));
  await tab.close();
  await blank.close();
  return `${p.who}: ${seen.length} screens`;
}

for (const s of ["SIGTERM", "SIGINT"]) process.once(s, () => process.exit(1)); // so that Chrome and the network stop too
if (shots) mkdirSync("shots", { recursive: true });
const net = await playNetwork(PORT, {}, "www");
const browser = await chrome();
let said = [];
try {
  said = await Promise.all([walk(browser, net, "en-GB", false), walk(browser, net, "en-GB", true), walk(browser, net, "de-DE", true), visitor(browser, net), rooms(browser, net, found), joining(browser, PORT + 1, found), market(browser, PORT + 2, found, only ? null : look), library(browser, PORT + 6, found, only ? null : look), cardsAndWords(browser, PORT + 8, found, only ? null : look), cases(browser, PORT + 9, found, only ? null : look)]);
  // These two measure time, so nothing runs beside them.
  said.push(await quick(PORT + 4, found, only ? null : look));
  said.push(await slow(browser, net, found));
} finally {
  await browser.stop();
  net.stop();
}
for (const [f, where] of [...faults].sort()) {
  const places = [...new Set(where)], line = `${f} – ${places.slice(0, 4).join("; ")}${places.length > 4 ? ` and ${places.length - 4} more` : ""}`;
  console.log(`✗ ${line}`);
  if (process.env.GITHUB_ACTIONS) console.log(`::error title=usable for everybody::${line.replace(/\r?\n/g, " ").slice(0, 400)}`);
}
console.log(`${said.join("; ")}; ${faults.size ? `${faults.size} faults` : "✓ nothing in the way"}`);
process.exitCode = faults.size ? 1 : 0;
