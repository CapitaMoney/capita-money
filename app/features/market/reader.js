// SPDX-License-Identifier: AGPL-3.0-only
// Bought books and PDFs to read (task 2.92, ADR 0188), loaded with the first
// of them. A stranger's file never gets here: the module in its worker
// (goods.js `reading`, crates/capita-formats) checks it and answers with
// pages it wrote itself, or with the dots of a page.
//
// A book stands in a closed-off frame all the same: no script, no address,
// no form (`sandbox`), and nothing from outside (its own content policy).
// The frame may be looked into from here (`allow-same-origin`), so that the
// app can say where somebody stopped; without scripts nobody in it can look
// out. A PDF is a picture on a canvas, with its words below.
import { reading } from "./goods.js";

const ZOOMS = [1, 1.5, 2, 3, 4];
const POLICY = "default-src 'none'; img-src blob:; style-src 'unsafe-inline'";
// The frame takes no style from the app: dress() hands it the colours of the design (measures.css, ADR 0185).
const COLOURS = ["--sheet", "--sheet-text", "--always-light"];
const STYLE = `html{background:var(--sheet);color:var(--sheet-text);-webkit-text-size-adjust:none;text-size-adjust:none}
body{margin:0;padding:1em 1.1em 3em;font-family:Georgia,"Noto Serif",serif;line-height:1.55;overflow-wrap:break-word}
img{max-width:100%;max-height:92vh;height:auto;background:var(--always-light)}pre{white-space:pre-wrap}figure{margin:1em 0}td,th{padding:.2em .5em;text-align:start;vertical-align:top}h1,h2,h3{line-height:1.25}`;
const RIGHT_TO_LEFT = /^(ar|arc|ckb|dv|fa|he|iw|ps|sd|ug|ur|yi)(-|$)/i;
/** A bank card is 53.98 mm high everywhere (ISO 7810): it measures the screen. */
const CARD = 53.98, INCH = 25.4;
/** How often it is noted where somebody is. */
const NOTE = 1000;
/** A place is one whole number: the page, and how far down in thousandths. */
const placeOf = (nr, share = 0) => nr * 1000 + Math.min(999, Math.round(share * 1000));

/** `label`: the title; `lang`: its language, as the seller says; `store`: keeps how large a dot of this screen is. */
export async function reader(L, t, blob, { label, lang = "", store = null, signal = null, place = 0, setPlace = () => {} }) {
  if (signal?.aborted) throw Object.assign(new Error("left"), { code: "aborted" });
  const file = reading(blob);
  // Whoever leaves meanwhile does not leave a worker behind.
  signal?.addEventListener("abort", () => file.close(), { once: true });
  let opened;
  try { opened = await file.open(); } catch (e) { file.close(); throw e; }
  const part = opened.book ? book : leaves;
  const { el, close } = part(L, t, { ...opened, file, label, lang, place: Math.max(0, place), setPlace, get: (k) => store?.get(k) ?? null, set: (k, v) => store?.set(k, v) });
  return { el, player: null, close() { close(); file.close(); el.replaceChildren(); el.remove(); } };
}

const button = (L, text, run, name = "") => {
  const b = L.make("button", { type: "button", className: "btn small", textContent: text });
  if (name) b.setAttribute("aria-label", name);
  b.addEventListener("click", run);
  return b;
};
const press = (b, yes) => b.setAttribute("aria-pressed", String(yes));

// ------------------------------------------------------------ a book

/** The document of the frame. `html` is our own (crates/capita-formats, book.rs), and holds no word of a stranger but as letters. */
export function pageOf(html, { lang, rtl, urlOf }) {
  const code = /^[A-Za-z]{2,3}(-[A-Za-z0-9]{1,8})*$/.test(lang ?? "") ? lang : "";
  const dir = (code ? RIGHT_TO_LEFT.test(code) : rtl) ? "rtl" : "ltr";
  const shown = html.replace(/<img data-n="(\d+)"/g, (_, n) => `<img src="${urlOf(Number(n))}"`);
  return `<!doctype html><html lang="${code}" dir="${dir}"><head><meta charset="utf-8"><meta http-equiv="Content-Security-Policy" content="${POLICY}"><style>${STYLE}</style></head><body>${shown}</body></html>`;
}

function book(L, t, { book: b, parts, pictures, label, lang, place, setPlace }) {
  const urls = new Map(), urlOf = (n) => { if (!urls.has(n)) urls.set(n, URL.createObjectURL(pictures[n])); return urls.get(n); };
  const el = L.el("div"), hold = L.el("div"), where = L.el("p", "fine");
  where.setAttribute("role", "status");
  let nr = Math.min(parts.length - 1, Math.floor(place / 1000)), frame = null, noted = place;
  const inside = () => frame?.contentDocument;
  const scroller = () => inside()?.scrollingElement;
  const share = () => { const s = scroller(), way = s ? s.scrollHeight - s.clientHeight : 0; return way > 0 ? s.scrollTop / way : 0; };
  /** Light or dark and as large as the rest of the app: both are set above every screen. */
  function dress() {
    const html = inside()?.documentElement;
    if (!html) return;
    const at = share(), seen = frame.offsetHeight > 0;
    const look = getComputedStyle(el);
    html.style.colorScheme = look.colorScheme;
    for (const c of COLOURS) html.style.setProperty(c, look.getPropertyValue(c));
    html.style.fontSize = getComputedStyle(document.documentElement).fontSize;
    const s = scroller();
    if (seen) s.scrollTop = at * (s.scrollHeight - s.clientHeight);
  }
  let there = false; // the page stands in the frame
  /** To a page: from its beginning, `down` a share of it, or at a place of the contents. */
  function go(to, { down = 0, mark = null } = {}) {
    nr = to;
    there = false;
    // A frame of its own for each page: a changed one would be a step for the back button.
    const now = L.make("iframe", { className: "page" });
    now.setAttribute("sandbox", "allow-same-origin");
    now.title = label;
    now.srcdoc = pageOf(parts[nr], { lang: b.lang ?? lang, rtl: b.rtl, urlOf });
    now.addEventListener("load", () => {
      if (frame !== now) return;
      dress();
      const s = scroller(), target = mark === null ? null : inside().getElementById(`m${mark}`);
      if (s) s.scrollTop = target ? s.scrollTop + target.getBoundingClientRect().top : down * (s.scrollHeight - s.clientHeight);
      there = true;
    });
    frame = now;
    hold.replaceChildren(now);
    where.textContent = t("Part {n} of {all}", { n: nr + 1, all: parts.length });
    back.disabled = nr === 0;
    on.disabled = nr === parts.length - 1;
  }
  function note() {
    // A screen that is left is hidden first, and then the page stands at its top.
    if (!there || !scroller() || !frame.offsetHeight) return;
    const at = share(), over = nr === parts.length - 1 && at > 0.995, now = over ? 0 : placeOf(nr, at);
    if (now !== noted) setPlace(noted = now);
  }
  const back = button(L, t("Before"), () => go(nr - 1)), on = button(L, t("Next"), () => go(nr + 1));

  const list = L.make("select", { className: "field small" });
  list.setAttribute("aria-label", t("Contents"));
  list.append(new Option(t("Contents"), ""), ...b.contents.map((c, i) => new Option(`${"\u2003".repeat(c.depth)}${c.title}`, String(i))));
  list.hidden = !b.contents.length;
  list.addEventListener("change", () => {
    const c = b.contents[Number(list.value)];
    if (list.value !== "" && c) go(c.part, { mark: c.mark });
    list.value = "";
  });
  const turn = L.el("div", "playing turn");
  turn.append(back, on);
  turn.hidden = parts.length < 2;
  el.append(...[b.author && L.el("p", "sub", b.author), list, hold, turn, where, b.leftOut && L.el("p", "fine", t("Some pictures, sounds or films of this book are not shown here. A saved copy has them."))].filter(Boolean));
  go(nr, { down: (place % 1000) / 1000 });
  // No listener in the frame: without scripts, some browsers do not call it.
  const clock = setInterval(note, NOTE), looks = new MutationObserver(dress);
  looks.observe(document.documentElement, { attributes: true });
  return {
    el,
    close() {
      note();
      clearInterval(clock);
      looks.disconnect();
      frame = null;
      for (const u of urls.values()) URL.revokeObjectURL(u);
    },
  };
}

// ------------------------------------------------------------ a PDF

function leaves(L, t, { leaves: sizes, file, label, lang, place, setPlace, get, set }) {
  const el = L.el("div"), box = L.el("div", "leaf"), canvas = L.make("canvas"), where = L.el("p", "fine"), words = L.el("p", "long");
  where.setAttribute("role", "status");
  canvas.setAttribute("role", "img");
  words.lang = lang;
  box.append(canvas);
  let nr = Math.min(sizes.length - 1, Math.floor(place / 1000)), zoom = 0, real = false, closed = false;
  /** Dots of this window in a millimetre, once somebody has measured them. */
  let ruler = Number(get("ruler")) || null;

  /** How wide the page stands on the screen. */
  const wide = () => (real && ruler ? (sizes[nr].wide / 72) * INCH * ruler : box.clientWidth * ZOOMS[zoom]);
  let drawn = "", busy = false;
  async function draw() {
    if (busy || closed || !box.clientWidth) return;
    busy = true;
    try {
      // Whoever turns pages fast sees the last one, not all between.
      for (;;) {
        const now = nr, css = wide(), key = `${now} ${css}`;
        if (key === drawn || closed) break;
        const name = t("Page {n} of {all}", { n: now + 1, all: sizes.length });
        // At once as large as it will be; the sharp page comes a moment later.
        canvas.style.width = `${css}px`;
        canvas.style.aspectRatio = `${sizes[now].wide} / ${sizes[now].high}`;
        if (canvas.dataset.nr !== String(now)) { canvas.width = canvas.height = 1; canvas.dataset.nr = String(now); words.textContent = ""; }
        reach(css);
        where.textContent = `${name} · ${t("One moment …")}`;
        try {
          const got = await file.leaf(now, Math.max(1, Math.ceil(css * (globalThis.devicePixelRatio || 1))));
          if (closed) return;
          drawn = key;
          if (now !== nr) continue;
          [canvas.width, canvas.height] = [got.wide, got.high];
          canvas.getContext("2d").putImageData(new ImageData(new Uint8ClampedArray(got.dots.buffer, got.dots.byteOffset, got.dots.length), got.wide, got.high), 0, 0);
          canvas.setAttribute("aria-label", `${label}, ${name}`);
          words.textContent = got.words ?? t("There are no words on this page, or nobody can tell them.");
          where.textContent = name;
          // Not before it stands there: a page that ends the app would be opened again and again.
          setPlace(placeOf(now));
        } catch (e) {
          if (closed) return;
          drawn = key;
          if (now === nr) where.textContent = `${name} · ${L.plain(e) ?? ""}`;
        }
      }
    } finally { busy = false; }
  }
  /** What can be moved sideways has to be reached with the keyboard too. */
  function reach(css) {
    if (css > box.clientWidth + 1) { box.tabIndex = 0; box.setAttribute("role", "group"); box.setAttribute("aria-label", label); } else { box.removeAttribute("tabindex"); box.removeAttribute("role"); box.removeAttribute("aria-label"); }
  }
  function show() {
    page.value = String(nr + 1);
    back.disabled = nr === 0;
    on.disabled = nr === sizes.length - 1;
    less.disabled = !real && zoom === 0;
    more.disabled = !real && zoom === ZOOMS.length - 1;
    press(size, real);
    again.hidden = !real || !measure.hidden;
    draw();
  }
  function go(to) {
    nr = Math.min(sizes.length - 1, Math.max(0, to));
    box.scrollTop = 0;
    show();
  }
  const back = button(L, t("Before"), () => go(nr - 1)), on = button(L, t("Next"), () => go(nr + 1));
  const page = L.make("input", { type: "number", min: 1, max: sizes.length, inputMode: "numeric", className: "field small nr" });
  page.setAttribute("aria-label", t("Page"));
  page.addEventListener("change", () => { const n = Math.round(Number(page.value)); if (n >= 1) go(n - 1); else show(); });
  const zoomed = (by) => () => {
    if (real) [real, zoom] = [false, 0];
    else zoom = Math.min(ZOOMS.length - 1, Math.max(0, zoom + by));
    measure.hidden = true;
    show();
  };
  const less = button(L, "−", zoomed(-1), t("Smaller")), more = button(L, "+", zoomed(1), t("Larger"));

  // True size: how large a dot is, no browser says; a bank card does.
  const slide = L.make("input", { type: "range", min: "2", max: "14", step: "0.02" }), card = L.el("div", "card-lines"), measure = L.el("div");
  slide.setAttribute("aria-label", t("How far apart the lines are"));
  const lines = () => { card.style.height = `${CARD * Number(slide.value)}px`; };
  slide.addEventListener("input", lines);
  measure.append(
    L.el("p", "", t("Lay a bank card flat on the screen, its long side across. Move the slider until the two lines touch its upper and its lower edge.")),
    card, slide,
    button(L, t("The lines fit"), () => { ruler = Number(slide.value); set("ruler", String(ruler)); measure.hidden = true; show(); }),
  );
  measure.hidden = true;
  function ask() {
    slide.value = String(ruler ?? (matchMedia("(pointer: coarse)").matches ? 6 : 96 / INCH));
    lines();
    measure.hidden = false;
    show();
  }
  const size = button(L, t("True size"), () => {
    real = !real;
    if (real && !ruler) return ask();
    measure.hidden = true;
    show();
  });
  const again = button(L, t("Measure the screen again"), ask);

  const tools = L.el("div", "playing"), turn = L.el("div", "playing turn"), more2 = L.make("details"), told = L.el("summary", "", t("The words of this page"));
  tools.append(less, more, size);
  turn.append(back, page, on);
  turn.hidden = sizes.length < 2;
  more2.append(told, words);
  el.append(tools, measure, again, box, turn, where, more2);
  show();
  // Tells when the page has come onto the screen, and when the phone is turned.
  // Drawn in the next frame: drawing changes the height, and a browser calls that a loop.
  const width = new ResizeObserver(() => { requestAnimationFrame(() => { if (!closed) draw(); }); });
  width.observe(box);
  return { el, close() { closed = true; width.disconnect(); } };
}
