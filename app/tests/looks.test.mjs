// SPDX-License-Identifier: AGPL-3.0-only
// One look (ADR 0185): colours and sizes stand in design/css/tokens.css (the
// websites' too) and design/css/measures.css, and nowhere else.
import test from "node:test";
import assert from "node:assert/strict";
import { readdirSync, readFileSync } from "node:fs";

const app = new URL("../", import.meta.url);
const read = (f) => readFileSync(new URL(f, app), "utf8");
const files = (dir, end) => readdirSync(new URL(dir, app), { recursive: true }).filter((f) => f.endsWith(end)).map((f) => `${dir}${f}`);
const STYLES = ["design/css/app.css", ...files("features/", ".css")];
const bare = (css) => css.replace(/\/\*[\s\S]*?\*\//g, (c) => c.replace(/[^\n]/g, " "));
const COLOUR = /#[0-9a-f]{3,8}\b|\b(?:rgb|hsl|hwb|lab|lch|oklab|oklch|color)a?\(|(?<![-\w])(?:black|white|gr[ae]y|red|green|blue|yellow|orange|brown|silver|gold|purple|pink|beige|ivory)(?![-\w])/i;

/** What a style says that belongs into the files of the design: [line, words]. */
function strays(css) {
  const out = [];
  bare(css).split("\n").forEach((line, i) => {
    // The width at which a style changes cannot come from a variable.
    const said = line.replace(/@media[^{]*\{/g, "").replace(/:(?:first|last|nth)-child\([^)]*\)/g, "");
    for (const [, name, value] of said.matchAll(/([-\w]+)\s*:\s*([^;{}]+)/g)) {
      const colour = COLOUR.exec(value), sizes = [...value.matchAll(/(?<![-\w.])(-?\d*\.?\d+)(px|rem|pt|cm|mm|ch|ex|em)\b/g)];
      if (colour) out.push([i + 1, `${name}: ${value.trim()}`]);
      // Up to 3 pixels: the strength of a line. em: in proportion to the letters, but no size of letters.
      else if (sizes.some(([, n, unit]) => (unit === "px" ? Math.abs(n) > 3 : unit !== "em" || /^font/.test(name)))) out.push([i + 1, `${name}: ${value.trim()}`]);
    }
  });
  return out;
}

test("no style says a colour or a size of its own", () => {
  assert.ok(STYLES.length > 6);
  for (const f of STYLES) for (const [line, words] of strays(read(f))) assert.fail(`${f}:${line} says „${words}“: take a token of design/css/measures.css or tokens.css`);
});

test("the search for strays finds them", () => {
  for (const css of ["a{color:#fff}", "a{background:rgba(0, 0, 0, .3)}", "a { border: 1px solid black; }", "a{padding:7px}", "a{font-size:1.1rem}", "a{font-size:1.2em}", "a{font:600 18px/1 var(--schrift)}", "@media (max-width:340px){a{gap:5px}}"]) assert.equal(strays(css).length, 1, css);
  for (const css of ["a{border:1px solid var(--linie)}", "a{white-space:nowrap}", "@media (max-width:340px){a{gap:var(--gap-1)}}", "/* 14px, #fff */", "a{width:1.25em}"]) assert.equal(strays(css).length, 0, css);
});

test("every token that is asked for is there", () => {
  const css = [...STYLES, "design/css/tokens.css", "design/css/measures.css"].map((f) => bare(read(f))).join("\n");
  const known = new Set([...css.matchAll(/(?<![-\w(])(--[-\w]+)\s*:/g)].map((m) => m[1]));
  for (const f of [...STYLES, "design/css/measures.css"]) for (const [, name] of bare(read(f)).matchAll(/var\((--[-\w]+)/g)) assert.ok(known.has(name) || name === "--groesse", `${f}: ${name} is no token`);
});

test("every measure is used", () => {
  const used = [...STYLES, "design/css/measures.css", ...files("features/", ".js"), "core/theme.js"].map(read).join("\n");
  for (const [, name] of bare(read("design/css/measures.css")).matchAll(/(--[-\w]+)\s*:/g)) assert.ok(new RegExp(`(?:var\\(|")${name}\\b(?!-)`).test(used), `${name} is used nowhere`);
});

test("no screen paints by hand: no colour and no style in the pages and scripts", () => {
  // Pictures that are made, not shown as part of the app: white under a photo, the made-up works of the demo.
  const PICTURES = new Set(["features/market/photo.js", "features/market/eyes.js", "features/market/played.js"]);
  const pages = ["index.html", "app.js", "opening.js", ...files("core/", ".js"), ...files("features/", ".js")].filter((f) => !PICTURES.has(f) && !/goods-module/.test(f));
  for (const f of pages) {
    read(f).split("\n").forEach((line, i) => {
      if (line.includes('name="theme-color"')) return; // the bar of the system, before the first style is there
      assert.ok(!/["'`:( ]#(?:[0-9a-f]{3}|[0-9a-f]{6})["'`;) ]/i.test(line.replace(/\$\(["'`][^"'`]*["'`]\)/g, "")), `${f}:${i + 1} says a colour: ${line.trim().slice(0, 90)}`);
      assert.ok(!/\sstyle="/.test(line), `${f}:${i + 1} has a style of its own`);
    });
  }
});
