// SPDX-License-Identifier: AGPL-3.0-only
// The page names every module the app starts with (scripts/preload.mjs).
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { modules, named } from "../scripts/preload.mjs";
import { FEATURES } from "../features/list.js";

const app = fileURLToPath(new URL("..", import.meta.url));

test("all modules of the start are named, each once, and all are kept for offline", async () => {
  const list = await modules(app);
  assert.equal(new Set(list).size, list.length);
  for (const f of ["app.js", "core/index.js", "core/device.js", "chain/keys.js", ...FEATURES.map((f) => `features/${f}/index.js`)]) {
    assert.ok(list.includes(f), f);
  }
  const sw = readFileSync(new URL("../sw.js", import.meta.url), "utf8");
  for (const f of list) assert.ok(sw.includes(`"${f}"`) || sw.includes(`"./${f}"`), `${f} is not in sw.js`);
});

test("the page gets them before its own script", () => {
  const app = '<script type="module" src="app.js"></script>';
  const page = named(`<p></p>\n${app}`, ["app.js", "$&.js"]);
  assert.equal(page, `<p></p>\n<link rel="modulepreload" href="app.js">\n<link rel="modulepreload" href="$&.js">\n${app}`);
  assert.throws(() => named("", []), /not found/);
});
