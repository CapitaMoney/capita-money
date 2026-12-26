// SPDX-License-Identifier: AGPL-3.0-only
// The app wears the same design as the websites ("Kontor"). Its files are kept
// in one place, the shared content base, and copied here unchanged – never
// edited here (design/css/app.css and measures.css alone are the app's own and stay). This repo is built without the content base, so the
// copy is committed.
//   node scripts/sync-design.mjs <content base>           copy
//   node scripts/sync-design.mjs <content base> --check   fail if they differ
import { cpSync, readdirSync, readFileSync, rmSync, mkdirSync, existsSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const src = process.argv[2];
const check = process.argv.includes("--check");
if (!src || !existsSync(join(src, "static", "css", "tokens.css"))) {
  console.error("usage: node scripts/sync-design.mjs <content base> [--check]");
  process.exit(2);
}
const from = join(src, "static");
const out = join(dirname(fileURLToPath(import.meta.url)), "..", "design");
const files = ["css/tokens.css", "css/schriften.css", "js/designwahl.js",
  // systr-*.svg is the motif of SysTr.org, not the app's
  ...readdirSync(join(from, "css", "kontor")).filter((f) => !f.startsWith("systr-")).map((f) => `css/kontor/${f}`),
  ...readdirSync(join(from, "fonts")).map((f) => `fonts/${f}`)];
if (check) {
  const differ = files.filter((f) => !existsSync(join(out, f)) || !readFileSync(join(from, f)).equals(readFileSync(join(out, f))));
  if (differ.length) { console.error(`differs from the content base: ${differ.join(", ")}`); process.exit(1); }
  console.log(`design/: ${files.length} files as in the content base`);
} else {
  for (const dir of ["css/kontor", "fonts", "js"]) rmSync(join(out, dir), { recursive: true, force: true });
  for (const f of files) { mkdirSync(dirname(join(out, f)), { recursive: true }); cpSync(join(from, f), join(out, f)); }
  console.log(`design/: ${files.length} files copied`);
}
