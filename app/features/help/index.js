// SPDX-License-Identifier: AGPL-3.0-only
// Help: the book "help" from the content packages (ADR 0041) – signed
// Markdown fetched from any mirror when the screen opens, kept on the
// device, shown without HTML (core/content.js, core/md.js). The texts live
// in texts/help/<lang>/; the app's language first (core.words.lang, which
// follows the phone), else English.
export const manifest = Object.freeze({
  id: "help",
  title: "Help",
  screens: [{ id: "help", account: "any" }, { id: "help-page", account: "any" }],
  room: "you",
  entries: [{ room: "you", label: "Help", go: "help" }],
  parts: ["welcome.end"],
  rules: ["content"],
  uses: ["go", "words", "content"],
  events: {},
  styles: ["help.css"],
});

export const html = `
  <section class="screen" data-screen="help">
    <button class="back" data-back aria-label="Back">‹</button>
    <h2>Help</h2>
    <ul class="list help-pages" id="help-pages"></ul>
    <p class="sub" id="help-state"></p>
  </section>
  <section class="screen" data-screen="help-page">
    <button class="back" data-back aria-label="Back">‹</button>
    <h2 id="help-title"></h2>
    <article class="md" id="help-text"></article>
    <p class="sub" id="help-page-state"></p>
  </section>`;

export const parts = {
  "welcome.end": `
    <button class="link fine" data-go="help">How it works</button>`,
};

/** The languages to ask for, the app's first: ["de", "en"]. */
export const languages = (phone) => [...new Set([String(phone ?? "").slice(0, 2).toLowerCase(), "en"])].filter((l) => /^[a-z]{2}$/.test(l));

export function install(core) {
  const { go, words: W, content } = core;
  const t = W.t;
  const $ = (sel) => document.querySelector(sel);
  let book = null; // the manifest shown
  let page = null; // the page id shown

  /** The book, asked from the mirrors again when `fresh` (each time Help opens). */
  async function load(fresh) {
    if (book && !fresh) return book;
    for (const lang of languages(W.lang)) {
      book = await content.book("help", lang).catch(() => null);
      if (book) break;
    }
    return book;
  }
  async function open() {
    $("#help-state").textContent = t("Loading …");
    await load(true);
    const list = $("#help-pages");
    list.replaceChildren();
    $("#help-state").textContent = book ? "" : t("Help cannot be reached now. It comes from the web or from another member's copy once you are online.");
    for (const p of book?.pages ?? []) {
      const li = document.createElement("li");
      const b = document.createElement("button");
      b.className = "link";
      b.textContent = W.fill(p.title);
      b.addEventListener("click", () => show(p.id));
      li.append(b);
      list.append(li);
    }
  }
  /** Shows page `id`; a link inside a page opens the next one on the same screen. */
  function show(id) {
    page = id;
    if (location.hash === "#help-page") reading(); else go("help-page");
  }
  async function reading() {
    const text = $("#help-text");
    text.replaceChildren();
    $("#help-title").textContent = t("Help");
    $("#help-page-state").textContent = t("Loading …");
    await load(false);
    const p = book?.pages.find((x) => x.id === (page ?? book.pages[0].id));
    if (!p) { $("#help-page-state").textContent = t("This page cannot be reached now."); return; }
    $("#help-title").textContent = W.fill(p.title);
    try {
      content.render(text, await content.page(p), show);
      $("#help-page-state").textContent = "";
    } catch (e) {
      $("#help-page-state").textContent = t(e.message);
    }
  }

  return { render: { help: open, "help-page": reading } };
}
