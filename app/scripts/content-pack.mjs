// SPDX-License-Identifier: AGPL-3.0-only
// Packs and signs the texts (texts/<book>/<lang>/NN-<page>.md) into content
// packages (ADR 0041): content/<book>.<lang>.json and each page under its
// SHA-256. A book whose pages did not change keeps its package and version;
// a changed one gets version + 1 and a new signature. Pages no package names
// any more are removed. Run: npm run content
// The publisher's secret key: CAPITA_CONTENT_KEY=<file>, default
// ~/.config/capita/content-publisher.pem (PKCS#8, Ed25519). It never enters
// the repository; its public half must be in content.publishers.
import { readFileSync, writeFileSync, readdirSync, existsSync, rmSync, mkdirSync } from "node:fs";
import { createHash, createPrivateKey, createPublicKey, sign } from "node:crypto";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { homedir } from "node:os";
import { parse, words } from "../core/md.js";
import { RULES, TAG, LANG, checkManifest } from "../core/content.js";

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

function main() {
  const keyFile = process.env.CAPITA_CONTENT_KEY ?? join(homedir(), ".config", "capita", "content-publisher.pem");
  let secret = null;
  const key = () => {
    secret ??= createPrivateKey(readFileSync(keyFile));
    const pub = Buffer.from(createPublicKey(secret).export({ format: "jwk" }).x, "base64url").toString("hex");
    if (!RULES.publishers.includes(pub)) throw new Error(`${keyFile}: its key ${pub} is not in content.publishers`);
    return pub;
  };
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
    const pub = key();
    const sig = sign(null, Buffer.from(TAG + manifest, "utf8"), secret).toString("hex");
    writeFileSync(join(OUT, name), JSON.stringify({ manifest, key: pub, sig }, null, 1) + "\n");
    console.log(`${name}: version ${m.version}, ${pages.length} pages, signed`);
  }
  // Dot files stay: .htaccess lets apps of other origins read a web space mirror (CORS).
  for (const f of readdirSync(OUT)) if (!keep.has(f) && !f.startsWith(".")) { rmSync(join(OUT, f)); console.log(`removed ${f}`); }
}

if (process.argv[1] === fileURLToPath(import.meta.url)) main();
