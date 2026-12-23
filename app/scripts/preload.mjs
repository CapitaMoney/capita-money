// SPDX-License-Identifier: AGPL-3.0-only
// Which modules the app loads before its first screen: app.js, the features
// of features/list.js, and whatever these import at their top. The page names
// them all, so that a phone asks for them at once and not one after the other
// – with a weak network each answer takes half a second.
import { readFileSync } from "node:fs";
import { posix } from "node:path";
import { pathToFileURL } from "node:url";
import { join } from "node:path";

const IMPORT = /^\s*(?:import|export)\s(?:[^"';]*?\sfrom\s*)?["'](\.[^"']+)["']/gm;

/** The addresses of all these modules, from the folder of the app. */
export async function modules(folder) {
  const { FEATURES } = await import(pathToFileURL(join(folder, "features", "list.js")));
  const all = new Set(["app.js", ...FEATURES.map((f) => `features/${f}/index.js`)]);
  for (const file of all) {
    for (const [, to] of readFileSync(join(folder, file), "utf8").matchAll(IMPORT)) all.add(posix.join(posix.dirname(file), to));
  }
  return [...all];
}

/**
 * The page with a line for each of them, right before the app's own script:
 * further up they would stand in the way of the first words (opening.js).
 */
export function named(page, list) {
  const lines = list.map((f) => `<link rel="modulepreload" href="${f}">`).join("\n");
  const app = '<script type="module" src="app.js">';
  if (!page.includes(app)) throw new Error(`index.html: ${app} not found`);
  return page.replace(app, () => `${lines}\n${app}`);
}
