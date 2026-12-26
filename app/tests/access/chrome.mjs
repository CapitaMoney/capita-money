// SPDX-License-Identifier: AGPL-3.0-only
// Chrome held by its own remote control (DevTools protocol), with nothing
// but Node: no package to install, and GitHub's machines have Chrome.
import { spawn } from "node:child_process";
import { existsSync, mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

const PLACES = [process.env.CHROME_BIN, "/usr/bin/google-chrome", "/usr/bin/chromium", "/usr/bin/chromium-browser",
  "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome"];

/** Starts Chrome without a window: { tab(address), stop() }. `film`: a file (y4m) its camera shows, over and over; without it there is no camera. */
export async function chrome({ film = null } = {}) {
  const program = PLACES.find((p) => p && existsSync(p));
  if (!program) throw new Error("no Chrome here: name it in CHROME_BIN");
  const home = mkdtempSync(join(tmpdir(), "capita-access-"));
  const child = spawn(program, ["--headless=new", "--remote-debugging-port=0", `--user-data-dir=${home}`, "--no-first-run", "--disable-gpu", "--disable-renderer-backgrounding", "--disable-backgrounding-occluded-windows", "--disable-background-timer-throttling",
    "--disable-extensions", "--disable-background-networking", "--hide-scrollbars", ...(film ? ["--use-fake-device-for-media-stream", "--use-fake-ui-for-media-stream", `--use-file-for-fake-video-capture=${film}`] : []), ...(process.env.CI ? ["--no-sandbox"] : []), "about:blank"], { stdio: ["ignore", "ignore", "pipe"] });
  process.once("exit", () => child.kill()); // also after a crash
  const stop = () => new Promise((done) => {
    child.once("exit", () => {
      // Chrome's helpers may still write for a moment. A folder left in /tmp
      // says nothing about the app, so it does not fail the check.
      try { rmSync(home, { recursive: true, force: true, maxRetries: 10, retryDelay: 100 }); }
      catch (e) { console.warn(`left behind: ${home} (${e.code})`); }
      done();
    });
    child.kill();
  });
  const address = await new Promise((ok, no) => {
    let said = "";
    child.stderr.on("data", (d) => { said += d; const m = /ws:\/\/\S+/.exec(said); if (m) ok(m[0]); });
    child.once("exit", () => no(new Error(`Chrome stopped: ${said.slice(-500)}`)));
  });
  const wire = new WebSocket(address);
  await new Promise((ok, no) => { wire.onopen = ok; wire.onerror = () => no(new Error("no way to Chrome")); });
  let last = 0;
  const waiting = new Map(), tabs = new Map();
  wire.onmessage = ({ data }) => {
    const m = JSON.parse(data);
    if (m.id) {
      const w = waiting.get(m.id);
      waiting.delete(m.id);
      if (m.error) w.no(new Error(`${w.what}: ${m.error.message}`)); else w.ok(m.result);
    } else tabs.get(m.sessionId)?.(m.method, m.params);
  };
  const send = (what, params = {}, sessionId) => new Promise((ok, no) => {
    const id = ++last;
    waiting.set(id, { ok, no, what });
    wire.send(JSON.stringify({ id, method: what, params, sessionId }));
  });

  /** A tab of its own person (nothing shared with other tabs). */
  async function tab({ before = "", size = [360, 740], languages = "en-GB" } = {}) {
    const { browserContextId } = await send("Target.createBrowserContext");
    const { targetId } = await send("Target.createTarget", { url: "about:blank", browserContextId });
    const { sessionId } = await send("Target.attachToTarget", { targetId, flatten: true });
    const to = (what, params) => send(what, params, sessionId);
    const errors = [], heard = new Map();
    tabs.set(sessionId, (what, p) => {
      if (what === "Runtime.exceptionThrown") errors.push(p.exceptionDetails.exception?.description ?? p.exceptionDetails.text);
      heard.get(what)?.forEach((fn) => fn(p));
    });
    await Promise.all(["Page.enable", "Runtime.enable", "Network.enable", "Accessibility.enable"].map((w) => to(w)));
    const resize = ([width, height]) => to("Emulation.setDeviceMetricsOverride", { width, height, deviceScaleFactor: 1, mobile: false });
    await resize(size);
    await to("Emulation.setFocusEmulationEnabled", { enabled: true });
    await to("Emulation.setLocaleOverride", { locale: languages.split(",")[0] });
    const agent = (await send("Browser.getVersion")).userAgent.replace("Headless", "");
    await to("Emulation.setUserAgentOverride", { userAgent: agent, acceptLanguage: languages });
    if (before) await to("Page.addScriptToEvaluateOnNewDocument", { source: before });
    return {
      errors, to, resize,
      on: (what, fn) => heard.set(what, [...(heard.get(what) ?? []), fn]),
      open: (url) => to("Page.navigate", { url }),
      /** The value of a JavaScript expression in the page. */
      async js(expression) {
        const r = await to("Runtime.evaluate", { expression, awaitPromise: true, returnByValue: true });
        if (r.exceptionDetails) throw new Error(r.exceptionDetails.exception?.description ?? r.exceptionDetails.text);
        return r.result.value;
      },
      async key(key, code = key, number = { Tab: 9, Enter: 13 }[key]) {
        const text = key === "Enter" ? "\r" : undefined;
        await to("Input.dispatchKeyEvent", { type: text ? "keyDown" : "rawKeyDown", key, code, windowsVirtualKeyCode: number, text });
        await to("Input.dispatchKeyEvent", { type: "keyUp", key, code, windowsVirtualKeyCode: number });
      },
      picture: async (beyond = false) => (await to("Page.captureScreenshot", { format: "png", captureBeyondViewport: beyond, ...(beyond ? { clip: { x: 0, y: 0, ...(await size2(to)), scale: 1 } } : {}) })).data,
      close: () => send("Target.disposeBrowserContext", { browserContextId }),
    };
  }
  const size2 = async (to) => { const { cssContentSize: s } = await to("Page.getLayoutMetrics"); return { width: s.width, height: Math.min(s.height, 8000) }; };
  return { tab, stop };
}
