// SPDX-License-Identifier: AGPL-3.0-only
// What is wrong with the screen that is open, as a person with other eyes,
// hands or devices would find it. Runs inside the page (check.mjs puts it
// there); every check answers a list of plain sentences.

/** Runs before the app: remembers what listens to a click. */
export const BEFORE = `(() => {
  const clicks = (window.__clicks = new WeakSet());
  const add = EventTarget.prototype.addEventListener;
  EventTarget.prototype.addEventListener = function (type, ...rest) {
    if (type === "click" && this instanceof Element) clicks.add(this);
    return add.call(this, type, ...rest);
  };
})()`;

export function tools() {
  const OWN = "button,a[href],input,select,textarea,summary,label,video,audio";
  // The bar on top, the open screen, on a wide one the list beside it, and the rooms.
  const roots = () => [...document.querySelectorAll(".kopf,.screen.on,.screen.beside,.raeume")].filter((e) => getComputedStyle(e).display !== "none");
  const bar = (e) => e.closest(".kopf,.raeume,.screen");
  const seen = (e) => e.getClientRects().length > 0 && e.checkVisibility() && getComputedStyle(e).visibility !== "hidden" && !e.closest("svg *");
  const all = (sel) => roots().flatMap((r) => [...r.querySelectorAll(sel)]).filter(seen);
  const name = (e) => `${e.tagName.toLowerCase()}${e.id ? `#${e.id}` : ""} "${(e.getAttribute("aria-label") ?? e.textContent ?? "").replace(/\s+/g, " ").trim().slice(0, 40)}"`;
  const scrolls = (e) => { for (let p = e.parentElement; p && p !== document.body; p = p.parentElement) if (getComputedStyle(p).overflowX !== "visible") return true; return false; };
  /** Not scrolled away inside a box of the screen that scrolls by itself (the numbers of a wheel). */
  const inView = (e, r) => { for (let p = e; p && !p.matches(".screen,.kopf,.raeume"); p = p.parentElement) if (getComputedStyle(p).overflowY !== "visible") { const b = p.getBoundingClientRect(), y = (r.top + r.bottom) / 2; if (y < b.top || y > b.bottom) return false; } return true; };
  /** The pieces of text on the screen: { el, node, rects }. */
  const texts = () => roots().flatMap((root) => {
    const out = [], walk = document.createTreeWalker(root, 4);
    for (let n = walk.nextNode(); n; n = walk.nextNode()) {
      const el = n.parentElement;
      if (!n.data.trim() || !seen(el) || el.closest("svg,option,video,.qr,.ears")) continue;
      const range = document.createRange();
      range.selectNodeContents(n);
      const rects = [...range.getClientRects()].filter((r) => r.width > 1 && r.height > 1 && inView(el, r));
      if (rects.length) out.push({ el, node: n, rects });
    }
    return out;
  });

  /** Nothing sticks out, is cut off, lies on something else, or is too small to hit. */
  function layout() {
    const bad = [], wide = document.documentElement.clientWidth;
    const beyond = (e, r) => { const sheet = e.closest(".screen")?.getBoundingClientRect(); return !!sheet && (r.right > sheet.right + 1 || r.left < sheet.left - 1); };
    if (document.documentElement.scrollWidth > wide + 1) bad.push(`the page is wider than the window (${document.documentElement.scrollWidth} > ${wide})`);
    for (const e of all("*:not(.ears)")) {
      const r = e.getBoundingClientRect(), field = e.matches("input,select,textarea,button");
      if (r.width && (r.right > wide + 1 || r.left < -1 || (field && beyond(e, r))) && !scrolls(e)) bad.push(`sticks out: ${name(e)}`);
      if (e.matches("button,.btn,.amount,h1,h2,h3") && (e.scrollWidth > e.clientWidth + 2 || e.scrollHeight > e.clientHeight + 6) && e.clientWidth) bad.push(`cut off or running over: ${name(e)}`);
      if (e.matches("button,a[href],input,select,textarea,[role=button]") && !(e.matches("a") && getComputedStyle(e).display === "inline") && (r.width < 24 || r.height < 24) && !e.closest("label")) bad.push(`too small to hit (${Math.round(r.width)} × ${Math.round(r.height)}): ${name(e)}`);
    }
    const t = texts();
    for (let i = 0; i < t.length; i++) for (let j = i + 1; j < t.length; j++) {
      if (bar(t[i].el) !== bar(t[j].el)) continue; // a fixed bar lies over what scrolls
      const lies = t[i].rects.some((a) => t[j].rects.some((b) => Math.min(a.right, b.right) - Math.max(a.left, b.left) > 3 && Math.min(a.bottom, b.bottom) - Math.max(a.top, b.top) > Math.min(a.height, b.height) * 0.4));
      if (lies) bad.push(`lies on something else: ${name(t[i].el)} and ${name(t[j].el)}`);
    }
    return [...new Set(bad)];
  }

  /** What a click does, the keyboard and a screen reader can do too. */
  function hands() {
    const bad = [];
    for (const e of all("*")) {
      if (e.matches(OWN) || !(window.__clicks.has(e) || e.onclick || e.matches("[data-go],[data-back]"))) continue;
      if (e.closest(OWN) || e.querySelector("button")) continue; // a button in it does the same
      if (!e.matches("[role=button],[role=link],[role=option],[role=checkbox],[role=radio],[role=switch],[role=tab],[role=menuitem],[role=slider]")) bad.push(`nobody is told that it can be pressed: ${name(e)}`);
      else if (e.tabIndex < 0) bad.push(`the keyboard does not reach it: ${name(e)}`);
    }
    for (const e of all("[tabindex]")) if (e.tabIndex > 0) bad.push(`jumps the queue (tabindex ${e.tabIndex}): ${name(e)}`);
    if (!all("h1,h2").some((h) => h.closest(".screen"))) bad.push("no heading");
    if (!document.documentElement.lang) bad.push("the page does not say its language");
    const ids = [...document.querySelectorAll("[id]")].map((e) => e.id), twice = ids.find((id, i) => ids.indexOf(id) !== i);
    if (twice) bad.push(`two things are called #${twice}`);
    return [...new Set(bad)];
  }

  /** What Tab must reach on this screen, marked so that `where` knows it again. */
  function reachable() {
    const list = all("button,a[href],input,select,textarea,summary,[tabindex='0']").filter((e) => !e.disabled && !(e.type === "radio" && e.name && !e.checked));
    window.__tab = list;
    // The start: before everything.
    document.getElementById("__start")?.remove();
    const start = Object.assign(document.createElement("span"), { id: "__start", tabIndex: -1 });
    document.body.prepend(start);
    start.focus({ preventScroll: true });
    return list.length;
  }
  /** Which of them has the focus now: { i, seen, free, name }. */
  function where() {
    const e = document.activeElement, i = window.__tab.indexOf(e);
    if (!e || e === document.body) return { i: -1 };
    const ring = [null, "::before"].some((part) => { const c = getComputedStyle(e, part); return c.outlineStyle !== "none" && parseFloat(c.outlineWidth) >= 1; });
    const r = e.getBoundingClientRect();
    const [x, y] = [r.left + r.width / 2, r.top + Math.min(r.height / 2, 20)];
    const at = document.elementFromPoint(x, y);
    return { i, name: name(e), ring, free: !!at && (e.contains(at) || at.contains(e)) };
  }

  /** Every text with its colour, size and place on the whole page, for the contrast. */
  function colours() {
    const solid = (e) => { let o = 1; for (let p = e; p; p = p.parentElement) o *= parseFloat(getComputedStyle(p).opacity); return o; };
    const off = (e) => !!e.closest(":disabled,[aria-disabled=true],[aria-hidden=true]");
    const top = (r) => ({ x: r.left + scrollX, y: r.top + scrollY, w: r.width, h: r.height });
    // Who only looks around sees the whole page grey (ADR 0181): the picture is, so the letters are too.
    const grey = getComputedStyle(document.documentElement).filter.includes("grayscale(1)");
    const seenAs = (colour) => (grey ? colour.replace(/^rgba?\(([\d.]+),? ([\d.]+),? ([\d.]+)/, (all, r, g, b) => { const v = 0.2126 * r + 0.7152 * g + 0.0722 * b; return all.replace(/[\d.]+,? [\d.]+,? [\d.]+$/, `${v}, ${v}, ${v}`); }) : colour);
    const one = (e, c, r) => ({ name: name(e), colour: seenAs(c.color), opacity: solid(e) * (parseFloat(c.opacity) || 1) / (parseFloat(getComputedStyle(e).opacity) || 1), size: parseFloat(c.fontSize), bold: Number(c.fontWeight) >= 700, box: top(r) });
    const out = texts().filter((t) => !off(t.el)).map((t) => one(t.el, getComputedStyle(t.el), t.rects.reduce((a, b) => (b.width * b.height > a.width * a.height ? b : a))));
    for (const e of all("input,textarea")) {
      if (off(e) || ["checkbox", "radio", "range", "file"].includes(e.type)) continue;
      const r = e.getBoundingClientRect(), inner = { left: r.left + 14, top: r.top + 8, width: Math.min(60, r.width - 28), height: Math.max(4, r.height - 16) };
      out.push(one(e, getComputedStyle(e), inner));
      if (e.placeholder) { const c = getComputedStyle(e, "::placeholder"); out.push({ ...one(e, c, inner), name: `${name(e)} (the hint in it)` }); }
    }
    return out;
  }
  /** The bar with the rooms at the end of the page instead of over it: on the picture of a whole page it would lie on what one scrolls to. */
  function flat(on) {
    document.getElementById("__flat")?.remove();
    if (on) document.head.append(Object.assign(document.createElement("style"), { id: "__flat", textContent: ".raeume{position:static!important}" }));
  }
  /** Takes the letters away and brings them back: what is left is what lies behind them. */
  function letters(on) {
    document.getElementById("__bare")?.remove();
    if (!on) document.head.append(Object.assign(document.createElement("style"), { id: "__bare", textContent: "*,*::before,*::after,::placeholder{color:transparent!important;text-shadow:none!important;caret-color:transparent!important;transition:none!important}.toast{display:none!important}" }));
  }
  /** As if the words were a third longer (other languages): every second word twice as long; and back, or a screen that is looked at often grows each time. */
  const was = [];
  function longer(on) {
    if (!on) { for (const [node, before, after] of was.splice(0)) if (node.data === after) node.data = before; return; }
    for (const { node } of texts()) if (/\p{L}{3}/u.test(node.data) && !node.parentElement.closest(".kopf,.raeume,textarea")) {
      const before = node.data;
      node.data = before.replace(/(\p{L}{3,}\s+)?(\p{L}{3,})/gu, "$1$2$2");
      was.push([node, before, node.data]);
    }
  }
  return { layout, hands, reachable, where, colours, flat, letters, longer };
}

/** Runs in an empty page: the contrast of each text against the picture behind it. Answers what is too weak. */
export async function weigh(png, list) {
  const image = await createImageBitmap(await (await fetch(`data:image/png;base64,${png}`)).blob());
  const canvas = new OffscreenCanvas(image.width, image.height), c = canvas.getContext("2d", { willReadFrequently: true });
  c.drawImage(image, 0, 0);
  const light = ([r, g, b]) => { const f = (v) => ((v /= 255) <= 0.04045 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4); return 0.2126 * f(r) + 0.7152 * f(g) + 0.0722 * f(b); };
  const bad = [];
  for (const t of list) {
    const [x, y, w, h] = [t.box.x, t.box.y, t.box.w, t.box.h].map(Math.round);
    if (w < 1 || h < 1 || x < 0 || y < 0 || x + w > image.width || y + h > image.height) continue;
    const { data } = c.getImageData(x, y, w, h), behind = [0, 0, 0];
    for (let i = 0; i < data.length; i += 4) for (let k = 0; k < 3; k++) behind[k] += data[i + k] / (data.length / 4);
    const m = /rgba?\(([\d.]+),? ([\d.]+),? ([\d.]+)(?:[,/ ]+([\d.]+))?\)/.exec(t.colour);
    if (!m) { bad.push(`a colour nobody can read: ${t.colour} ${t.name}`); continue; }
    const a = (m[4] === undefined ? 1 : Number(m[4])) * t.opacity;
    const ink = [1, 2, 3].map((i, k) => Number(m[i]) * a + behind[k] * (1 - a));
    const [l1, l2] = [light(ink), light(behind)].sort((p, q) => q - p), ratio = (l1 + 0.05) / (l2 + 0.05);
    const needs = t.size >= 24 || (t.size >= 18.66 && t.bold) ? 3 : 4.5;
    if (ratio < needs) bad.push(`too weak (${ratio.toFixed(1)} instead of ${needs}): ${t.name}`);
  }
  return [...new Set(bad)];
}
