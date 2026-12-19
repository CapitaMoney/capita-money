// SPDX-License-Identifier: AGPL-3.0-only
// Markdown for content pages (ADR 0041): a small part of Markdown, turned
// into a tree and then into elements with createElement and textContent
// only. Nothing a page says becomes HTML or script: "<b>" in a page is the
// four letters "<b>". Links lead to https:// addresses or to another page
// of the same book ("#page-id"); any other target leaves the words only.
//
// Blocks: "# ", "## ", "### " headings; paragraphs (lines until a blank
// line); "- " or "* " lists; "1. " lists; "> " quotes; ``` fenced code.
// Inline: **strong**, *em* or _em_, `code`, [words](target), "\" before a
// mark keeps the mark as a letter.

const MARKS = "\\`*_[]()#>-.!";

/** The target of [words](target): { href } for https://, { page } for "#id", else null. */
export function target(href) {
  if (/^https:\/\/[^\s"'<>]+$/.test(href)) return { href };
  const m = /^#([a-z][a-z0-9-]*)$/.exec(href);
  return m ? { page: m[1] } : null;
}

/** Inline marks of one block's text → strings and { t: "b" | "i" | "code" | "a", … }. */
export function inline(text) {
  const out = [];
  let buf = "";
  const flush = () => { if (buf) { out.push(buf); buf = ""; } };
  const word = (ch) => /[\p{L}\p{N}]/u.test(ch ?? "");
  for (let i = 0; i < text.length;) {
    const c = text[i];
    if (c === "\\" && MARKS.includes(text[i + 1] ?? "")) { buf += text[i + 1]; i += 2; continue; }
    if (c === "`") {
      const j = text.indexOf("`", i + 1);
      if (j > i + 1) { flush(); out.push({ t: "code", text: text.slice(i + 1, j) }); i = j + 1; continue; }
    }
    if (text.startsWith("**", i)) {
      const j = text.indexOf("**", i + 2);
      if (j > i + 2) { flush(); out.push({ t: "b", kids: inline(text.slice(i + 2, j)) }); i = j + 2; continue; }
    }
    // *em* anywhere; _em_ only at word edges, so snake_case stays as it is.
    if ((c === "*" || (c === "_" && !word(text[i - 1]))) && text[i + 1] && text[i + 1] !== " " && text[i + 1] !== c) {
      let j = text.indexOf(c, i + 1);
      while (j > 0 && c === "_" && word(text[j + 1])) j = text.indexOf(c, j + 1);
      if (j > i + 1 && text[j - 1] !== " ") { flush(); out.push({ t: "i", kids: inline(text.slice(i + 1, j)) }); i = j + 1; continue; }
    }
    if (c === "[") {
      const m = /^\[([^\]]+)\]\(([^)\s]+)\)/.exec(text.slice(i));
      if (m) {
        flush();
        const to = target(m[2]);
        if (to) out.push({ t: "a", ...to, kids: inline(m[1]) });
        else out.push(...inline(m[1]));
        i += m[0].length;
        continue;
      }
    }
    buf += c;
    i++;
  }
  flush();
  return out;
}

/** A page's Markdown → blocks: { t: "h", level 1–3 | "p" | "quote", kids }, { t: "ul" | "ol", items }, { t: "pre", text }. */
export function parse(md) {
  const lines = String(md).replace(/\r\n?/g, "\n").split("\n");
  const out = [];
  let para = null; // { t, lines } being gathered: "p" or "quote"
  let list = null;
  const end = () => {
    if (para) out.push({ t: para.t, kids: inline(para.lines.join(" ")) });
    if (list) out.push(list);
    para = list = null;
  };
  for (let i = 0; i < lines.length; i++) {
    const line = lines[i];
    const t = line.trim();
    if (t.startsWith("```")) {
      end();
      const code = [];
      for (i++; i < lines.length && !lines[i].trim().startsWith("```"); i++) code.push(lines[i]);
      out.push({ t: "pre", text: code.join("\n") });
      continue;
    }
    if (!t) { end(); continue; }
    const h = /^(#{1,3})\s+(.*)$/.exec(t);
    if (h) { end(); out.push({ t: "h", level: h[1].length, kids: inline(h[2].replace(/\s+#+$/, "")) }); continue; }
    const li = /^([-*]|\d{1,3}\.)\s+(.*)$/.exec(t);
    if (li) {
      const kind = /\d/.test(li[1]) ? "ol" : "ul";
      if (para || (list && list.t !== kind)) end();
      list ??= { t: kind, items: [] };
      list.items.push(inline(li[2]));
      continue;
    }
    const q = /^>\s?(.*)$/.exec(t);
    const kind = q ? "quote" : "p";
    if (list && !q && /^\s/.test(line)) { // an item's next line
      const last = list.items.at(-1);
      list.items[list.items.length - 1] = [...last, " ", ...inline(t)];
      continue;
    }
    if (list || (para && para.t !== kind)) end();
    para ??= { t: kind, lines: [] };
    para.lines.push(q ? q[1] : t);
  }
  end();
  return out;
}

/** The words of inline parts, marks left out: a page's title, a link's label. */
export const words = (kids) => kids.map((k) => (typeof k === "string" ? k : k.text ?? words(k.kids))).join("");

const TAG = { p: "p", quote: "blockquote", ul: "ul", ol: "ol", pre: "pre", b: "strong", i: "em", code: "code" };

/**
 * Puts the page `md` into `el` (emptied first). `onPage(id)` is called when
 * a link to another page of the book is tapped. A first "# " heading is the
 * page's title, which the screen shows: left out unless `title`. `doc` is
 * the document.
 */
export function render(el, md, onPage = () => {}, { title = false, doc = globalThis.document } = {}) {
  const make = (tag, cls) => { const e = doc.createElement(tag); if (cls) e.className = cls; return e; };
  const kidsInto = (into, kids) => {
    for (const k of kids) {
      if (typeof k === "string") { into.append(doc.createTextNode(k)); continue; }
      if (k.t === "code") { const c = make("code"); c.textContent = k.text; into.append(c); continue; }
      if (k.t === "a") {
        const a = make("a");
        if (k.href) { a.href = k.href; a.target = "_blank"; a.rel = "noopener noreferrer"; }
        else { a.href = `#${k.page}`; a.addEventListener("click", (e) => { e.preventDefault(); onPage(k.page); }); }
        kidsInto(a, k.kids);
        into.append(a);
        continue;
      }
      const e = make(TAG[k.t]);
      kidsInto(e, k.kids);
      into.append(e);
    }
  };
  el.replaceChildren();
  const blocks = parse(md);
  if (!title && blocks[0]?.t === "h" && blocks[0].level === 1) blocks.shift();
  for (const b of blocks) {
    if (b.t === "h") { const e = make(`h${b.level + 2}`); kidsInto(e, b.kids); el.append(e); continue; }
    if (b.t === "pre") { const e = make("pre"); e.textContent = b.text; el.append(e); continue; }
    if (b.t === "ul" || b.t === "ol") {
      const e = make(TAG[b.t]);
      for (const item of b.items) { const li = make("li"); kidsInto(li, item); e.append(li); }
      el.append(e);
      continue;
    }
    const e = make(TAG[b.t]);
    kidsInto(e, b.kids);
    el.append(e);
  }
}
