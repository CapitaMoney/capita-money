// SPDX-License-Identifier: AGPL-3.0-only
// The library, the player, the viewer and a listening ticket (check.mjs;
// task 2.82, ADR 0183), clicked through in Chrome with the made-up works of
// the demo: a real sound that plays, stops where one leaves, goes on there
// and jumps to a chapter; a drawing, a text, a PDF, a book in its closed frame;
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
    // The look doubles words again and again; afterwards they are as they were.
    await js(`(() => { const w = document.createTreeWalker(document.querySelector(".screen.on"), 4); window.__words_were = []; while (w.nextNode()) __words_were.push([w.currentNode, w.currentNode.nodeValue]); })()`);
    await look(p, `${name}, filled`, blank);
    await js(`__words_were.forEach(([n, was]) => { n.nodeValue = was; })`);
  };
  const works = "#library-works", open = async (nr) => { await p.go("library"); await until(`document.querySelectorAll("${works} li").length === 7`, "the made-up works"); await press(`document.querySelectorAll("${works} li button")[${nr}]`); };
  /** Pressed by a hand: only then does a browser let sound begin. */
  const press = (source) => p.tab.to("Runtime.evaluate", { expression: `(${source}).click()`, userGesture: true });
  await joined(p);
  await p.go("market");
  await until(`!!document.querySelector('[data-rows="market"] [data-go="library"]')`, "the way into the library");
  await p.go("library");
  await until(`document.querySelectorAll("${works} li").length === 7`, "the made-up works");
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
  await until(`document.querySelectorAll("${works} li").length === 7`, "the list again");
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
  // A PDF: the first page in dots, its words below, larger, the next page, in true size.
  const drawnPage = (n) => until(`(() => { const c = document.querySelector("#viewer-shown canvas"); return c?.width > 200 && c.dataset.nr === "${n}" && document.querySelector("#viewer-shown .long").textContent.length > 10; })()`, `page ${n + 1} of the PDF`, 40);
  // By the name a button had at first: the look at the screen doubles words.
  const pressed = (name) => press(`[...document.querySelectorAll("#viewer-shown button")].find((b) => ${J(name)}.includes(b.dataset.was))`);
  const named = () => js(`document.querySelectorAll("#viewer-shown button").forEach((b) => { b.dataset.was = b.getAttribute("aria-label") ?? b.textContent; })`);
  await drawnPage(0);
  await named();
  if (!/1 cm/.test(await js(`document.querySelector("#viewer-shown .long").textContent`))) wrong("the words of a page of a PDF cannot be read out");
  if (await js(`(() => { const c = document.querySelector("#viewer-shown canvas"), d = c.getContext("2d").getImageData(0, 0, c.width, c.height).data; return !d.some((v, i) => i % 4 === 0 && v < 100); })()`)) wrong("the page of a PDF is empty");
  await looked("viewer, a PDF");
  await pressed(["Larger", "Größer"]);
  await until(`(() => { const b = document.querySelector("#viewer-shown .leaf"); return b.scrollWidth > b.clientWidth && b.tabIndex === 0 && document.documentElement.scrollWidth <= innerWidth; })()`, "the larger page that moves in its frame");
  await pressed(["Next", "Weiter"]);
  await drawnPage(1);
  await js(`document.querySelector("#viewer-shown details").open = true`);
  await pressed(["True size", "Echte Größe"]);
  await looked("viewer, a PDF, measuring the screen");
  await js(`(() => { const s = document.querySelector('#viewer-shown input[type="range"]'); s.value = "5"; s.dispatchEvent(new Event("input")); })()`);
  await pressed(["The lines fit", "Die Linien passen"]);
  await until(`Math.abs(document.querySelector("#viewer-shown canvas").getBoundingClientRect().width - 1050) < 2 && document.querySelector("#viewer-shown canvas").width >= 1049`, "the page in true size: 210 mm of 5 dots");
  await looked("viewer, a PDF in true size");

  // A book: in its frame, closed to all sides; its contents, letters, and the place where one stopped.
  const page = `document.querySelector("#viewer-shown iframe")?.contentDocument`, reads = (words) => until(`${page}?.body?.innerText.includes(${J(words)}) || ${page}?.body?.innerText.includes(${J({ Ada: "Ada", oil: "Öl", kettle: "Wasser auf" }[words])})`, `the page with „${words}“`, 40);
  await open(6);
  await at("viewer");
  await reads("Ada");
  await named();
  await until(`${page}.querySelector("img").naturalWidth === 800`, "the drawing in the book");
  if (await js(`document.querySelector("#viewer-shown iframe").getAttribute("sandbox")`) !== "allow-same-origin") wrong("the frame of a book is open");
  // Whatever got into it: no script runs, nothing is loaded.
  const escaped = await js(`(async () => {
    const d = ${page}, seen = performance.getEntriesByType("resource").length;
    window.__out = 0;
    const s = d.createElement("script"); s.textContent = "parent.__out = 1"; d.body.append(s);
    const i = d.createElement("img"); i.setAttribute("onerror", "parent.__out = 2"); i.src = "/icons/none.png"; d.body.append(i);
    const f = d.createElement("div"); f.innerHTML = '<a href="javascript:parent.__out=3">x</a>'; d.body.append(f); f.firstChild.click();
    await new Promise((ok) => setTimeout(ok, 400));
    s.remove(); i.remove(); f.remove();
    return window.__out || performance.getEntriesByType("resource").slice(seen).some((e) => e.name.includes("none.png"));
  })()`);
  if (escaped) wrong(`the frame of a book lets something out or in (${escaped})`);
  await looked("viewer, a book");
  // Opened anew, for the look has made its words long; then the place where one stopped, to the line.
  await p.go("library");
  await open(6);
  await reads("Ada");
  await named();
  await until(`${page}.querySelector("img").naturalWidth === 800`, "the drawing in the book, again"); // without it the page fits the screen
  // (How long the page is depends on the letters of this computer.)
  const paper = `document.querySelector("#viewer-shown iframe").contentDocument.scrollingElement`;
  const stopped = await js(`(() => { const s = ${paper}; s.scrollTop = (s.scrollHeight - s.clientHeight) / 2; return s.scrollTop; })()`);
  if (stopped < 1) wrong("the page of the book fits the screen: nothing to move in");
  await pause(2000);
  await p.go("library");
  await open(6);
  await reads("Ada");
  await until(`Math.abs(${paper}.scrollTop - ${stopped}) < 3`, "the line where one stopped", 10);
  await named();
  // It follows the app: larger letters, and light or dark.
  const letters = `parseFloat(getComputedStyle(${page}.body).fontSize)`, before = await js(letters), root = "document.documentElement";
  await js(`[window.__was, ${root}.dataset.paneel, ${root}.style.fontSize] = [[${root}.dataset.paneel, ${root}.style.fontSize], "ruhig-dunkel", "150%"]`);
  await until(`${letters} > ${before} * 1.2 && ${page}.documentElement.style.colorScheme === "dark"`, "the book that follows the app");
  await js(`(() => { const s = document.querySelector("#viewer-shown select"); s.value = "1"; s.dispatchEvent(new Event("change")); })()`);
  await reads("oil");
  await looked("viewer, a book in the dark");
  await js(`[${root}.dataset.paneel, ${root}.style.fontSize] = window.__was`);
  await pressed(["Next", "Weiter"]);
  await reads("kettle");
  await p.go("library");
  await open(1);
  await open(5);
  await drawnPage(1);
  // Off the phone: asked for twice, then fetched again.
  await tap("#viewer-off");
  await pause(900);
  if (!(await text("#viewer-note")) || await js(`document.querySelector(".screen.on").dataset.screen`) !== "viewer") wrong("one tap takes a file off the phone");
  await tap("#viewer-off");
  await at("library");
  await until(`!document.querySelector("#library-fetch").hidden`, "what is not on the phone");
  await looked("library, one to fetch");
  await open(5);
  await drawnPage(1);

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

  // Beside the library: another phone of this person, and passing files on.
  await p.go("library");
  await tap('[data-screen="library"] [data-go="bring"]');
  await at("bring");
  await until(`!document.querySelector("#bring-demo").hidden`, "what the demo says of two phones");
  if (await see("#bring-show") || await see("#bring-scan") || await see("#bring-ask")) wrong("the demo offers a hand-over");
  await p.go("passing");
  await until(`document.querySelector("#passing-box").dataset.lock === "closed"`, "the switch");
  await looked("passing files on");
  await tap("#passing-box");
  await at("locked");
  if (await js(`document.querySelector("#passing-on").checked`)) wrong("the switch for passing files on can be switched on");
  // Filled, with an engine that has a second phone: what the screens say at each step.
  await p.go("bring");
  await js(`(async () => {
    const { bringing } = await import("/features/market/bring.js"), W = window.__words = {};
    const old = document.querySelector('[data-screen="bring"]'), fresh = old.cloneNode(true);
    old.replaceWith(fresh);
    const de = document.documentElement.lang.startsWith("de") ? await (await fetch("/lang/de.json")).json() : {};
    const t = (s, v = {}) => Object.entries(v).reduce((a, [k, x]) => a.replaceAll("{" + k + "}", x), de[s] ?? s);
    let ctl = null, scanned = null;
    W.end = {};
    const engine = async () => ({ isPlay: false, lost: async () => ({ all: 5, asked: 2 }), askSellers: async () => ({ asked: 5 }),
      fetchFrom: ({ show, tell }) => { show("capita:library?b=" + "ab".repeat(16) + "&s=https%3A%2F%2Fid.example.org"); W.tell = tell; return new Promise((ok) => { W.end.got = ok; }); },
      handOver: async () => ({ count: 12, give: ({ tell }) => { tell(0.4); return new Promise((ok) => { W.end.gave = ok; }); } }) });
    const ui = { drawQr: (el) => { el.innerHTML = '<svg aria-hidden="true" viewBox="0 0 9 9" width="200" height="200"><path d="M0 0h9v9H0z"/></svg>'; }, lock() {} };
    const core = { go: () => W.b.render.bring(), toast() {}, ui, words: { t }, shows: () => true, scan: (a, b, then) => { W.scan = then; }, task: { run: () => (ctl = new AbortController()).signal, stop: () => ctl?.abort() } };
    W.b = bringing({ core, engine, look: { plain: String, step: async (b, n, job) => job() }, share: false, active() {} });
    W.b.render.bring();
  })()`);
  await until(`!document.querySelector("#bring-ask").hidden`, "files to ask for");
  await looked("two phones");
  await tap("#bring-show");
  await until(`!document.querySelector("#bring-qr").hidden`, "the code for the other phone");
  await looked("two phones, the code");
  await js(`(__words.tell(0.5), __words.end.got({ all: 3, fresh: 2 }), true)`);
  await until(`!document.querySelector("#bring-show").hidden && document.querySelector("#bring-qr").hidden && /2/.test(document.querySelector("#bring-note").textContent)`, "what came");
  await tap("#bring-scan");
  await js(`(__words.scan({ what: "library", box: "ab".repeat(16) }), true)`);
  await until(`!document.querySelector("#bring-give").hidden && document.activeElement?.id === "bring-give-yes"`, "the question before anything is given");
  if (await see("#bring-show")) wrong("a second hand-over can begin beside the first");
  await looked("two phones, the question");
  await tap("#bring-give-yes");
  await until(`/40/.test(document.querySelector("#bring-note").textContent)`, "how far it is");
  await js(`(__words.end.gave({ count: 12, left: 3, done: true }), true)`);
  await until(`/12.*3/.test(document.querySelector("#bring-note").textContent)`, "what was given");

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
