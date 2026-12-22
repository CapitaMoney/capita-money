// SPDX-License-Identifier: AGPL-3.0-only
// The Android app in the emulator (README.md). An emulator runs already
// (`adb devices` lists it); in app/: npm run android, then in app/android
// ./gradlew assembleRelease assembleDebug.
// First the release app as people get it: it starts and stays up. Then the
// debug app – the same files, but its WebView lets itself be held – walks.
import { _android } from "playwright";
import { execFileSync } from "node:child_process";
import { mkdirSync, writeFileSync } from "node:fs";
import { walk, until } from "./walk.mjs";
import { pagePhone, playNetwork, report } from "./phone.mjs";

const APP = "com.capitamoney.app", PIN = "1234", DIR = "shots/android";
const APK = "../../android/app/build/outputs/apk";
// Nothing may wait for ever: a phone that does not answer is a fault with a name.
const adb = (...args) => execFileSync("adb", args, { encoding: "utf8", maxBuffer: 1 << 28, timeout: args[0] === "install" ? 180_000 : 40_000 });
const shell = (...args) => adb("shell", ...args);
const picture = (name) => writeFileSync(`${DIR}/${name}.png`, execFileSync("adb", ["exec-out", "screencap", "-p"], { maxBuffer: 1 << 26, timeout: 40_000 }));
const running = () => { try { return shell("pidof", APP).trim(); } catch { return ""; } };
const start = () => shell("am", "start", "-n", `${APP}/.MainActivity`);
const step = (what) => console.log(`${new Date().toISOString().slice(11, 19)} ${what}`);
const pause = (ms) => new Promise((r) => setTimeout(r, ms));
/** Nothing starts in front of a locked phone, and one with a PIN locks when its screen goes off. */
async function unlock() {
  const locked = () => /KeyguardServiceDelegate[\s\S]{0,60}showing=true/.test(shell("dumpsys", "window", "policy")) || /mDreamingLockscreen=true/.test(shell("dumpsys", "window"));
  shell("svc", "power", "stayon", "true");
  for (let i = 0; i < 5; i++) {
    shell("input", "keyevent", "KEYCODE_WAKEUP");
    if (!locked()) return;
    shell("wm", "dismiss-keyguard");
    await pause(1500);
    if (!locked()) return;
    shell("input", "text", PIN);
    shell("input", "keyevent", "66");
    await pause(1500);
  }
  picture("locked");
  step("the phone looks locked still"); // the walk shows whether it is
}
/** The crashes Android wrote down for the app since the log was emptied. */
const crashes = () => adb("logcat", "-d", "-b", "crash", "-v", "brief").split("\n").filter((l) => /FATAL|Caused by|Fatal signal/.test(l));

mkdirSync(DIR, { recursive: true });
const faults = [];
step("unlock, then set a PIN");
await unlock();
try { shell("locksettings", "set-pin", PIN); } catch { /* it has one from the last run */ }
await unlock();
// A phone with a lock starts locked: wake it, keep it awake, give the PIN.
shell("svc", "power", "stayon", "true");
const locked = () => /mDreamingLockscreen=true|isKeyguardShowing=true|mKeyguardShowing=true/.test(shell("dumpsys", "window"));
await until(async () => {
  shell("input", "keyevent", "KEYCODE_WAKEUP");
  if (!locked()) return true;
  shell("wm", "dismiss-keyguard");
  await new Promise((r) => setTimeout(r, 1500));
  shell("input", "text", PIN);
  shell("input", "keyevent", "66");
  await new Promise((r) => setTimeout(r, 1500));
  return !locked();
}, "the phone's lock opens", 60);
adb("logcat", "-b", "all", "-c");

// ---------------------------------------------------------------- as people get it
step("the release app");
adb("install", "-r", `${APK}/release/app-release.apk`);
start();
await pause(15000);
picture("00-release-app");
if (!running()) faults.push("the release app does not stay up");
faults.push(...crashes().map((l) => `release app: ${l}`));
shell("am", "force-stop", APP);

// ---------------------------------------------------------------- the walk
step("the debug app");
const net = await playNetwork();
adb("reverse", "tcp:8000", "tcp:8000"); // the phone's localhost:8000 is this computer's
adb("install", "-r", `${APK}/debug/app-debug.apk`);
shell("pm", "clear", APP);
adb("logcat", "-b", "all", "-c");
start();
await unlock();
step("hold its web view");
const [device] = await _android.devices();
const page = await (await device.webView({ pkg: APP }, { timeout: 60000 })).page();
// Each use of the money key asks for the phone's lock: its PIN is given.
let asked = 0, busy = false;
const lock = setInterval(() => {
  if (busy) return;
  busy = true;
  try {
    if (/mCurrentFocus=.*(BiometricPrompt|Credential)/i.test(shell("dumpsys", "window"))) {
      if (!asked++) picture("confirm-with-pin");
      shell("input", "text", PIN);
      shell("input", "keyevent", "66");
    }
  } catch { /* the next look */ } finally { busy = false; }
}, 2000);
const held = pagePhone(page, { dir: DIR, play: net.play });
// The picture is the phone's own, so it waits until the page is on the glass.
const painted = `new Promise((ok) => requestAnimationFrame(() => requestAnimationFrame(() => setTimeout(() => ok(true), 400))))`;
const phone = { ...held, shot: async (name) => { await page.evaluate(painted); picture(name); } };
const result = await walk(phone, { net: net.address, say: (n) => console.log(n) }).catch(async (e) => {
  picture("stopped-here");
  return { seen: [], faults: [`stopped: ${e.message}`, ...(await held.problems())] };
});
clearInterval(lock);
if (!asked) result.faults.push("the money key never asked for the phone's lock");
// Back leaves a screen, not the app.
if (result.seen.length) {
  await page.evaluate(`(location.hash = "home", true)`);
  await page.evaluate(`(location.hash = "history", true)`);
  await until(() => page.evaluate(`document.querySelector(".screen.on").dataset.screen === "history"`), "history");
  shell("input", "keyevent", "4");
  await until(() => page.evaluate(`document.querySelector(".screen.on").dataset.screen === "home"`), "the phone's back button leads home", 8)
    .catch((e) => result.faults.push(e.message));
}
if (!running()) faults.push("the app is not running at the end");
faults.push(...crashes());
writeFileSync(`${DIR}/logcat.txt`, adb("logcat", "-d"));
report([{ name: `Android ${shell("getprop", "ro.build.version.release").trim()}`, seen: result.seen, faults: [...faults, ...result.faults] }]);
net.stop();
process.exit(); // Playwright keeps its line to the phone open
