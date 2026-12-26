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
const locked = () => /KeyguardServiceDelegate[\s\S]{0,60}showing=true/.test(shell("dumpsys", "window", "policy")) || /mDreamingLockscreen=true/.test(shell("dumpsys", "window"));
/**
 * Nothing starts in front of a locked phone. The PIN is taken away for it, not
 * typed: a slow emulator loses digits on its lock screen. Without a PIN and
 * with the lock screen switched off the phone is open; three looks in a row
 * must say so, right after the start it does not know yet.
 */
async function unlock() {
  try { shell("locksettings", "clear", "--old", PIN); } catch { /* it has none */ }
  shell("locksettings", "set-disabled", "true");
  shell("svc", "power", "stayon", "true");
  for (let i = 0, open = 0; i < 40 && open < 3; i++) {
    shell("input", "keyevent", "KEYCODE_WAKEUP");
    if (locked()) { open = 0; shell("wm", "dismiss-keyguard"); } else open++;
    if (i === 39) { picture("locked"); faults.push("the phone stays locked"); }
    await pause(1500);
  }
}
/** The crashes Android wrote down for the app since the log was emptied. */
const crashes = () => adb("logcat", "-d", "-b", "crash", "-v", "brief").split("\n").filter((l) => /FATAL|Caused by|Fatal signal/.test(l));

mkdirSync(DIR, { recursive: true });
const faults = [];
step("unlock");
await unlock();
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
// Selling with the camera asks for it: a person has said yes (else that box lies over all that follows).
shell("pm", "grant", APP, "android.permission.CAMERA");
adb("logcat", "-b", "all", "-c");
start();
// The money key wants a phone with a lock. An open phone stays open when it gets its PIN.
shell("locksettings", "set-pin", PIN);
await pause(3000);
if (locked()) { picture("locked"); faults.push("the phone locked itself when it got its PIN"); }
step("hold its web view");
const [device] = await _android.devices();
const page = await (await device.webView({ pkg: APP }, { timeout: 60000 })).page();
// Each use of the money key asks for the phone's lock: its PIN is given.
// An overloaded emulator asks whether to close the app because it does not
// answer: like a person we tap "Wait". Until then that box lies over the app
// and swallows the back button. An app that is really stuck shows in the walk.
let asked = 0, waited = 0, busy = false;
function tapWait() {
  shell("uiautomator", "dump", "/sdcard/box.xml");
  const at = shell("cat", "/sdcard/box.xml").match(/resource-id="android:id\/aerr_wait"[^>]*bounds="\[(\d+),(\d+)\]\[(\d+),(\d+)\]"/)?.slice(1).map(Number);
  if (!at) return;
  if (!waited++) picture("not-responding");
  shell("input", "tap", String((at[0] + at[2]) >> 1), String((at[1] + at[3]) >> 1));
  step("the phone said the app does not respond; tapped Wait");
}
const lock = setInterval(() => {
  if (busy) return;
  busy = true;
  try {
    const windows = shell("dumpsys", "window");
    if (/Window\{[^}]*Application Not Responding: /.test(windows)) tapWait();
    else if (/mCurrentFocus=.*(BiometricPrompt|Credential)/i.test(windows)) {
      if (!asked++) picture("confirm-with-pin");
      shell("input", "text", PIN);
      shell("input", "keyevent", "66");
    }
  } catch { /* the next look */ } finally { busy = false; }
}, 2000);
const opened = pagePhone(page, { dir: DIR, play: net.play });
// The shell (Capacitor) puts its bridge into every frame of the app at the
// start. The frame of a stranger's book runs no script, so not that one either
// (ADR 0188): this one message is the lock at work, any other is a fault.
const SHUT = "Blocked script execution in 'about:srcdoc' because the document's frame is sandboxed and the 'allow-scripts' permission is not set. about:srcdoc";
const held = { ...opened, problems: async () => (await opened.problems()).filter((p) => p !== SHUT) };
// The picture is the phone's own, so it waits until the page is on the glass.
// A phone that shows something else paints nothing: then after 5 s the picture tells what.
const painted = `new Promise((ok) => { setTimeout(() => ok(false), 6000); requestAnimationFrame(() => requestAnimationFrame(() => setTimeout(() => ok(true), 1200))); })`;
const phone = { ...held, shot: async (name) => { await page.evaluate(painted); picture(name); } };
const result = await walk(phone, { net: net.address, say: (n) => console.log(n) }).catch(async (e) => {
  picture("stopped-here");
  return { seen: [], faults: [`stopped: ${e.message}`, ...(await held.problems())] };
});
// The native network part answers (ADR 0150): Java → Rust → page and back.
// With a real friend it is tested in chat.mjs, without the shell.
step("the native network part");
await page.evaluate(`(async () => {
  const net = await import("/native/net.js");
  if (!(await net.hasNative())) throw new Error("the library is not there");
  if (!(await net.line())) throw new Error("no line");
  if (net.state().passing) throw new Error("passes files on unasked");
  for (let i = 0; !net.state().wifi && i < 100; i++) await new Promise((ok) => setTimeout(ok, 100));
  const state = JSON.stringify(net.state());
  if (await net.load("00".repeat(32), 5, []) !== false) throw new Error("a file from nowhere");
  return state;
})()`).then((s) => console.log(`native network: ${s}`), (e) => result.faults.push(`native network: ${e.message}`));
if (!asked) result.faults.push("the money key never asked for the phone's lock");
// Back leaves a screen, not the app.
if (result.seen.length) {
  await page.evaluate(`(location.hash = "home", true)`);
  await page.evaluate(`(location.hash = "history", true)`);
  await until(() => page.evaluate(`document.querySelector(".screen.on").dataset.screen === "history"`), "history");
  shell("input", "keyevent", "4");
  await until(() => page.evaluate(`document.querySelector(".screen.on").dataset.screen === "home"`), "the phone's back button leads home", 8)
    .catch((e) => result.faults.push(e.message));
  // At home there is no way back: the app steps aside and is there again, as it was.
  shell("input", "keyevent", "4");
  await pause(2000);
  start();
  await pause(2000);
  // A page that was closed answers no more.
  await page.evaluate(`document.querySelector(".screen.on").dataset.screen`)
    .catch(() => result.faults.push("the back button at home closes the app"));
}
clearInterval(lock);
if (!running()) faults.push("the app is not running at the end");
faults.push(...crashes());
writeFileSync(`${DIR}/logcat.txt`, adb("logcat", "-d"));
report([{ name: `Android ${shell("getprop", "ro.build.version.release").trim()}`, seen: result.seen, faults: [...faults, ...result.faults] }]);
net.stop();
process.exit(); // Playwright keeps its line to the phone open
