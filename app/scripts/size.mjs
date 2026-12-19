// SPDX-License-Identifier: AGPL-3.0-only
// What the app weighs, module by module (task 2.43, owner O119: build
// modular, ship as one app, measure, then decide per module whether its code
// loads on demand). Reads the built app (npm run web first) and splits every
// shipped file into
//   shell      – what every phone fetches when the app is installed (sw.js FILES),
//   on demand  – shipped, but fetched only when a screen needs it (light
//                client, ballot module and key, letters of other scripts …).
// Sizes are raw bytes and gzip (what a web server sends). The Android and
// iPhone packages carry all of www/ either way.
// Run: npm run size            table
//      npm run size -- --md    the same as Markdown (docs/app-size.md)
// Fails when the shell grows past SHELL_BUDGET: then decide which module's
// code moves to on demand (ADR 0034, "App size").
import { readdirSync, readFileSync, existsSync } from "node:fs";
import { gzipSync } from "node:zlib";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

/** Most gzip bytes the shell may weigh: old phones and slow lines (third_brain: app strictest). */
export const SHELL_BUDGET = 1_000_000;

const here = join(dirname(fileURLToPath(import.meta.url)), "..");

/** The module a shipped path belongs to: a feature by its folder, the rest by its part of the core. */
export function moduleOf(path) {
  const [top, sub] = path.split("/");
  if (top === "features") return sub && sub !== "list.js" ? `feature ${sub}` : "core";
  if (top === "vendor") return sub === "smoldot" ? "light client" : "core";
  if (top === "design") return "look";
  if (top === "native") return "phone (native)";
  return "core";
}

/** The shell's files, read from a built sw.js. */
export function shellOf(swText) {
  const start = swText.indexOf("const FILES");
  const list = swText.slice(start, swText.indexOf("];", start));
  return new Set([...list.matchAll(/"([^"]+)"/g)].map((m) => m[1]).filter((f) => f !== "./"));
}

/** Sums by module: { module: { shell: [raw, gz], demand: [raw, gz] } }. `files`: [{ path, bytes }]. */
export function measure(files, shell) {
  const out = {};
  for (const { path, bytes } of files) {
    const m = (out[moduleOf(path)] ??= { shell: [0, 0], demand: [0, 0] });
    const side = shell.has(path) ? m.shell : m.demand;
    side[0] += bytes.length;
    side[1] += gzipSync(bytes, { level: 9 }).length;
  }
  return out;
}

const kb = (n) => (n / 1024).toFixed(0).padStart(6) + " KB";

function report(sums, md) {
  const rows = Object.entries(sums).sort((a, b) => b[1].shell[1] - a[1].shell[1] || a[0].localeCompare(b[0]));
  const total = rows.reduce((t, [, s]) => [t[0] + s.shell[0], t[1] + s.shell[1], t[2] + s.demand[0], t[3] + s.demand[1]], [0, 0, 0, 0]);
  const line = (name, a, b, c, d) => (md
    ? `| ${name} | ${kb(a).trim()} | ${kb(b).trim()} | ${kb(c).trim()} | ${kb(d).trim()} |`
    : `${name.padEnd(18)}${kb(a)}${kb(b)}${kb(c)}${kb(d)}`);
  const head = md
    ? "| module | shell | shell gzip | on demand | on demand gzip |\n|---|---|---|---|---|"
    : `${"module".padEnd(18)}${"shell".padStart(9)}${"gzip".padStart(9)}${"demand".padStart(9)}${"gzip".padStart(9)}`;
  console.log(head);
  for (const [name, s] of rows) console.log(line(name, s.shell[0], s.shell[1], s.demand[0], s.demand[1]));
  console.log(line(md ? "**all**" : "all", ...total));
  return total[1];
}

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  const www = join(here, "www");
  if (!existsSync(join(www, "sw.js"))) { console.error("no www/ – run npm run web first"); process.exit(1); }
  const walk = (dir) => readdirSync(dir, { withFileTypes: true }).flatMap((e) =>
    e.isDirectory() ? walk(join(dir, e.name)) : [join(dir, e.name)]);
  const files = walk(www).map((f) => ({ path: f.slice(www.length + 1), bytes: readFileSync(f) }));
  const shellGz = report(measure(files, shellOf(readFileSync(join(www, "sw.js"), "utf8"))), process.argv.includes("--md"));
  if (shellGz > SHELL_BUDGET) {
    console.error(`The shell weighs ${kb(shellGz).trim()} gzip, more than ${kb(SHELL_BUDGET).trim()}: move a module's code to on demand.`);
    process.exit(1);
  }
}
