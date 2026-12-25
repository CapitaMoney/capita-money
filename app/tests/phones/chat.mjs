// SPDX-License-Identifier: AGPL-3.0-only
// Two people chat (ADR 0070): two browsers of different makers with the built
// app, a real relay and a real mailbox (services/chat-relay, chat-mailbox) on
// this computer, the play network as the chain. They meet by scanning the
// code on the screen, write, one goes away and gets the letters later. A third, who is not
// verified, comes into a room by its code (ADR 0110).
// Two more play the phone app: their browser gets the native network part
// (ADR 0150) through a stand-in for the shell, crates/capita-phone-net's
// example; they find a direct way, and one goes on when its native part dies.
//   cargo build -p capita-chat-relay -p capita-chat-mailbox
//   cargo build -p capita-phone-net --example stand_in
//   npm run web (with app/scripts/build-chat-wasm.sh before) && cd tests/phones && npm run chat
import playwright from "playwright";
import { execFileSync, spawn } from "node:child_process";
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { createInterface } from "node:readline";
import { fileURLToPath } from "node:url";
import { until } from "./walk.mjs";
import { pagePhone, playNetwork, report } from "./phone.mjs";

const REPO = fileURLToPath(new URL("../../..", import.meta.url));
const BIN = join(process.env.CARGO_TARGET_DIR ?? join(REPO, "target"), "debug");
const PORT = Number(process.env.PORT ?? 8100), RELAY = PORT + 1;
const dir = mkdtempSync(join(tmpdir(), "capita-chat-"));
const children = [];
const run = (name, ...args) => {
  const c = spawn(join(BIN, name), args, { stdio: ["ignore", "ignore", "inherit"] });
  children.push(c);
  return c;
};
process.once("exit", () => { for (const c of children) c.kill(); rmSync(dir, { recursive: true, force: true }); });

const relay = `http://localhost:${RELAY}`;
writeFileSync(join(dir, "relay.toml"), `http = "127.0.0.1:${RELAY}"\npublic_urls = ["${relay}"]\n`);
writeFileSync(join(dir, "mailbox.toml"), `data_dir = "${dir}/data"\nrules = "${REPO}/rules/alpha.toml"\nkey_file = "${dir}/key.hex"\nrelays = ["${relay}"]\npublish_direct = false\n[content]\ndir = "${REPO}/app/content"\ncopy_from = []\n[chain]\nnode = "http://localhost:${PORT}/rpc"\n`);
const key = /key = "([0-9a-f]{64})"/.exec(execFileSync(join(BIN, "capita-chat-mailbox"), [join(dir, "mailbox.toml"), "key"], { encoding: "utf8" }))[1];
const net = await playNetwork(PORT, { CHAT: JSON.stringify({ relays: [relay], mailbox: { key, relays: [relay] } }) });
run("capita-chat-relay", join(dir, "relay.toml"));
await until(() => fetch(relay).then(() => true), "the relay", 20);
run("capita-chat-mailbox", join(dir, "mailbox.toml"));

/** Camera and microphone made by the browser itself; WebKit for Linux has none. */
const CAMERA = {
  chromium: { channel: "chromium", args: ["--use-fake-device-for-media-stream", "--use-fake-ui-for-media-stream"] },
  firefox: { firefoxUserPrefs: { "media.navigator.streams.fake": true, "media.navigator.permission.disabled": true } },
};

/** The shell's plugin CapitaNet for a page, with the native part in a process of its own. */
async function shell(context) {
  const app = { said: [], child: null, starts: 0, state: "1 1" };
  let page = null;
  await context.exposeBinding("capitaNet", ({ page: from }, what, line, data) => {
    if (what === "start") {
      app.child?.stdin.end();
      const number = ++app.starts;
      const child = spawn(join(BIN, "examples/stand_in"), [], { stdio: ["pipe", "pipe", "inherit"] });
      children.push(child);
      app.child = child;
      page = from;
      const tell = (d) => page.evaluate(([l, x]) => globalThis.capitaNetData?.({ line: l, data: x }), [number, d]).catch(() => {});
      let order = Promise.resolve();
      createInterface({ input: child.stdout }).on("line", (l) => {
        if (l.startsWith("data ")) order = order.then(() => tell(Buffer.from(l.slice(5), "hex").toString("base64")));
        else app.said.push(l);
      });
      child.once("exit", () => { order.then(() => tell(null)); if (app.child === child) app.child = null; });
      child.stdin.on("error", () => {});
      child.stdin.write(`state ${app.state}\n`);
      return number;
    }
    if (what === "send") {
      if (line !== app.starts || !app.child) throw new Error("over");
      app.child.stdin.write(`heard ${Buffer.from(data, "base64").toString("hex")}\n`);
    }
    return null;
  });
  await context.addInitScript(() => {
    globalThis.Capacitor = { Plugins: { CapitaNet: {
      status: async () => ({ there: true }),
      start: async () => ({ line: await globalThis.capitaNet("start") }),
      send: ({ line, data }) => globalThis.capitaNet("send", line, data),
      stop: async () => {},
      addListener: async (_, f) => { globalThis.capitaNetData = f; return { remove() {} }; },
    } } };
  });
  return app;
}

/** A person in a browser of their own: with a verified account and a signed name, or neither. */
async function person(engine, name, faults, verified = true, native = false) {
  const browser = await playwright[engine].launch(CAMERA[engine] ?? {});
  const context = await browser.newContext({ locale: "en-GB", viewport: { width: 360, height: 740 } });
  // No web space gives texts here: help comes from the mailbox host (ADR 0055).
  await context.addInitScript(() => {
    const web = globalThis.fetch;
    globalThis.fetch = (url, ...rest) => (/\/content\/|^content\//.test(String(url?.url ?? url)) ? Promise.reject(new TypeError("no web space")) : web(url, ...rest));
  });
  const app = native ? await shell(context) : null;
  const page = await context.newPage();
  const shots = `shots/chat-${engine}`;
  mkdirSync(shots, { recursive: true });
  const phone = pagePhone(page, { dir: shots, play: net.play });
  const at = (screen) => until(() => phone.js(`document.querySelector(".screen.on")?.dataset.screen === "${screen}"`), `${name}: screen "${screen}"`);
  const go = async (screen) => {
    await until(() => phone.js(`!!document.querySelector(".screen.on")`), `${name}: the app starts`);
    await phone.js(`(location.hash = "${screen}", true)`);
    await at(screen);
  };
  await page.goto(`${net.address}/?node=${net.address}/rpc&service=${net.address}/svc`);
  await at("network").catch(() => {});
  await phone.tap(`#net-form button[type="submit"]`);
  await until(() => phone.js(`!!JSON.parse(localStorage.getItem("core.device") ?? "{}").audience`), `${name}: the network`);
  await go("name");
  await phone.type("#name-input", name);
  await phone.tap(`.screen.on button[type="submit"]`);
  await until(() => phone.js(`!!JSON.parse(localStorage.getItem("core.device") ?? "{}").opened`), `${name}: the account`, 60);
  if (verified) await phone.play("verify?born=1990-05-17&ago=3");
  // The name comes with a verification (core/device.js, present): here from the play network.
  const who = await phone.js(`JSON.parse(localStorage.getItem("core.device")).account`);
  const card = (await (await fetch(`${net.address}/play/name?name=${name}+Example&who=${who}`)).text()).trim();
  if (verified) await phone.js(`(localStorage.setItem("core.device", JSON.stringify({ ...JSON.parse(localStorage.getItem("core.device")), nameCard: "${card}" })), true)`);
  await page.reload();
  await go("chats");
  const p = { engine, name, page, app, phone, context, browser, at, go, faults,
    text: (selector) => phone.js(`document.querySelector(${JSON.stringify(selector)})?.innerText ?? ""`),
    shows: (selector, words, seconds = 30) => until(async () => (await p.text(selector)).includes(words), `${name}: "${words}" in ${selector}`, seconds) };
  await until(() => phone.js(`!!document.querySelector("#chats-go").getClientRects().length`), `${name}: the chat opens`, 60);
  await phone.shot("01-start");
  await phone.tap("#chats-go");
  await p.shows("#chats-state", "Nobody here yet").catch(async (e) => {
    await phone.shot("stopped-here");
    throw new Error(`${e.message}; ${await p.text(".screen.on")}; ${await p.text("#toast")}; ${(await phone.problems()).join("; ")}`);
  });
  return p;
}

/** Holds the code on A's screen into B's camera; `qr`: where it is, A's own chat code if not said. */
async function scan(a, b, qr = null) {
  if (!qr) await a.go("chatcode");
  const box = qr ?? "#chatcode-qr";
  await until(() => a.phone.js(`!!document.querySelector("${box} svg")`), `${a.name}: a code`);
  await a.phone.shot(qr ? "10-room" : "02-code");
  const svg = await a.phone.js(`document.querySelector("${box}").innerHTML`);
  await b.go("chatcode");
  await b.page.evaluate((markup) => {
    const image = new Image();
    image.src = `data:image/svg+xml,${encodeURIComponent(markup.replace("<svg", '<svg width="600" height="600"'))}`;
    const canvas = Object.assign(document.createElement("canvas"), { width: 720, height: 720 });
    const g = canvas.getContext("2d");
    const camera = async () => {
      await image.decode().catch(() => {});
      setInterval(() => { g.fillStyle = "#fff"; g.fillRect(0, 0, 720, 720); g.drawImage(image, 60, 60, 600, 600); }, 100);
      return canvas.captureStream(10);
    };
    Object.defineProperty(navigator, "mediaDevices", { configurable: true, value: { getUserMedia: camera } });
  }, svg);
  await b.phone.tap("#chatcode-scan");
  await b.shows("#chats-list", "Asked", 40);
}

const lines = "#chat-lines", list = "#chats-list li";
const write = async (p, text) => { await p.phone.type("#chat-text", text); await p.phone.tap("#chat-send"); };

async function talk([first, second]) {
  const faults = [], seen = [], people = [];
  const step = async (name, what) => { await what(); seen.push(name); console.log(`${first}+${second}: ${name}`); };
  try {
    await step("signed in", async () => { people.push(...await Promise.all([person(first, "Ada", faults), person(second, "Ben", faults)])); });
    const [ada, ben] = people;
    await step("asked by code", () => scan(ada, ben));
    await step("said yes", async () => {
      await ada.go("chats");
      await ada.shows("#chats-asking", "Ben Example wants to chat");
      await ada.phone.shot("03-asked");
      await ada.phone.tap("#chats-asking button");
      await ada.shows("#chats-list", "Ben Example");
      await until(() => ada.phone.js(`!!document.querySelector("#chats-list .chat-tick")`), "Ada: Ben's tick");
      await until(async () => !(await ben.text("#chats-list")).includes("Asked"), "Ben: the yes came", 40);
      await ben.shows("#chats-list", "Ada Example");
    });
    await step("wrote both ways", async () => {
      await Promise.all(people.map((p) => p.phone.tap(list)));
      await write(ada, "Hello Ben");
      await ben.shows(lines, "Hello Ben");
      await write(ben, "Hello Ada <b>&</b> ☕");
      await ada.shows(lines, "Hello Ada <b>&</b> ☕");
      await ada.shows(lines, "arrived");
      await ada.phone.shot("04-chat");
    });
    await step("a comment on a message", async () => {
      await ben.phone.tap("#chat-lines li:not(.mine)");
      await write(ben, "about that");
      await until(() => ada.phone.js(`document.querySelector(".chat-quote")?.textContent === "Hello Ben"`), "Ada: the quote");
    });
    if (CAMERA[first] && CAMERA[second]) await step("a video call", async () => {
      await ada.phone.tap("#chat-call"); // the first time it says what the other phone learns
      await ada.shows("#chat-tell", "learns your internet addresses");
      await ada.phone.tap("#chat-call");
      await ben.at("call");
      await ben.shows("#call-state", "calls you");
      await ben.phone.shot("07-called");
      await ben.phone.tap("#call-take");
      // Pictures of the other phone arrive, on both.
      for (const p of people) {
        await until(() => p.phone.js(`document.querySelector("#call-theirs").videoWidth > 0 && document.querySelector("#call-theirs").currentTime > 1`), `${p.name}: sees the other`, 40);
      }
      await ada.phone.shot("08-talking");
      await ben.phone.tap("#call-end");
      await Promise.all(people.map((p) => p.at("chat")));
      await ada.shows(lines, "Video call");
      for (const p of people) await until(() => p.phone.js(`!document.querySelector("#call-mine").srcObject`), `${p.name}: the camera is off`);
    });
    await step("letters wait for a phone that is off", async () => {
      await ben.page.goto("about:blank");
      await write(ada, "while you were away");
      await ada.shows(lines, "sent", 60);
      await ben.page.goto(net.address);
      await ben.go("chats");
      await ben.shows("#chats-list", "1 new message", 60);
      await ben.phone.shot("05-back");
      await ben.phone.tap(list);
      await ben.shows(lines, "while you were away");
      await ben.shows(lines, "Hello Ben"); // what was there is still there
    });
    await step("a second window is told so", async () => {
      const other = await ben.context.newPage();
      await other.goto(`${net.address}/#chats`);
      await until(() => other.evaluate(`document.querySelector("#chats-state")?.textContent.includes("another window")`), "the second window");
      await other.close();
    });
    await step("help came from another device", async () => {
      await ada.go("help");
      await until(() => ada.phone.js(`document.querySelectorAll("#help-pages li").length > 1`), "Ada: the pages of the book", 40);
      await ada.phone.tap("#help-pages button");
      await until(async () => (await ada.text("#help-text")).length > 100, "Ada: a page", 40);
      await ada.phone.shot("06-help");
    });
    await step("ended", async () => {
      await ben.phone.tap("#chat-end");
      await ben.phone.tap("#chat-end");
      await ben.shows("#chats-state", "Nobody here yet");
    });
    await step("a room with somebody who is not verified", async () => {
      const dora = await person(first, "Dora", faults, false);
      people.push(dora);
      await ada.go("chats");
      await ada.phone.tap("#chats-room");
      await ada.phone.shot("09-new-room");
      await ada.phone.type("#room-title", "Garden");
      await ada.phone.tap(`#room-form button[type="submit"]`);
      await ada.at("chatroom");
      for (const [guest, says] of [[ben, "Ben Example"], [dora, "Dora"]]) {
        await scan(ada, guest, "#room-qr");
        await ada.shows("#room-asking", `${says} asks to come in`);
        await ada.phone.shot(`11-asks-${guest.name}`);
        await ada.phone.tap("#room-asking button");
        await ada.shows("#room-guests", says);
        await until(async () => !(await guest.text("#chats-list")).includes("Asked"), `${guest.name}: the yes came`, 40);
      }
      await ada.shows("#room-guests", "not verified, self-chosen name");
      await ada.phone.shot("12-who-is-here");
      await dora.phone.tap(list);
      await dora.shows("#chat-who", "Garden");
      await write(dora, "Hello garden");
      await ben.phone.tap(list);
      await ben.shows(lines, "Hello garden");
      await ben.shows(lines, "Dora · not verified, self-chosen name");
      await write(ben, "Welcome Dora");
      await dora.shows(lines, "Welcome Dora");
      await until(() => dora.phone.js(`!!document.querySelector("#chat-lines .chat-tick")`), "Dora: Ben's tick");
      await dora.phone.shot("13-room");
      await dora.phone.tap("#chat-room");
      await dora.at("chatroom");
      await dora.phone.tap("#room-leave");
      await dora.phone.tap("#room-leave");
      await dora.shows("#chats-state", "Nobody here yet");
      await until(async () => !(await ada.text("#room-guests")).includes("Dora"), "Ada: Dora is gone", 40);
    });
  } catch (e) {
    faults.push(`stopped: ${e.message}`);
    for (const p of people) { await p.phone.shot("stopped-here").catch(() => {}); faults.push(`${p.name}: ${(await p.text(".screen.on").catch(() => "")).slice(0, 300)}`); }
  }
  for (const p of people) { faults.push(...(await p.phone.problems()).map((x) => `${p.name}: error: ${x}`)); await p.browser.close(); }
  return { name: `chat ${first} + ${second}`, seen, faults };
}

/** Two phone apps, and what happens to them. */
async function apps() {
  const faults = [], seen = [], people = [];
  const step = async (name, what) => { await what(); seen.push(name); console.log(`phone apps: ${name}`); };
  /** Turns the switch and looks whether it stands. */
  const direct = async (p, on) => {
    await p.go("chatcode");
    await until(() => p.phone.js(`!document.querySelector("#chatcode-direct").hidden && document.querySelector("#chatcode-direct-on").checked === ${!on}`), `${p.name}: the switch`);
    await p.phone.tap("#chatcode-direct-on");
    await until(() => p.phone.js(`localStorage.getItem("chat.direct") === "${on ? 1 : 0}"`), `${p.name}: switched`);
  };
  const open = async (p) => { await p.go("chats"); await p.phone.tap(list); };
  const said = (p, text, from, seconds = 60) => p.shows(lines, text, seconds).catch((e) => { throw new Error(`${e.message} (from ${from.name})`); });
  try {
    await step("signed in", async () => { people.push(...await Promise.all([person("chromium", "Eva", faults, true, true), person("chromium", "Finn", faults, true, true)])); });
    const [eva, finn] = people;
    await step("nothing goes direct until somebody wants it", async () => {
      await scan(eva, finn);
      await eva.go("chats");
      // By way of the mailbox it takes a round.
      await eva.shows("#chats-asking", "Finn Example wants to chat", 60);
      await eva.phone.tap("#chats-asking button");
      await until(async () => !(await finn.text("#chats-list")).includes("Asked"), "Finn: the yes came", 60);
      await open(eva);
      await open(finn);
      await write(eva, "over relays");
      await said(finn, "over relays", eva);
      if (eva.app.starts || finn.app.starts) throw new Error("the native part ran");
    });
    await step("one phone with direct ways, one without", async () => {
      await direct(eva, true);
      await eva.phone.shot("14-direct");
      await open(eva);
      await write(eva, "half way");
      await said(finn, "half way", eva);
      await write(finn, "and back");
      await said(eva, "and back", finn);
      if (eva.app.starts !== 1) throw new Error(`the native part started ${eva.app.starts} times`);
    });
    await step("straight from phone to phone", async () => {
      await direct(finn, true);
      await open(finn);
      await write(finn, "straight");
      await said(eva, "straight", finn);
      await write(eva, "straight back");
      await said(finn, "straight back", eva);
      for (const p of people) await until(async () => p.app.said.includes("direct"), `${p.name}: a direct way`, 40);
    });
    await step("on and off faster than the phone connects: off it is", async () => {
      await finn.go("chatcode");
      const flip = `document.querySelector("#chatcode-direct-on").click()`;
      const network = () => finn.app.said.filter((s) => s === "open" || s === "shut").at(-1);
      const before = finn.app.said.length;
      await finn.phone.js(`(${flip}, ${flip}, ${flip}, true)`);
      await until(async () => finn.app.said.slice(before).includes("shut"), "Finn: off");
      await new Promise((ok) => setTimeout(ok, 4000));
      if (network() !== "shut") throw new Error("the native network runs on");
      for (const wait of [30, 300]) {
        await finn.phone.js(`(${flip}, setTimeout(() => ${flip}, ${wait}), true)`);
        await new Promise((ok) => setTimeout(ok, 5000));
        if (network() !== "shut") throw new Error(`the native network runs on, ${wait} ms`);
      }
      await finn.phone.js(`(${flip}, true)`);
      await until(async () => network() === "open", "Finn: on again");
      await open(finn);
      await write(eva, "and on");
      await said(finn, "and on", eva, 90);
    });
    await step("the native part dies and the chat goes on", async () => {
      eva.app.child.kill("SIGKILL");
      await write(finn, "still there?");
      await said(eva, "still there?", finn, 90);
      await write(eva, "yes");
      await said(finn, "yes", eva, 90);
      if (eva.app.starts !== 1) throw new Error("it came back too soon");
    });
    await step("switched off again", async () => {
      await direct(finn, false);
      await open(finn);
      await write(finn, "over relays again");
      await said(eva, "over relays again", finn, 90);
    });
  } catch (e) {
    faults.push(`stopped: ${e.message}`);
    for (const p of people) { await p.phone.shot("stopped-here").catch(() => {}); faults.push(`${p.name}: ${(await p.text(".screen.on").catch(() => "")).slice(0, 300)}`); }
  }
  for (const p of people) { faults.push(...(await p.phone.problems()).map((x) => `${p.name}: error: ${x}`)); await p.browser.close(); }
  return { name: "chat between phone apps", seen, faults };
}

const only = process.argv[2];
const pairs = only === "apps" ? [] : only ? [only.split("+")] : [["webkit", "chromium"], ["chromium", "firefox"]];
const results = [];
for (const pair of pairs) results.push(await talk(pair));
if (!only || only === "apps") results.push(await apps());
net.stop();
report(results);
process.exit();
