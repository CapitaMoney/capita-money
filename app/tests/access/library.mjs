// SPDX-License-Identifier: AGPL-3.0-only
// The library, the player, the viewer and a listening ticket (check.mjs;
// task 2.82, ADR 0183), clicked through in Chrome with the made-up works of
// the demo: a real sound that plays, stops where one leaves, goes on there
// and jumps to a chapter; a drawing, a text, a page the app cannot show;
// taken off the phone, fetched again; a ticket whose time begins with the
// second tap. And a film with subtitles, made here. Fetching and unlocking
// for real: crates/capita-market/tests/files.rs, tests/library.test.mjs.
import { tools } from "./look.mjs";
import { joined, person } from "./market.mjs";
import { playNetwork } from "../phones/phone.mjs";

const J = JSON.stringify, pause = (ms) => new Promise((r) => setTimeout(r, ms));

/** `shots(name, picture)`: for whoever wants to see the screens. */
export async function library(browser, port, found, look, shots = null) {
  const net = await playNetwork(port, {}, "www");
  try {
    const n = await Promise.all(["en-GB", "de-DE"].map((l) => through(browser, net, found, look, l, shots)));
    return `the library: ${n[0] + n[1]} filled screens`;
  } finally { net.stop(); }
}

async function through(browser, net, found, look, languages, shots) {
  const p = await person(browser, net, found, languages), { tap, at, wrong, text, see, until, js } = p;
  const blank = await browser.tab();
  let seen = 0;
  const looked = async (name) => {
    seen++;
    if (shots) await shots(`${name} ${languages}`, await p.tab.picture(true));
    if (!look) return;
    await js(`window.__look ??= (${tools})(), true`);
    await pause(150);
    await look(p, `${name}, filled`, blank);
  };
  const works = "#library-works", open = async (nr) => { await p.go("library"); await until(`document.querySelectorAll("${works} li").length === 6`, "the made-up works"); await press(`document.querySelectorAll("${works} li button")[${nr}]`); };
  /** Pressed by a hand: only then does a browser let sound begin. */
  const press = (source) => p.tab.to("Runtime.evaluate", { expression: `(${source}).click()`, userGesture: true });
  await joined(p);
  await p.go("market");
  await until(`!!document.querySelector('[data-rows="market"] [data-go="library"]')`, "the way into the library");
  await p.go("library");
  await until(`document.querySelectorAll("${works} li").length === 6`, "the made-up works");
  if (!(await see("#library-demo"))) wrong("the examples in the library are not called examples");
  await looked("library");

  // An audiobook: plays, jumps, stays where one stopped.
  await open(2);
  await at("player");
  await until(`!document.querySelector("#player-box").hidden && document.querySelectorAll("#player-chapters li").length === 3`, "the audiobook");
  await until(`document.querySelector("#player-all").textContent === "0:45"`, "its length");
  await looked("player");
  const word = () => text("#player-go"), was = await word();
  await press(`document.querySelector("#player-go")`);
  await pause(200);
  if (await word() === was) wrong("the big button does not change between playing and pausing");
  await press(`document.querySelectorAll("#player-chapters li button")[1]`);
  await until(`document.querySelectorAll("#player-chapters li button")[1].getAttribute("aria-current") === "true"`, "the second chapter");
  await until(`Number(document.querySelector("#player-at").value) >= 16`, "the sound that goes on", 40);
  await p.go("library");
  await until(`document.querySelectorAll("${works} li").length === 6`, "the list again");
  await press(`document.querySelectorAll("${works} li button")[2]`);
  await at("player");
  await until(`Number(document.querySelector("#player-at").value) >= 15 && document.querySelector("#player-now").textContent !== "0:00"`, "the place where one stopped");
  await tap("#player-on");
  await until(`Number(document.querySelector("#player-at").value) >= 44`, "30 seconds on");

  // Two songs of one package: the next one stands there and follows.
  await open(0);
  await at("player");
  await until(`!document.querySelector("#player-next").hidden && !document.querySelector("#player-box").hidden`, "the next song");
  const first = await text("#player-title");
  await tap("#player-next");
  await until(`document.querySelector("#player-title").innerText !== ${J(first)} && document.querySelector("#player-next").hidden`, "the second song");

  // A drawing, larger and back; nobody's page ever, only a picture.
  await open(3);
  await at("viewer");
  await until(`document.querySelector("#viewer-shown img")?.naturalWidth === 800`, "the drawing");
  await looked("viewer, a drawing");
  await tap("#viewer-larger");
  if (!await js(`(() => { const b = document.querySelector("#viewer-shown"); return b.scrollWidth > b.clientWidth && b.tabIndex === 0 && document.documentElement.scrollWidth <= innerWidth; })()`)) wrong("the larger drawing cannot be moved, or moves the page");
  await looked("viewer, larger");
  await open(4);
  await at("viewer");
  await until(`document.querySelector("#viewer-shown .long")?.innerText.length > 200`, "the recipe");
  await looked("viewer, a text");
  await open(5);
  await at("viewer");
  await until(`!document.querySelector("#viewer-do").hidden`, "what one can do with a PDF");
  if (!/PDF/.test(await text("#viewer-note"))) wrong("it does not say what the app cannot show");
  await looked("viewer, another app");
  // Off the phone: asked for twice, then fetched again.
  await tap("#viewer-off");
  await pause(900);
  if (!(await text("#viewer-note")) || await js(`document.querySelector(".screen.on").dataset.screen`) !== "viewer") wrong("one tap takes a file off the phone");
  await tap("#viewer-off");
  await at("library");
  await until(`!document.querySelector("#library-fetch").hidden`, "what is not on the phone");
  await looked("library, one to fetch");
  await open(5);
  await until(`!document.querySelector("#viewer-do").hidden`, "it is there again");

  // A ticket: the first tap says what begins, the second begins it.
  await p.go("library");
  await until(`document.querySelectorAll("#library-tickets li").length === 1`, "the ticket");
  await tap("#library-tickets li button");
  await at("ticket");
  await until(`document.querySelectorAll("#ticket-songs li").length === 2`, "its songs");
  await tap("#ticket-songs li button");
  await tap("#ticket-songs li button");
  await pause(900);
  if (await js(`document.querySelector(".screen.on").dataset.screen`) !== "ticket" || !(await text("#ticket-note"))) wrong("a double tap begins the time of a ticket");
  await looked("ticket");
  await tap("#ticket-songs li button");
  await at("player");
  await until(`!document.querySelector("#player-box").hidden && !document.querySelector("#player-keep").hidden`, "the song of the ticket");
  if (await see("#player-do")) wrong("a song of a ticket can be saved");
  await looked("player, a ticket's song");
  await p.go("ticket");
  await until(`/60|59/.test(document.querySelector("#ticket-left").innerText)`, "the time left");

  // A film with subtitles.
  const film = await js(`(async () => {
    const { shown } = await import("/features/market/shown.js"), { look } = await import("/features/market/look.js");
    const c = Object.assign(document.createElement("canvas"), { width: 64, height: 48 }), x = c.getContext("2d"), r = new MediaRecorder(c.captureStream(20)), parts = [];
    r.ondataavailable = (e) => parts.push(e.data);
    r.start();
    for (let i = 0; i < 12; i++) { x.fillStyle = i % 2 ? "#fff" : "#000"; x.fillRect(0, 0, 64, 48); await new Promise((ok) => setTimeout(ok, 40)); }
    await new Promise((ok) => { r.onstop = ok; r.stop(); });
    const L = { make: (tag, more) => Object.assign(document.createElement(tag), more), el: (tag) => document.createElement(tag), language: (l) => l };
    const got = await shown(L, (s) => s, { kind: "film", blob: new Blob(parts, { type: "video/webm" }), subtitles: [{ lang: "en", vtt: "WEBVTT\\n\\n00:00.000 --> 00:01.000\\n<b>Hello</b>" }, { lang: '"><img>', vtt: "WEBVTT\\n" }] }, { label: "A film" });
    document.body.append(got.el);
    got.player.textTracks[0].mode = "showing";
    for (let i = 0; i < 60 && !(got.player.videoWidth && got.player.textTracks[0].cues?.length); i++) await new Promise((ok) => setTimeout(ok, 50));
    const said = [got.player.videoWidth, got.player.textTracks[0].cues?.length, got.player.textTracks[1].language, got.el.querySelectorAll("img").length].join();
    got.close();
    return said + document.querySelectorAll("body > video").length;
  })()`);
  if (film !== "64,1,und,00") wrong(`a film with subtitles: ${film}`);
  found(p.who, p.tab.errors.map((e) => `error: ${e.slice(0, 300)}`));
  await blank.close();
  await p.tab.close();
  return seen;
}
