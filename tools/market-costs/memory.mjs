// SPDX-License-Identifier: AGPL-3.0-only
// How much memory the goods module takes for large files (ADR 0190): what a
// phone needs to look at a bought film, and to make ready and draw a PDF page
// with a large picture. Needs the module: app/scripts/build-goods-wasm.sh
//   node tools/market-costs/memory.mjs [film.mp4 …]
import { existsSync, readFileSync } from "node:fs";
import { basename } from "node:path";
import { deflateSync } from "node:zlib";
import { run } from "../../app/features/market/goods.js";
import { RULES } from "../../app/features/market/rules.js";
import { MAX_WORK } from "../../app/features/market/upload.js";

const built = new URL("../../app/features/market/goods-module_bg.wasm", import.meta.url);
if (!existsSync(built)) { console.error("no module: app/scripts/build-goods-wasm.sh makes it"); process.exit(1); }
const code = await WebAssembly.compile(readFileSync(built));
const MB = 1e6, enc = new TextEncoder();
const rules = { ...RULES.formats, file_bytes: MAX_WORK, sample_bytes: RULES.sampleBytes };

/** One file through the module of a new worker, as the app does it: a module of its own each time. */
async function step(name, w, head, files) {
  const begun = performance.now();
  let said, out = [];
  try {
    const answer = run(w, head, files);
    said = answer.head.refused ? `refused: ${answer.head.refused.code}` : "ok";
    out = answer.files;
  } catch (e) { said = `stopped: ${e.message}`; }
  const row = [name, `${Math.round(files.reduce((n, f) => n + f.length, 0) / MB)} MB`, said, `${((performance.now() - begun) / 1000).toFixed(1)} s`, `${Math.round(w.memory.buffer.byteLength / MB)} MB`];
  console.log(`| ${row.join(" | ")} |`);
  return out;
}
// The glue keeps its module: another address, another module.
let count = 0;
const fresh = async () => (await import(`../../app/features/market/goods-module.js?${count++}`)).default({ module_or_path: code });

/** A PDF of one page that is one picture of `wide` × `high` dots, in grey or colour. */
function pdf(wide, high, colour) {
  const dots = deflateSync(Buffer.alloc(wide * high * (colour ? 3 : 1), 90));
  const page = "q 595 0 0 842 0 0 cm /P Do Q";
  const parts = [
    "<</Type/Catalog/Pages 2 0 R>>", "<</Type/Pages/Kids[3 0 R]/Count 1>>",
    "<</Type/Page/Parent 2 0 R/MediaBox[0 0 595 842]/Resources<</XObject<</P 5 0 R>>>>/Contents 4 0 R>>",
    `<</Length ${page.length}>>stream\n${page}\nendstream`,
    [`<</Type/XObject/Subtype/Image/Width ${wide}/Height ${high}/ColorSpace/Device${colour ? "RGB" : "Gray"}/BitsPerComponent 8/Filter/FlateDecode/Length ${dots.length}>>stream\n`, dots, "\nendstream"],
  ];
  const out = [Buffer.from("%PDF-1.4\n")], at = [];
  let length = out[0].length;
  const add = (b) => { const c = Buffer.from(b); out.push(c); length += c.length; };
  parts.forEach((p, i) => { at.push(length); add(`${i + 1} 0 obj`); for (const q of [p].flat()) add(q); add("endobj\n"); });
  const table = length;
  add(`xref\n0 6\n0000000000 65535 f \n${at.map((n) => `${String(n).padStart(10, "0")} 00000 n \n`).join("")}trailer<</Size 6/Root 1 0 R>>\nstartxref\n${table}\n%%EOF`);
  return new Uint8Array(Buffer.concat(out));
}

console.log("| what | file | answer | time here | memory of the module |\n|---|--:|---|--:|--:|");
for (const path of process.argv.slice(2)) {
  const film = new Uint8Array(readFileSync(path)), name = basename(path);
  const made = await step(`${name}, made ready by the seller`, await fresh(), { op: "ready", name, rules }, [film]);
  if (made.length) await step("– the question before the buyer sees it", await fresh(), { op: "inside" }, [made[0]]);
}
for (const [wide, high, colour] of [[2480, 3508, true], [4960, 7016, true], [9000, 9000, false], [11_000, 11_000, true]]) {
  const name = `PDF, one picture of ${Math.round((wide * high) / MB)} million dots`;
  const made = await step(`${name}, made ready by the seller`, await fresh(), { op: "ready", name: "sheet.pdf", rules }, [pdf(wide, high, colour)]);
  if (!made.length) continue;
  const w = await fresh();
  await step(`– the first one opened by the buyer`, w, { op: "read" }, [made[0]]);
  await step(`– its page drawn, 1,080 dots wide`, w, { op: "leaf", nr: 0, wide: 1080 }, []);
}
