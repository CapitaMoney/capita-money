// SPDX-License-Identifier: AGPL-3.0-only
// Packs and signs the texts (texts/<book>/<lang>/NN-<page>.md) into content
// packages (ADR 0041): content/<book>.<lang>.json and each page under its
// SHA-256. A book whose pages did not change keeps its package and version;
// a changed one gets version + 1 and a new signature. Pages no package names
// any more are removed. Run: npm run content
// The publisher's secret key: CAPITA_CONTENT_KEY=<file>, default
// ~/.config/capita/content-publisher.pem (PKCS#8, Ed25519). It never enters
// the repository; its public half must be in content.publishers.
//
// Several people sign (content.needed, ADR 0102): the first runs this, commits;
// each further one reads the texts, then: npm run content -- --sign
// That changes no text and no version, it only adds their signature.
import { execFileSync } from "node:child_process";
import { readFileSync, writeFileSync, readdirSync, existsSync, rmSync, mkdirSync } from "node:fs";
import { createHash, createPrivateKey, createPublicKey, sign } from "node:crypto";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { homedir } from "node:os";
import { parse, words } from "../core/md.js";
import { RULES, TAG, LANG, checkManifest, counting, packageText } from "../core/content.js";

const here = join(dirname(fileURLToPath(import.meta.url)), "..");
export const TEXTS = join(here, "texts");
export const OUT = join(here, "content");
const FILE = /^\d{2}-([a-z][a-z0-9-]*)\.md$/;
const dirs = (d) => readdirSync(d, { withFileTypes: true }).filter((e) => e.isDirectory()).map((e) => e.name).sort();

/** The books in texts/ as { book, lang, pages: [{ id, title, sha256, bytes, data }] }. */
export function books(texts = TEXTS) {
  const out = [];
  for (const book of dirs(texts)) {
    for (const lang of dirs(join(texts, book))) {
      if (!LANG.test(lang)) throw new Error(`texts/${book}/${lang}: not a language code`);
      const pages = readdirSync(join(texts, book, lang)).filter((f) => f.endsWith(".md")).sort().map((f) => {
        const m = FILE.exec(f);
        if (!m) throw new Error(`texts/${book}/${lang}/${f}: name it NN-<page>.md`);
        const data = readFileSync(join(texts, book, lang, f));
        const head = parse(data.toString("utf8")).find((b) => b.t === "h");
        if (!head) throw new Error(`texts/${book}/${lang}/${f}: no heading for the title`);
        return { id: m[1], title: words(head.kids), sha256: createHash("sha256").update(data).digest("hex"), bytes: data.length, data };
      });
      out.push({ book, lang, pages });
    }
  }
  return out;
}

/** The manifest's page list as the package holds it. */
export const entries = (pages) => pages.map(({ id, title, sha256, bytes }) => ({ id, title, sha256, bytes }));

/** The package of a book in content/, or null: { manifest (object), env }. Not checked here – tests do. */
export function packed(book, lang, out = OUT) {
  const f = join(out, `${book}.${lang}.json`);
  if (!existsSync(f)) return null;
  const env = JSON.parse(readFileSync(f, "utf8"));
  return { manifest: JSON.parse(env.manifest), env };
}

/** The version of a package in the last commit; 0: none yet. */
function published(name) {
  try {
    const text = execFileSync("git", ["show", `HEAD:./${name}`], { cwd: OUT, encoding: "utf8", stdio: ["ignore", "pipe", "ignore"] });
    return JSON.parse(JSON.parse(text).manifest).version;
  } catch { return 0; }
}

async function main() {
  const adding = process.argv.includes("--sign");
  const keyFile = process.env.CAPITA_CONTENT_KEY ?? join(homedir(), ".config", "capita", "content-publisher.pem");
  let secret = null;
  const key = () => {
    secret ??= createPrivateKey(readFileSync(keyFile));
    const pub = Buffer.from(createPublicKey(secret).export({ format: "jwk" }).x, "base64url").toString("hex");
    if (!RULES.publishers.includes(pub)) throw new Error(`${keyFile}: its key ${pub} is not in content.publishers`);
    return pub;
  };
  const signature = (manifest) => ({ key: key(), sig: sign(null, Buffer.from(TAG + manifest, "utf8"), secret).toString("hex") });
  const told = (list) => `${list.length} of ${RULES.needed} signatures needed`;
  if (adding) {
    for (const b of books()) {
      const name = `${b.book}.${b.lang}.json`, old = packed(b.book, b.lang);
      // Only what this person has here to read is signed.
      if (!old) throw new Error(`${name}: not packed yet`);
      checkManifest(old.manifest, b.book, b.lang);
      if (old.env.manifest !== JSON.stringify(old.manifest)) throw new Error(`${name}: holds more than it shows: nothing signed`);
      // A version far ahead would shut out every later one.
      const last = published(name);
      if (old.manifest.version > last + 1) throw new Error(`${name}: version ${old.manifest.version} after ${last}: nothing signed`);
      if (JSON.stringify(old.manifest.pages) !== JSON.stringify(entries(b.pages))) throw new Error(`${name} does not fit texts/${b.book}/${b.lang}: nothing signed`);
      const have = await counting(old.env), mine = signature(old.env.manifest);
      const all = have.some((s) => s.key === mine.key) ? have : [...have, mine];
      writeFileSync(join(OUT, name), packageText(old.env.manifest, all, 1) + "\n");
      console.log(`${name}: book ${b.book}, ${b.lang}, version ${old.manifest.version}, ${b.pages.length} pages: ${told(all)}`);
    }
    return;
  }
  mkdirSync(OUT, { recursive: true });
  const keep = new Set();
  for (const b of books()) {
    const name = `${b.book}.${b.lang}.json`;
    keep.add(name);
    for (const p of b.pages) { keep.add(p.sha256); writeFileSync(join(OUT, p.sha256), p.data); }
    const old = packed(b.book, b.lang);
    const pages = entries(b.pages);
    if (old && JSON.stringify(old.manifest.pages) === JSON.stringify(pages)) { console.log(`${name}: unchanged, version ${old.manifest.version}`); continue; }
    const m = { v: 1, book: b.book, lang: b.lang, version: (old?.manifest.version ?? 0) + 1, pages };
    checkManifest(m, b.book, b.lang);
    const manifest = JSON.stringify(m);
    const mine = signature(manifest);
    writeFileSync(join(OUT, name), packageText(manifest, [mine], 1) + "\n");
    console.log(`${name}: version ${m.version}, ${pages.length} pages, ${told([mine])}`);
  }
  // Dot files stay: .htaccess lets apps of other origins read a web space mirror (CORS).
  for (const f of readdirSync(OUT)) if (!keep.has(f) && !f.startsWith(".")) { rmSync(join(OUT, f)); console.log(`removed ${f}`); }
}

if (process.argv[1] === fileURLToPath(import.meta.url)) await main();
