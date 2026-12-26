// SPDX-License-Identifier: AGPL-3.0-only
// The market with its real module (task 2.56, ADR 0182): a seller in one
// browser puts a thing with a photo on the shelf, through a real relay and
// host (services/chat-relay, chat-mailbox), and somebody without an account
// finds it in a browser of another maker, looks at it, and it is gone once it
// was given away. The play network is the chain, so nothing is paid here:
// purchases on the real chain code are runtime/src/tests/market.rs.
// The market is open only in this test: a rules file of its own for the
// host, and the app's rules as the play network hands them out (MARKET=open).
//   cargo build -p capita-chat-relay -p capita-chat-mailbox
//   npm run web (with app/scripts/build-chat-wasm.sh before) && cd tests/phones && npm run market
import playwright from "playwright";
import { execFileSync, spawn } from "node:child_process";
import { copyFileSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { until } from "./walk.mjs";
import { pagePhone, playNetwork, report } from "./phone.mjs";

const REPO = fileURLToPath(new URL("../../..", import.meta.url));
const BIN = join(process.env.CARGO_TARGET_DIR ?? join(REPO, "target"), "debug");
const PORT = Number(process.env.PORT ?? 8120), RELAY = PORT + 1;
const dir = mkdtempSync(join(tmpdir(), "capita-market-"));
const children = [];
const run = (name, ...args) => { const c = spawn(join(BIN, name), args, { stdio: ["ignore", "ignore", "inherit"] }); c.once("exit", (code) => { if (code) { console.error(`${name} ended: ${code}`); process.exit(1); } }); children.push(c); };
process.once("exit", () => { for (const c of children) c.kill(); rmSync(dir, { recursive: true, force: true }); });

const rules = readFileSync(join(REPO, "rules/alpha.toml"), "utf8"), opened = rules.replace(/(\n\[market\.open\]\nvalue = )false\n/, "$1true\n");
if (opened === rules) throw new Error("market.open not found in rules/alpha.toml");
writeFileSync(join(dir, "rules.toml"), opened);
// The rules name it as a file beside them.
copyFileSync(join(REPO, "rules/gni.csv"), join(dir, "gni.csv"));
const relay = `http://localhost:${RELAY}`;
writeFileSync(join(dir, "relay.toml"), `http = "127.0.0.1:${RELAY}"\npublic_urls = ["${relay}"]\n`);
writeFileSync(join(dir, "mailbox.toml"), `data_dir = "${dir}/data"\nrules = "${dir}/rules.toml"\nkey_file = "${dir}/key.hex"\nrelays = ["${relay}"]\npublish_direct = false\n[market]\ndir = "${dir}/market"\n[chain]\nnode = "http://localhost:${PORT}/rpc"\n`);
const key = /key = "([0-9a-f]{64})"/.exec(execFileSync(join(BIN, "capita-chat-mailbox"), [join(dir, "mailbox.toml"), "key"], { encoding: "utf8" }))[1];
const net = await playNetwork(PORT, { MARKET: "open", CHAT: JSON.stringify({ relays: [relay], mailbox: { key, relays: [relay] } }) });
run("capita-chat-relay", join(dir, "relay.toml"));
await until(() => fetch(relay).then(() => true), "the relay", 20);
run("capita-chat-mailbox", join(dir, "mailbox.toml"));

/** Somebody in a browser of their own who knows the play network. */
async function person(engine, name) {
  const browser = await playwright[engine].launch(engine === "chromium" ? { channel: "chromium" } : {});
  const page = await (await browser.newContext({ locale: "en-GB", viewport: { width: 360, height: 740 } })).newPage();
  const shots = `shots/market-${engine}`;
  mkdirSync(shots, { recursive: true });
  const phone = pagePhone(page, { dir: shots, play: net.play });
  const at = (screen) => until(() => phone.js(`document.querySelector(".screen.on")?.dataset.screen === "${screen}"`), `${name}: screen "${screen}"`);
  const go = async (screen) => {
    await until(() => phone.js(`!!document.querySelector(".screen.on")`), `${name}: the app starts`);
    await phone.js(`(location.hash = "${screen}", true)`);
    await at(screen);
  };
  await page.goto(`${net.address}/?node=${net.address}/rpc&service=${net.address}/svc`);
  await at("network");
  await phone.tap(`#net-form button[type="submit"]`);
  await until(() => phone.js(`!!JSON.parse(localStorage.getItem("core.device") ?? "{}").audience`), `${name}: the network`);
  const text = (sel) => phone.js(`document.querySelector(${JSON.stringify(sel)})?.innerText ?? ""`);
  return { name, engine, browser, page, phone, at, go, text,
    shows: (sel, words, seconds = 40) => until(async () => (await text(sel)).includes(words), `${name}: "${words}" in ${sel}`, seconds) };
}

async function sell(first, second) {
  const faults = [], seen = [], people = [];
  const step = async (name, what) => { await what(); seen.push(name); console.log(`${first}+${second}: ${name}`); };
  try {
    let ada, ben;
    await step("a member and somebody who looks around", async () => { people.push(...await Promise.all([person(first, "Ada"), person(second, "Ben")])); [ada, ben] = people; });
    await step("signed in", async () => {
      await ada.go("name");
      await ada.phone.type("#name-input", "Ada");
      await ada.phone.tap(`.screen.on button[type="submit"]`);
      await until(() => ada.phone.js(`!!JSON.parse(localStorage.getItem("core.device") ?? "{}").opened`), "Ada: the account", 60);
      await ada.phone.play("verify?born=1990-05-17&ago=3");
      await ada.page.reload();
    });
    await step("a thing with a photo on the shelf", async () => {
      await ada.go("sell");
      await ada.phone.tap(`#sell-kinds [data-kind="gift"]`);
      await until(() => ada.phone.js(`!document.querySelector("#sell-form").hidden && document.querySelector("#sell-country").options.length > 10`), "Ada: the form");
      const picture = await ada.page.evaluate(() => { const c = Object.assign(document.createElement("canvas"), { width: 800, height: 600 }), g = c.getContext("2d"); g.fillStyle = "#c33"; g.fillRect(0, 0, 800, 600); return c.toDataURL("image/png").split(",")[1]; });
      await ada.page.setInputFiles("#sell-photo", { name: "kettle.png", mimeType: "image/png", buffer: Buffer.from(picture, "base64") });
      await until(() => ada.phone.js(`document.querySelectorAll("#sell-photos .one").length === 1`), "Ada: the photo");
      // The phone looks at it (ADR 0187): names to tap, in this maker's browser too.
      await until(() => ada.phone.js(`[...document.querySelectorAll("#sell-near button")].some((b) => b.textContent === "Something else")`), "Ada: names for the photo", 40);
      await ada.phone.type("#sell-name", "Kettle, red");
      await ada.page.selectOption("#sell-country", "DE");
      await ada.phone.type("#sell-place", "79098 Freiburg");
      await ada.page.check("#sell-true");
      await ada.phone.shot("01-sell");
      await ada.phone.tap("#sell-go");
      await ada.at("shelf");
      await ada.shows("#shelf-list", "Kettle, red");
      await ada.phone.shot("02-shelf");
    });
    await step("found by somebody without an account", async () => {
      await ben.page.goto(net.address);
      await ben.at("welcome");
      await ben.phone.tap(`.screen.on [data-go="look"]`);
      await ben.at("age");
      await ben.phone.tap("#age-skip");
      await until(() => ben.phone.js(`document.querySelector(".screen.on")?.dataset.screen !== "age"`), "Ben: a room");
      await ben.go("market");
      await ben.shows("#market-new", "Kettle, red", 60);
      await ben.phone.shot("03-market");
      await ben.go("search");
      await ben.phone.type("#search-words", "kettle freiburg");
      await ben.phone.tap(`#search-find button[type="submit"]`);
      await ben.shows("#search-count", "1 offer");
      await ben.phone.tap("#search-list li button");
      await ben.at("offer");
      await until(() => ben.phone.js(`(document.querySelector("#offer-photos img")?.naturalWidth ?? 0) > 100`), "Ben: the photo", 40);
      await ben.phone.shot("04-offer");
      await ben.phone.tap("#offer-buy");
      await ben.at("locked");
    });
    await step("given away: nobody sees it any more", async () => {
      await ada.phone.tap(`#shelf-list button[aria-label^="Given away"]`);
      await until(async () => !(await ada.text("#shelf-list")).includes("Kettle"), "Ada: off the shelf", 40);
      await ben.page.reload();
      await ben.go("market");
      await ben.shows("#market-note", "Nothing on the shelf yet", 60);
    });
  } catch (e) {
    faults.push(`stopped: ${e.message}`);
    for (const p of people) { await p.phone.shot("stopped-here").catch(() => {}); faults.push(`${p.name}: ${(await p.text(".screen.on").catch(() => "")).slice(0, 400)}; ${await p.text("#toast").catch(() => "")}`); }
  }
  for (const p of people) { faults.push(...(await p.phone.problems()).map((x) => `${p.name}: error: ${x}`)); await p.browser.close(); }
  return { name: `market ${first} + ${second}`, seen, faults };
}

report([await sell("chromium", "firefox"), await sell("firefox", "webkit")]);
process.exit();
