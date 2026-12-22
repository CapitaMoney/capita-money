// SPDX-License-Identifier: AGPL-3.0-only
// The web version in the engines of Safari (WebKit), Firefox and Chrome, each
// in English and German at the size of a small phone (README.md).
//   npm run web && cd tests/phones && npm ci && npx playwright install && npm run browsers
import playwright from "playwright";
import { mkdirSync } from "node:fs";
import { walk } from "./walk.mjs";
import { pagePhone, playNetwork, report } from "./phone.mjs";

const ENGINES = process.argv.slice(2).length ? process.argv.slice(2) : ["webkit", "firefox", "chromium"];
const net = await playNetwork(Number(process.env.PORT ?? 8000));
const results = await Promise.all(ENGINES.flatMap((engine) => ["en-GB", "de-DE"].map(async (locale) => {
  const name = `${engine}-${locale.slice(0, 2)}`, dir = `shots/${name}`;
  mkdirSync(dir, { recursive: true });
  const browser = await playwright[engine].launch(engine === "chromium" ? { channel: "chromium" } : {});
  try {
    const context = await browser.newContext({ locale, viewport: { width: 360, height: 740 }, deviceScaleFactor: 2, hasTouch: true });
    const page = await context.newPage();
    const phone = pagePhone(page, { dir, play: net.play });
    await page.goto(net.address);
    return { name, ...(await walk(phone, { net: net.address }).catch(async (e) => {
      await phone.shot("stopped-here").catch(() => {});
      return { seen: [], faults: [`stopped: ${e.message}`, ...(await phone.problems())] };
    })) };
  } finally { await browser.close(); }
})));
net.stop();
report(results);
