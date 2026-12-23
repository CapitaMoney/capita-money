// SPDX-License-Identifier: AGPL-3.0-only
// The iPhone app in Apple's simulator, on a Mac (README.md). A simulator runs
// already (`xcrun simctl boot`), Appium with its XCUITest driver listens on
// port 4723: it holds the app's web view, which the debug build allows.
//   node iphone.mjs <App.app>
import { execFileSync, spawn } from "node:child_process";
import { request } from "node:http";
import { mkdirSync, readFileSync, writeFileSync, openSync } from "node:fs";
import { walk, until } from "./walk.mjs";
import { WHO, playNetwork, report } from "./phone.mjs";

const APP = "com.capitamoney.app", DIR = "shots/iphone", LOG = `${DIR}/console.txt`;
const simctl = (...args) => execFileSync("xcrun", ["simctl", ...args], { encoding: "utf8", stdio: ["ignore", "pipe", "pipe"] });
const note = (...args) => simctl("spawn", "booted", "notifyutil", ...args);
const picture = (name) => simctl("io", "booted", "screenshot", `${DIR}/${name}.png`);
const running = () => simctl("spawn", "booted", "launchctl", "list").includes(APP);

mkdirSync(DIR, { recursive: true });
const { udid, name: model } = Object.values(JSON.parse(simctl("list", "devices", "booted", "--json")).devices).flat()[0];
// Face ID is set up on the simulated phone: without a lock the app makes no money key.
note("-s", "com.apple.BiometricKit.enrollmentChanged", "1");
note("-p", "com.apple.BiometricKit.enrollmentChanged");
simctl("install", "booted", process.argv[2]);
const net = await playNetwork();
// The app's console, from its first line on (Capacitor writes it in debug builds).
const app = spawn("xcrun", ["simctl", "launch", "--console-pty", "booted", APP], { stdio: ["ignore", openSync(LOG, "w"), openSync(LOG, "a")] });
await until(async () => running(), "the app starts", 120).catch(() => {}); // a busy Mac takes its time
await new Promise((r) => setTimeout(r, 10000));
picture("00-started");
const faults = running() ? [] : ["the app does not stay up"];

// ---------------------------------------------------------------- WebDriver, by hand: five calls
let session = "";
// Not fetch: that gives up after five minutes without an answer, and a busy
// Mac needs longer to build Appium's helper for the first call.
const send = (method, path, body) => new Promise((done, failed) => {
  const r = request(`http://127.0.0.1:4723${session}${path}`, {
    method, headers: { "content-type": "application/json" }, signal: AbortSignal.timeout(600000),
  }, (answer) => {
    let text = "";
    answer.setEncoding("utf8").on("data", (part) => { text += part; }).on("end", () => done(text)).on("error", failed);
  });
  r.on("error", failed).end(body && JSON.stringify(body));
});
async function ask(method, path, body) {
  const { value } = JSON.parse(await send(method, path, body));
  if (value?.error) throw new Error(`${value.error}: ${String(value.message).slice(0, 300)}`);
  return value;
}
const opened = await ask("POST", "/session", { capabilities: { alwaysMatch: {
  platformName: "iOS", "appium:automationName": "XCUITest", "appium:udid": udid, "appium:bundleId": APP,
  // Without a window: Appium would restart the running simulator to show one.
  "appium:isHeadless": true, "appium:simulatorStartupTimeout": 480000,
  "appium:noReset": true, "appium:forceAppLaunch": false, "appium:shouldTerminateApp": false,
  "appium:wdaLaunchTimeout": 480000, "appium:newCommandTimeout": 600, "appium:webviewConnectTimeout": 60000,
} } });
session = `/session/${opened.sessionId}`;
const web = await until(async () => (await ask("GET", "/contexts")).find((c) => /WEBVIEW/.test(c)), "the app's web view", 90);
await ask("POST", "/context", { name: web });

const js = (source) => ask("POST", "/execute/sync", { script: `return (${source});`, args: [] });
const find = async (selector) => {
  await until(() => js(`!!document.querySelector(${JSON.stringify(selector)})?.getClientRects().length`), selector);
  return Object.values(await ask("POST", "/element", { using: "css selector", value: selector }))[0];
};
const problems = async () => readFileSync(LOG, "utf8").split("\n").filter((l) => /\[error\]|JS Eval error|Fatal error/i.test(l)).map((l) => l.trim());
const phone = {
  js, problems,
  tap: async (selector) => ask("POST", `/element/${await find(selector)}/click`, {}),
  type: async (selector, text) => {
    const id = await find(selector);
    await ask("POST", `/element/${id}/clear`, {});
    await ask("POST", `/element/${id}/value`, { text });
  },
  shot: async (name) => picture(name),
  play: async (what) => net.play(what, await js(WHO)),
};
const result = await walk(phone, { net: net.address, say: (n) => console.log(n) }).catch(async (e) => {
  picture("stopped-here");
  return { seen: [], faults: [`stopped: ${e.message}`, ...(await problems())] };
});
if (!running()) faults.push("the app is not running at the end");
writeFileSync(`${DIR}/state.txt`, await js(`localStorage.getItem("core.device") ?? "no network"`).catch(String));
await ask("DELETE", "").catch(() => {});
report([{ name: model, seen: result.seen, faults: [...faults, ...result.faults] }]);
app.kill(); net.stop();
process.exit();
