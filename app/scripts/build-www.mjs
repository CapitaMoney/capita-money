// SPDX-License-Identifier: AGPL-3.0-only
// Copies what the app ships into www/ – for the Android shell (Capacitor,
// webDir) and for GitHub Pages. Tests, scripts, node_modules and the shell
// itself stay out. design/ comes from scripts/sync-design.mjs. Run: npm run web
import { cpSync, rmSync, mkdirSync, existsSync, writeFileSync, readFileSync, readdirSync } from "node:fs";
import { createHash } from "node:crypto";
import { fill } from "../core/words.js";
import { modules, named } from "./preload.mjs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const here = join(dirname(fileURLToPath(import.meta.url)), "..");
const out = join(here, "www");
const SHIP = ["index.html", "app.js", "opening.js", "core", "sw.js", "manifest.webmanifest", "vendor", "icons", "design", "chain", "native", "features",
  // the signed content packages (ADR 0041): this copy is the first mirror
  "content",
  // the language tables (ADR 0047)
  "lang",
  // the doors into the app (ADR 0180)
  "doors"];
rmSync(out, { recursive: true, force: true });
mkdirSync(out);
for (const f of SHIP) {
  const from = join(here, f);
  if (!existsSync(from)) throw new Error(`missing ${f}`);
  cpSync(from, join(out, f), { recursive: true });
}
// The light client (ADR 0033): smoldot's browser build from npm, loaded only
// when the device checks the chain itself. Needs `npm ci` first.
const smoldot = join(here, "node_modules", "smoldot", "dist", "mjs");
if (!existsSync(smoldot)) throw new Error("missing node_modules/smoldot – run npm ci");
cpSync(smoldot, join(out, "vendor", "smoldot"), {
  recursive: true,
  filter: (f) => !/(nodejs|deno)\.js$|\.d\.ts$/.test(f),
});
writeFileSync(join(out, "vendor", "smoldot", "LICENSE.txt"),
  "smoldot 3.9.0 – the light client of the Polkadot ecosystem.\n" +
  "License: GPL-3.0-or-later WITH Classpath-exception-2.0.\n" +
  "Source: https://github.com/smol-dot/smoldot (npm package smoldot@3.9.0, unchanged).\n");
// The site's statement that the Android shell may use its passkeys (ADR 0023).
cpSync(join(here, "well-known"), join(out, ".well-known"), { recursive: true });
// The names (core/words.js) go into the core's page and the install manifest:
// the browser reads both before any script runs. Not into the screens of the
// page (<main>): the core puts them into the app's language first and fills
// the names then (core/lang.js) – they show only once it has.
const outsideMain = (text) => text.replace(/^([\s\S]*?)(<main[\s\S]*<\/main>)([\s\S]*)$/, (_, a, m, b) => fill(a) + m + fill(b));
writeFileSync(join(out, "manifest.webmanifest"), fill(readFileSync(join(out, "manifest.webmanifest"), "utf8")));
const page = readFileSync(join(out, "index.html"), "utf8");
if (!/<main[\s\S]*<\/main>/.test(page)) throw new Error("index.html: <main> not found");
writeFileSync(join(out, "index.html"), named(outsideMain(page), await modules(out)));
// The offline shell's cache name = hash of everything shipped (sw.js): a
// release that changes any file reaches phones; one that changes none keeps the cache.
const all = (dir) => readdirSync(dir, { withFileTypes: true }).flatMap((e) =>
  e.isDirectory() ? all(join(dir, e.name)) : [join(dir, e.name)]);
const hash = createHash("sha256");
for (const f of all(out).filter((f) => f !== join(out, "sw.js")).sort()) {
  hash.update(f.slice(out.length)); hash.update(readFileSync(f));
}
const sw = join(out, "sw.js"), stamp = `capita-${hash.digest("hex").slice(0, 12)}`;
const swText = readFileSync(sw, "utf8");
if (!swText.includes('const VERSION = "capita-dev";')) throw new Error("sw.js: VERSION line not found");
writeFileSync(sw, swText.replace('const VERSION = "capita-dev";', `const VERSION = "${stamp}";`));
console.log(`www/: ${SHIP.length} entries, cache ${stamp}`);
