// SPDX-License-Identifier: AGPL-3.0-only
// Copies what the app ships into www/ – for the Android shell (Capacitor,
// webDir) and for GitHub Pages. Tests, scripts, node_modules and the shell
// itself stay out. Run: npm run web
import { cpSync, rmSync, mkdirSync, existsSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const here = join(dirname(fileURLToPath(import.meta.url)), "..");
const out = join(here, "www");
const SHIP = ["index.html", "app.css", "app.js", "logic.js", "money.js", "device.js", "screens.js", "scan.js", "sw.js", "manifest.webmanifest", "vendor", "icons", "fonts", "chain", "native", "features"];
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
console.log(`www/: ${SHIP.length} entries`);
