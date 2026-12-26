// SPDX-License-Identifier: AGPL-3.0-only
// The walk through the app, the same on every simulated phone and in every
// browser engine (README.md). It holds a phone only by what `phone` offers:
//   js(source)          the value of a JavaScript expression in the app
//   tap(selector)       a tap on what the person sees
//   type(selector, s)   writes into a field
//   shot(name)          keeps a picture
//   problems()          errors the app has written so far (texts)
//   play(what)          presses a button of the play network for this phone's account
// Three parts: the first minute as a person takes it, the money screens on a
// play network, then every screen the app has, opened once.

/** Words no screen may show: a name not filled in, a value that was not there. */
const BROKEN = /\{\w+\}|\bundefined\b|\bNaN\b|\[object /;

const pause = (ms) => new Promise((r) => setTimeout(r, ms));

export async function until(check, what, seconds = 20) {
  const end = Date.now() + seconds * 1000;
  for (;;) {
    const v = await check().catch((e) => { if (Date.now() > end) throw e; return null; });
    if (v) return v;
    if (Date.now() > end) throw new Error(`${what}: not within ${seconds} s`);
    await pause(200);
  }
}

const s = JSON.stringify;
const screenNow = `document.querySelector(".screen.on")?.dataset.screen ?? null`;
/** What the screen shows and whether anything sticks out at the side; fields and buttons stay on the sheet. */
const LOOK = `(() => {
  const on = document.querySelector(".screen.on"), wide = document.documentElement.clientWidth, sheet = on.getBoundingClientRect().right;
  const shown = [...on.querySelectorAll("*")].filter((e) => e.getClientRects().length && !e.closest("svg,[hidden]"));
  const clipped = (e) => { for (let p = e.parentElement; p && p !== document.body; p = p.parentElement) if (getComputedStyle(p).overflowX !== "visible") return true; return false; };
  return {
    text: on.innerText,
    out: shown.filter((e) => { const r = e.getBoundingClientRect(); return r.width > 0 && (r.right > wide + 1 || r.left < -1 || (e.matches("input,select,textarea,button") && r.right > sheet + 1)) && !clipped(e); })
      .slice(0, 3).map((e) => e.tagName.toLowerCase() + (e.id ? "#" + e.id : "") + " " + (e.textContent ?? "").trim().slice(0, 30)),
  };
})()`;

/**
 * Walks the app. `net`: the address of the play network (tests/play-network.mjs)
 * as the phone reaches it, or null. Answers { seen: screens, faults: texts }.
 */
export async function walk(phone, { net = null, say = () => {} } = {}) {
  const faults = [], seen = [];
  let count = 0;
  const look = async (name) => {
    await pause(250); // the screen has painted what it read
    const { text, out } = await phone.js(LOOK);
    if (!text.trim()) faults.push(`${name}: empty`);
    const broken = text.match(BROKEN);
    if (broken) faults.push(`${name}: shows "${broken[0]}"`);
    for (const e of out) faults.push(`${name}: sticks out at the side: ${e}`);
    await phone.shot(`${String(++count).padStart(2, "0")}-${name}`);
    seen.push(name);
    say(name);
  };
  const at = (name) => until(async () => (await phone.js(screenNow)) === name, `screen "${name}"`);
  const step = async (selector, name) => { await phone.tap(selector); await at(name); await look(name); };
  const on = (selector) => `.screen.on ${selector}`;
  const has = (selector) => phone.js(`!!document.querySelector(${s(selector)})?.getClientRects().length`);
  const text = (selector) => phone.js(`document.querySelector(${s(selector)})?.textContent ?? ""`);

  // ---------------------------------------------------- the first minute (the demo)
  await at("welcome");
  await look("welcome");
  await step(on(`[data-go="look"]`), "age");
  await phone.tap("#age-wheel span.on + span");
  await until(() => phone.js(`document.querySelector("#age-wheel").getAttribute("aria-valuenow") === "31"`), "the wheel turns");
  await until(() => phone.js(`(() => { const w = document.querySelector("#age-wheel"), at = w.getBoundingClientRect(), on = w.querySelector(".on").getBoundingClientRect(); return Math.abs(on.top + on.height / 2 - at.top - at.height / 2) < on.height / 2; })()`), "the chosen age stands in the middle");
  await step("#age-go", "home"); // looking around: the demo has nothing in the other rooms
  for (const [room, front] of [["market", "market"], ["talk", "chats"], ["vote", "polls"], ["you", "you"], ["money", "home"]]) {
    await step(`#rooms [data-room="${room}"]`, front);
  }
  await step(on(`[data-go="receive"]`), "locked");
  await step("#locked-go", "email");
  await phone.type("#email-to", "ada@example.org");
  await step("#email-send", "emailcode");
  await phone.type("#emailcode-in", (await text("#emailcode-play")).match(/\d{6}/)[0]);
  await step("#emailcode-go", "name");
  await phone.type("#name-input", "Ada");
  await step(on(`button[type="submit"]`), "gift");
  await step(on(`.btn.primary`), "receive"); // back to what was wanted
  await step("#bar-back", "home");
  await step(on(`[data-go="verify"]`), "verify");
  await step(on("#verify-ways button"), "verified");
  await step(on(`[data-go="onward"]`), "home");
  for (const [room, front] of [["market", "market"], ["talk", "chats"], ["vote", "polls"], ["you", "you"], ["money", "home"]]) {
    await step(`#rooms [data-room="${room}"]`, front);
  }
  // The library: a sound of the demo plays, a drawing shows.
  await step(`#rooms [data-room="market"]`, "market");
  await step(on(`[data-go="library"]`), "library");
  await until(() => has("#library-works li:nth-child(4) button"), "the works in the library");
  await step("#library-works li:nth-child(3) button", "player");
  await until(() => has("#player-go"), "the player");
  const plays = async () => (await text("#player-now")) >= "0:02";
  // The big button begins it where the phone did not by itself.
  await until(plays, "the sound", 6).catch(async () => { await phone.tap("#player-go"); await until(plays, "the sound after a tap"); });
  await step("#bar-back", "library");
  await step("#library-works li:nth-child(4) button", "viewer");
  // Loaded, and there to be seen. A broken picture has the width 0; how wide a drawing says it is differs between engines.
  await until(() => phone.js(`(() => { const i = document.querySelector("#viewer-shown img"); return !!i?.complete && i.naturalWidth > 0 && i.getBoundingClientRect().height > 100; })()`), "the drawing");
  await step("#bar-back", "library");
  // A PDF and a book (ADR 0188): the page is drawn, the book stands in its closed frame, goes on, and tells where one is.
  await step("#library-works li:nth-child(6) button", "viewer");
  await until(() => phone.js(`(() => { const c = document.querySelector("#viewer-shown canvas"); return c?.width > 200 && c.getContext("2d").getImageData(0, 0, c.width, c.height).data.some((v) => v < 100); })()`), "a page of the PDF", 60);
  await step("#bar-back", "library");
  await step("#library-works li:nth-child(7) button", "viewer");
  const reads = (words) => until(() => phone.js(`new RegExp(${s(words)}).test(document.querySelector("#viewer-shown iframe")?.contentDocument?.body?.innerText ?? "")`), `the book with ${words}`, 60);
  await reads("Ada");
  await until(() => phone.js(`document.querySelector("#viewer-shown iframe").contentDocument.querySelector("img").naturalWidth > 0`), "the drawing in the book");
  await phone.tap("#viewer-shown .turn button:last-child");
  await reads("oil|Öl");
  await pause(1500);
  await step("#bar-back", "library");
  await step("#library-works li:nth-child(7) button", "viewer");
  await reads("oil|Öl"); // where one stopped
  await step("#bar-back", "library");
  await step(`[data-screen="library"] [data-go="bring"]`, "bring");
  await until(() => phone.js(`!document.querySelector("#bring-demo").hidden`), "what the demo says of two phones");
  await step("#bar-back", "library");
  await step(`[data-screen="library"] [data-go="passing"]`, "passing");
  await step("#passing-box", "locked");
  await step("#bar-back", "passing");
  await step("#bar-back", "library");
  // Reporting (ADR 0184): a bought sound, hidden at once, listed, and shown again.
  await step("#library-works li:nth-child(3) button", "player");
  await until(() => has("#player-menu summary"), "the „…“ of the player");
  await phone.tap("#player-menu summary");
  await step("#player-report", "report");
  await phone.tap(`input[name="report-cause"][value="copies"]`);
  await step("#report-send", "library");
  await until(() => has("#library-reported"), "the line about what is hidden");
  await step("#library-reported", "reports");
  await phone.tap("#reports-list button");
  await step("#bar-back", "library");
  await step(`#rooms [data-room="money"]`, "home");
  await step(on(`[data-go="receive"]`), "receive");
  if (!(await has("#qr svg, #qr canvas, #qr img"))) faults.push("receive: no code to scan");
  await step("#bar-back", "home");
  await step(on(`[data-go="send"]`), "send");
  await step("#people li button", "amount");
  await phone.tap("#keys button"); // "1"
  await step("#send-go", "sent");
  await step(on(`[data-go="home"]`), "home");
  await step(on(`[data-go="history"]`), "history");
  await step("#bar-back", "home");

  // ---------------------------------------------------- real screens on the play network
  if (net) {
    const go = async (name) => { await phone.js(`(location.hash = ${s(name)}, true)`); await at(name); };
    await go("network");
    await phone.type("#net-node", `${net}/rpc`);
    await phone.type("#net-service", `${net}/svc`);
    await phone.tap(`#net-form button[type="submit"]`);
    await until(async () => {
      const said = await text("#net-state");
      return (await phone.js(screenNow)) !== "network" || (said && !said.includes("…") && Promise.reject(new Error(said)));
    }, "joining the play network", 60);
    await until(() => phone.js(`!!JSON.parse(localStorage.getItem("core.device") ?? "{}").opened`), "the account on the play network", 60);
    await phone.play("verify?born=1990-05-17&ago=3");
    await phone.play("pay?cents=250");
    await go("receive"); // reads the ledger
    await go("home");
    await until(async () => /3[.,]50/.test(await text("#balance")), "the balance of the play network");
    await look("home");
  }

  // ---------------------------------------------------- every screen, once
  for (const name of await phone.js(`[...document.querySelectorAll(".screen")].map((e) => e.dataset.screen)`)) {
    if (["welcome", "age", "email", "emailcode", "name", "scan"].includes(name)) continue; // only without an account; the camera
    await phone.js(`(location.hash = ${s(name)}, true)`);
    await pause(400);
    const landed = await phone.js(screenNow); // some lead elsewhere without what they need
    if (!landed) faults.push(`${name}: no screen`);
    else if (!seen.includes(landed)) await look(landed);
  }
  // The help ships with the app: if it does not show, this phone's browser misses something.
  await phone.js(`(location.hash = "help", true)`);
  await until(() => phone.js(`document.querySelector(".screen.on").dataset.screen === "help" && document.querySelectorAll("#help-pages li").length > 0`), "the list of help pages")
    .catch((e) => faults.push(e.message));
  faults.push(...(await phone.problems()).map((p) => `error: ${p}`));
  return { seen, faults };
}
