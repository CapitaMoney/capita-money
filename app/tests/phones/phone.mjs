// SPDX-License-Identifier: AGPL-3.0-only
// What every simulated phone needs (README.md): the play network, a phone
// held through a Playwright page, and the report.
import { spawn } from "node:child_process";
import { fileURLToPath } from "node:url";
import { appendFileSync } from "node:fs";

const APP = fileURLToPath(new URL("../..", import.meta.url));

/** Starts the play network (tests/play-network.mjs) on the built app, `www/` (or another folder of app/). */
export async function playNetwork(port = 8000, env = {}, folder = "www") {
  const child = spawn(process.execPath, ["tests/play-network.mjs", String(port), folder], { cwd: APP, stdio: ["ignore", "pipe", "inherit"], env: { ...process.env, ...env } });
  process.once("exit", () => child.kill()); // also after a crash of the walk
  await new Promise((ready, broke) => {
    child.stdout.once("data", ready);
    child.once("exit", (code) => broke(new Error(`the play network stopped (${code})`)));
  });
  const address = `http://localhost:${port}`;
  return {
    address,
    stop: () => child.kill(),
    /** One of its play buttons, for the account `who` (hex). */
    async play(what, who) {
      const r = await fetch(`${address}/play/${what}${what.includes("?") ? "&" : "?"}who=${who}`);
      if (!r.ok) throw new Error(`play network: ${await r.text()}`);
    },
  };
}

/** This phone's account on the play network: several phones share one network. */
export const WHO = `JSON.parse(localStorage.getItem("core.device")).account`;

/** A phone held through a Playwright page (a browser, or an Android WebView). */
export function pagePhone(page, { dir, play }) {
  const problems = [];
  page.on("pageerror", (e) => problems.push(e.message));
  page.on("console", (m) => { if (process.env.SAY) console.log(m.text()); if (m.type() === "error") problems.push(`${m.text()} ${m.location()?.url ?? ""}`.trim()); });
  page.setDefaultTimeout(20000);
  return {
    js: (source) => page.evaluate(source),
    tap: (selector) => page.locator(selector).first().click(),
    type: (selector, text) => page.locator(selector).fill(text),
    shot: (name) => page.screenshot({ path: `${dir}/${name}.png` }),
    problems: async () => problems,
    play: async (what) => play(what, await page.evaluate(WHO)),
  };
}

/** Prints what was seen, as annotations and summary on GitHub too; ends with 1 on a fault. */
export function report(results) {
  const lines = [];
  for (const { name, seen, faults } of results) {
    lines.push(`${faults.length ? "✗" : "✓"} ${name}: ${new Set(seen).size} screens${faults.length ? "" : ", no fault"}`);
    for (const f of new Set(faults)) {
      lines.push(`    ${f}`);
      if (process.env.GITHUB_ACTIONS) console.log(`::error title=${name}::${f.replace(/\r?\n/g, " ").slice(0, 400)}`);
    }
  }
  console.log(lines.join("\n"));
  if (process.env.GITHUB_STEP_SUMMARY) appendFileSync(process.env.GITHUB_STEP_SUMMARY, lines.join("\n") + "\n");
  process.exitCode = results.some((r) => r.faults.length) ? 1 : 0;
}
