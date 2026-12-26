// SPDX-License-Identifier: AGPL-3.0-only
// Filling the shelf with the camera (check.mjs; task 2.91, ADR 0187),
// clicked through in a Chrome of its own whose camera shows a film made here:
// the barcode of a made-up jam, then a thing without one. A demo that lets
// people play (MARKET=play) puts everything on the shelf at once; as it is
// delivered, the market keeps it on the phone.
//
// It also counts what one thing asks of a person (goal: under 30 seconds):
// taps, letters, and the waiting on a phone four times slower than this
// machine. How long a hand takes is an assumption (HAND), not measured.
import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { chrome } from "./chrome.mjs";
import { tools } from "./look.mjs";
import { joined, person, verified } from "./market.mjs";
import { playNetwork } from "../phones/phone.mjs";
import { drawn } from "../../features/market/codes.js";

const J = JSON.stringify, pause = (ms) => new Promise((r) => setTimeout(r, ms));
const JAM = "9520000000011", GAME = "9520000000035", BOOK = "978-3-16-148410-0";
/** Seconds: to find and press a button, to type a letter, to take up a thing and aim at it. */
const HAND = { tap: 1.5, letter: 0.4, aim: 5 }, GOAL = 30;

/** Four seconds of the jam's barcode, four of a thing on a table: 640 × 480, five pictures a second. */
function film(file) {
  const [w, h] = [640, 480], bars = drawn(JAM), part = 4, left = (w - bars.length * part) / 2;
  const grey = (dot) => { const b = Buffer.alloc((w * h * 3) / 2, 128); for (let y = 0; y < h; y++) for (let x = 0; x < w; x++) b[y * w + x] = dot(x, y); return b; };
  const code = grey((x, y) => (y > 120 && y < 360 && bars[Math.floor((x - left) / part)] === "1" ? 30 : 220));
  const thing = grey((x, y) => (Math.hypot(x - 320, (y - 260) * 1.2) < 130 ? 90 + (x - 190) / 3 : y > 330 ? 150 : 215));
  const picture = Buffer.from("FRAME\n"), out = [Buffer.from(`YUV4MPEG2 W${w} H${h} F5:1 Ip A1:1 C420jpeg\n`)];
  for (let k = 0; k < 40; k++) out.push(picture, k < 20 ? code : thing);
  writeFileSync(file, Buffer.concat(out));
}

/** Photos handed to a file field, drawn in the page: each another colour. */
const files = (sel, colours) => `(async () => {
  const d = new DataTransfer();
  for (const [i, colour] of ${J(colours)}.entries()) {
    const c = Object.assign(document.createElement("canvas"), { width: 900, height: 700 }), x = c.getContext("2d");
    x.fillStyle = "#ddd"; x.fillRect(0, 0, 900, 700); x.fillStyle = colour; x.beginPath(); x.arc(450, 350, 220, 0, 7); x.fill();
    d.items.add(new File([await new Promise((r) => c.toBlob(r, "image/png"))], i + ".png", { type: "image/png" }));
  }
  const e = document.querySelector(${J(sel)}); e.files = d.files; e.dispatchEvent(new Event("change", { bubbles: true })); return true;
})()`;

export async function quick(port, found, look) {
  const dir = mkdtempSync(join(tmpdir(), "capita-film-"));
  film(join(dir, "film.y4m"));
  const [open, asDelivered] = [playNetwork(port, { MARKET: "play" }, "www"), playNetwork(port + 1, {}, "www")];
  const browser = await chrome({ film: join(dir, "film.y4m") });
  try {
    const said = await Promise.all([
      open.then((net) => camera(browser, net, found, look, "en-GB")), open.then((net) => camera(browser, net, found, look, "de-DE")),
      asDelivered.then((net) => closed(browser, net, found)),
    ]);
    return `selling with the camera: ${said[0]}`;
  } finally {
    await browser.stop();
    for (const net of [open, asDelivered]) (await net.catch(() => null))?.stop();
    rmSync(dir, { recursive: true, force: true });
  }
}

/** Writes down every address outside the app that is asked. */
function listen(p, net, wrong) {
  const own = new URL(net.address).origin;
  p.tab.on("Network.requestWillBeSent", ({ request: { url } }) => {
    // The table of exchange rates is the price helper's (chain/price.js).
    if (/^https?:/.test(url) && !url.startsWith(own) && !url.startsWith("https://cdn.jsdelivr.net/")) wrong(`somebody outside was asked: ${url}`);
  });
}

async function camera(browser, net, found, look, languages) {
  const p = await person(browser, net, found, languages), { tap, at, wrong, text, see, until, js } = p;
  const blank = await browser.tab(), de = languages.startsWith("de");
  const looked = async (name) => { if (look) { await js(`window.__look ??= (${tools})(), true`); await pause(150); await look(p, `${name}, filled`, blank); } };
  const rows = (n, what) => until(`document.querySelectorAll("#quick-list li").length === ${n}`, what);
  /** Waits until the film shows the barcode, or no barcode, and does so for a while. */
  const shows = (code) => js(`(async () => {
    const v = document.querySelector("#quick-video"), c = Object.assign(document.createElement("canvas"), { width: 640, height: 1 }), g = c.getContext("2d", { willReadFrequently: true });
    const now = () => { g.drawImage(v, 0, v.videoHeight / 2, v.videoWidth, 1, 0, 0, 640, 1); const d = g.getImageData(0, 0, 640, 1).data; let n = 0; for (let i = 4; i < d.length; i += 4) n += Math.abs(d[i] - d[i - 4]) > 60; return n > 20; };
    const until = async (want) => { while (now() !== want) await new Promise((r) => setTimeout(r, 50)); };
    await until(${!code}); await until(${code}); await new Promise((r) => setTimeout(r, 300)); return true;
  })()`);
  listen(p, net, wrong);
  await joined(p);
  await verified(p);

  // What one thing asks of a person.
  let hands = null;
  const count = { tap: async (sel) => { hands.taps++; await tap(sel); }, type: async (sel, s) => { hands.letters += s.length; await p.type(sel, s); }, aim: () => { hands.aims++; } };
  const measured = async (what, job) => {
    hands = { taps: 0, letters: 0, aims: 0 };
    const start = performance.now();
    await job();
    const wait = (performance.now() - start) / 1000, all = hands.taps * HAND.tap + hands.letters * HAND.letter + hands.aims * HAND.aim + wait;
    if (all > GOAL) wrong(`${what} takes ${all.toFixed(0)} seconds (${J(hands)}, ${wait.toFixed(1)} s of waiting)`);
    return `${what} about ${all.toFixed(0)} s (${hands.taps} taps, ${hands.letters} letters, ${wait.toFixed(1)} s of waiting)`;
  };

  // The camera reads the barcode by itself; the photo goes to it; the next photo is the next thing.
  await p.go("sell");
  await tap('#sell-kinds [data-go="quick"]');
  await at("quick");
  await until(`!document.querySelector("#quick-cam").hidden && document.querySelector("#quick-video").videoWidth > 0`, "the camera");
  await until(`document.querySelector("#quick-list").innerText.includes(${J(de ? "Himbeermarmelade" : "Raspberry jam")})`, "the barcode read by itself, with its name");
  if (!(await text("#quick-list")).includes(JAM)) wrong("the number of the barcode is not shown");
  await tap("#quick-shot");
  await until(`document.querySelectorAll("#quick-list li img").length === 1`, "the photo of the jam");
  await rows(1, "one thing still");
  // A photo with the same barcode on it is another photo of the same thing …
  await shows(true);
  await tap("#quick-shot");
  await until(`document.querySelector("#quick-note").innerText.includes(${J(de ? "dieselbe" : "same thing")})`, "the same thing once more");
  await rows(1, "still one thing");
  // … one without it is the next thing.
  await shows(false);
  await tap("#quick-shot");
  await rows(2, "the second thing");
  // Photos from the phone: each another thing, unless one says it is the same.
  await js(`document.querySelector("#quick-list button").focus()`);
  const stood = await js(`document.activeElement.dataset.at`);
  await js(files("#quick-pick", ["#a33", "#36a", "#383"]));
  await rows(5, "three photos, three things");
  if (!stood || (await js(`document.activeElement.dataset.at`)) !== stood) wrong("the list takes the keyboard away when something is added");
  await js(`document.querySelectorAll("#quick-list li")[4].querySelector("button").click()`);
  await rows(4, "two photos of one thing");
  await p.type("#quick-number", "123");
  await tap('#quick-type button');
  if (!(await text("#quick-note"))) wrong("a wrong number is taken without a word");
  for (const n of [GAME, BOOK]) { await p.type("#quick-number", n); await tap('#quick-type button'); await pause(100); }
  await rows(6, "a game and a book by their numbers");
  await until(`document.querySelector("#quick-list").innerText.includes(${J(de ? "Der Garten" : "The Garden")})`, "the name of the book");
  await looked("quick");

  // Through the form, one after the other.
  await tap("#quick-on");
  await at("sell");
  await until(`/1/.test(document.querySelector("#sell-turn").innerText) && /6/.test(document.querySelector("#sell-turn").innerText)`, "thing 1 of 6");
  if (!/340 g/.test(await js(`document.querySelector("#sell-name").value`))) wrong("the name of the barcode is not in the form");
  if (!(await see("#sell-food"))) wrong("nothing is said about food");
  await tap("#sell-go");
  await pause(150);
  if (!/1/.test(await text("#sell-turn")) || !(await text("#sell-note"))) wrong("one goes on without a price");
  await tap("#sell-prices button:nth-child(3)");
  await tap("#sell-state button:nth-child(1)");
  await p.type("#sell-country", "DE");
  await p.type("#sell-place", "79098 Freiburg");
  await p.tick("#sell-true");
  await looked("sell, one of many");
  await tap("#sell-go");
  await until(`/2/.test(document.querySelector("#sell-turn").innerText)`, "the second thing in the form");
  if (await js(`document.querySelector("#sell-where").open`)) wrong("the place is asked for again");
  if (!(await js(`document.querySelector("#sell-true").checked`))) wrong("what holds for all is asked for again");
  // Without a name: tapped, not typed. The proposals come from the photo; else by category.
  if (!(await see("#sell-near button"))) wrong("no names to tap");
  await looked("sell, names to tap");
  await tap("#sell-near button");
  if (!(await js(`document.querySelector("#sell-name").value`))) { await tap("#sell-near button"); }
  if (!(await js(`document.querySelector("#sell-name").value`))) wrong("a tapped name is not in the form");
  await tap("#sell-prices button:nth-child(1)");
  await tap("#sell-go");
  for (const n of [3, 4]) {
    await until(`document.querySelector("#sell-turn").innerText.includes(${J(String(n))})`, `thing ${n}`);
    await p.type("#sell-name", `Thing ${n}`);
    await tap('#sell-gift [data-gift="1"]');
    await until(`document.querySelector('#sell-gift [data-gift="1"]').getAttribute("aria-pressed") === "true"`, "given away");
    await pause(100);
    if (n === 4 && await js(`document.querySelectorAll("#sell-photos .one").length`) !== 2) wrong("the two photos of one thing are not together");
    await tap("#sell-go");
  }
  await until(`document.querySelector("#sell-turn").innerText.includes("5")`, "the game");
  await pause(100);
  await tap('#sell-gift [data-gift=""]');
  await until(`document.querySelector('#sell-gift [data-gift=""]').getAttribute("aria-pressed") === "true"`, "sold");
  await tap("#sell-prices button:nth-child(4)");
  await tap("#sell-go");
  await until(`document.querySelector("#sell-turn").innerText.includes("6 ")`, "the book");
  if (!(await js(`document.querySelector("#sell-text").value`)).includes("9783161484100")) wrong("the book does not say its ISBN");
  // Thrown away only when asked twice.
  await tap("#sell-drop");
  await pause(100);
  if (!(await text("#sell-turn")).includes("6")) wrong("one tap throws a thing away");
  await tap("#sell-drop");
  await at("shelf");
  await until(`document.querySelectorAll("#shelf-list li").length === 5`, "five things on the shelf, put there at once");
  if (await see("#shelf-drafts")) wrong("something was left behind on the phone");
  const own = JSON.parse(await js(`localStorage.getItem("market.play.own")`)).map((o) => o.offer);
  if (own.filter((o) => o.gift).length !== 2 || own.some((o) => !o.declared || (!o.photos.length && !/Brettspiel|Board/.test(o.title)))) wrong(`not what was said: ${J(own).slice(0, 300)}`);

  // On a phone four times slower: one thing by its barcode, one by its photo, from the camera to the shelf.
  await p.tab.to("Emulation.setCPUThrottlingRate", { rate: 4 });
  const one = async (what, before) => {
    await p.go("quick");
    await until(`document.querySelector("#quick-video").videoWidth > 0`, "the camera again");
    return measured(what, async () => {
      await before();
      await until(`document.querySelectorAll("#quick-list li img").length === 1`, "its photo");
      await count.tap("#quick-on");
      await until(`document.querySelector(".screen.on").dataset.screen === "sell" && !document.querySelector("#sell-form").hidden`, "the form");
      if (!(await js(`document.querySelector("#sell-name").value`))) {
        await count.tap("#sell-near button");
        if (!(await js(`document.querySelector("#sell-name").value`))) await count.tap("#sell-near button");
      }
      await count.tap("#sell-state button:nth-child(2)");
      await count.tap("#sell-prices button:nth-child(3)");
      await count.tap("#sell-true");
      const n = await js(`JSON.parse(localStorage.getItem("market.play.own")).length`);
      await count.tap("#sell-go");
      await until(`JSON.parse(localStorage.getItem("market.play.own")).length === ${n + 1}`, "on the shelf");
      await at("shelf");
    });
  };
  const byCode = await one("a barcode", async () => { count.aim(); await until(`document.querySelector("#quick-list").innerText.includes(${J(JAM)})`, "the barcode"); count.aim(); await count.tap("#quick-shot"); });
  // The camera lies on its face: the film would show the jam again meanwhile.
  const byPhoto = await one("a photo", async () => { await js(`document.querySelector("#quick-video").srcObject.getTracks().forEach((x) => { x.enabled = false; })`); count.aim(); hands.taps++; await js(files("#quick-pick", ["#b72"])); });
  found(p.who, p.tab.errors.map((e) => `error: ${e.slice(0, 300)}`));
  await p.tab.close();
  await blank.close();
  return `${byCode}, ${byPhoto}`;
}

/** As it is delivered: got ready, kept on the phone, nothing on the shelf. */
async function closed(browser, net, found) {
  const p = await person(browser, net, found, "en-GB"), { tap, at, wrong, text, see, until, js } = p;
  listen(p, net, wrong);
  await joined(p);
  // One number for the open form.
  await p.go("sell");
  await tap('#sell-kinds [data-kind="gift"]');
  await until(`!document.querySelector("#sell-form").hidden`, "the form");
  await tap("#sell-code");
  await at("quick");
  if (await see("#quick-list")) wrong("a list where one number is wanted");
  await at("sell");
  await until(`/Raspberry jam/.test(document.querySelector("#sell-name").value)`, "the name in the open form");
  await p.type("#sell-place", "79098 Freiburg");
  await p.type("#sell-country", "DE");
  await p.tick("#sell-true");
  await tap("#sell-go");
  await at("shelf");
  // Two photos; the first is left for later.
  await p.go("quick");
  await js(files("#quick-pick", ["#a33", "#36a"]));
  await until(`document.querySelectorAll("#quick-list li").length >= 2`, "two things");
  await p.go("shelf");
  await until(`!document.querySelector("#shelf-through").hidden`, "what still lacks something");
  await tap("#shelf-through");
  await at("sell");
  await until(`!document.querySelector("#sell-turn").hidden`, "the first of them");
  await tap("#sell-keep");
  await until(`document.querySelector("#sell-turn").innerText.includes("2 ")`, "the second");
  await p.type("#sell-name", "A bowl");
  await p.tick("#sell-true");
  await tap("#sell-prices button:nth-child(2)").catch(() => {});
  await js(`document.querySelector("#sell-price").value ||= "2", true`);
  for (let k = 0; k < 3 && await js(`document.querySelector(".screen.on").dataset.screen`) === "sell"; k++) { if (await see("#sell-keep")) await tap("#sell-keep"); else await tap("#sell-go"); await pause(200); }
  await at("shelf");
  await until(`document.querySelector("#shelf-drafts-list").innerText.includes("A bowl")`, "kept on the phone");
  if (await see("#shelf-publish")) wrong("something can be put on the shelf of the closed market");
  found("selling with the camera, closed", p.tab.errors.map((e) => `error: ${e.slice(0, 300)}`));
  await p.tab.close();
}

// Alone: node tests/access/quick.mjs (after npm run web)
if (import.meta.url === `file://${process.argv[1]}`) {
  const bad = [];
  console.log(await quick(8890, (where, list) => bad.push(...list.map((x) => `${where}: ${x}`)), null));
  for (const b of bad) console.log("FAULT", b);
  process.exit(bad.length ? 1 : 0);
}
