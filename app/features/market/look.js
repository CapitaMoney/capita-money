// SPDX-License-Identifier: AGPL-3.0-only
// What the buying and the selling screens draw alike: an offer in a list,
// its photo or a small drawing, the words of an error, a step that takes a
// while. Everything a seller wrote goes in as text, never as markup.
import { CATEGORIES, DRAWINGS, LABELS } from "./names.js";
import { cents, why } from "./logic.js";

const SVG = "http://www.w3.org/2000/svg";

export function look({ words: W, ui, toast, store, engine }) {
  const t = W.t;
  const el = (tag, cls = "", text = null) => {
    const e = document.createElement(tag);
    if (cls) e.className = cls;
    if (text !== null) e.textContent = text;
    return e;
  };
  /** An element with a little more: attributes, listeners. */
  const make = (tag, more = {}, ...inside) => { const e = Object.assign(document.createElement(tag), more); e.append(...inside); return e; };

  function drawing(offer) {
    const svg = document.createElementNS(SVG, "svg"), path = document.createElementNS(SVG, "path");
    svg.setAttribute("viewBox", "0 0 24 24");
    svg.setAttribute("aria-hidden", "true");
    svg.setAttribute("class", "bild");
    path.setAttribute("d", DRAWINGS[offer.category] ?? DRAWINGS[offer.kind]);
    svg.append(path);
    return svg;
  }
  // Photos are fetched when they come into sight, and each only once: a host
  // sees which ones are looked at, so no more than needed.
  const urls = new Map(); // sha256 → address in this window
  async function photo(img, sha256) {
    if (!urls.has(sha256)) {
      const blob = await (await engine()).photo(sha256);
      urls.set(sha256, URL.createObjectURL(blob));
      if (urls.size > 200) { const [old, url] = urls.entries().next().value; urls.delete(old); URL.revokeObjectURL(url); }
    }
    img.src = urls.get(sha256);
  }
  const waiting = new WeakMap();
  const inSight = new IntersectionObserver((all) => {
    for (const { isIntersecting, target } of all) {
      if (!isIntersecting) continue;
      inSight.unobserve(target);
      photo(target, waiting.get(target)).catch(() => target.replaceWith(waiting.get(target.parentNode)?.() ?? ""));
    }
  }, { rootMargin: "200px" });
  /** The first photo of an offer, or the drawing of its category. */
  function picture(offer, at = 0) {
    const box = el("span", "thumb");
    const first = offer.photos?.[at];
    if (!first) { box.append(drawing(offer)); return box; }
    const img = make("img", { alt: "", decoding: "async" });
    waiting.set(img, first.sha256);
    waiting.set(box, () => drawing(offer));
    inSight.observe(img);
    box.append(img);
    return box;
  }

  const amount = (n) => cents(n, W.decimal);
  const price = (o) => (o.gift ? t("Free") : t("{amount} {units}", { amount: amount(o.price) }));
  const category = (o) => t(CATEGORIES[o.category]?.[1] ?? "Other things");
  /** One line under the title: what it is, where. */
  function line(o) {
    const what = [o.parts?.length ? t("Package of {n}", { n: o.parts.length }) : o.ticket ? t("Listening ticket, {n} minutes", { n: o.ticket }) : category(o)];
    if (o.label) what.push(t(LABELS[o.label] ?? "Extra"));
    if (o.kind === "thing") what.push(o.place || (o.post.length ? t("by post") : ""));
    if (o.age) what.push(t("from {n} years", { n: o.age }));
    return what.filter(Boolean).join(" · ");
  }
  /** The row of an offer: `open(found)` when it is pressed; `beside`: words in the place of the price. */
  function row(found, open, beside = null) {
    const { offer } = found, words = el("span", "words");
    const title = el("span", "name", offer.title);
    title.lang = offer.lang;
    words.append(title, el("span", "when", line(offer)));
    return ui.row(() => open(found), picture(offer), words, el("span", "c", beside ?? price(offer)));
  }

  const plain = (e) => {
    if (typeof e?.code === "string") { 
      const said = why(e.code, e.about);
      if (!said) return said;
      const [text, vars] = said;
      return t(text, vars?.country ? { ...vars, country: country(vars.country) } : vars);
    }
    return ui.plain(e);
  };
  const say = (e) => { const text = plain(e); if (text) toast(text); return text; };

  /**
   * Runs what a button asks for: no second tap meanwhile, words while it
   * runs, words when it does not work. Answers what `job` answers, or
   * undefined when it failed.
   */
  async function step(button, note, job, during = t("One moment …")) {
    if (button.disabled) return undefined;
    button.disabled = true;
    if (note) { note.hidden = false; note.textContent = during; }
    try {
      const done = await job();
      if (note) note.textContent = "";
      return done ?? true;
    } catch (e) {
      const text = plain(e);
      if (note) note.textContent = text ?? ""; else if (text) toast(text);
      return undefined;
    } finally { button.disabled = false; }
  }
  /** Fills a select with [[value, text]], and keeps what was chosen. */
  function options(select, list, chosen = select.value) {
    select.replaceChildren(...list.map(([v, text]) => new Option(text, v)));
    if (list.some(([v]) => String(v) === String(chosen))) select.value = chosen;
  }
  /** Two letters → the country in the app's language, in the order of the alphabet. */
  function countries(codes) {
    const names = new Intl.DisplayNames([W.lang], { type: "region" });
    return codes.map((cc) => [cc, names.of(cc)]).sort((a, b) => a[1].localeCompare(b[1], W.lang));
  }
  const country = (cc) => { try { return new Intl.DisplayNames([W.lang], { type: "region" }).of(cc); } catch { return cc; } };
  const cash = (hundredths, currency) => {
    try { return new Intl.NumberFormat(W.locale, { style: "currency", currency }).format(hundredths / 100); } catch { return `${cents(hundredths, W.decimal)} ${currency}`; }
  };
  /** EUR → euros, as people say it. */
  const currency = (code) => { try { return new Intl.DisplayNames([W.lang], { type: "currency" }).of(code); } catch { return code; } };
  /** "de" → German, as people say it; "" for what is no language. */
  const language = (code) => { try { return code ? new Intl.DisplayNames([W.lang], { type: "language" }).of(code) : ""; } catch { return ""; } };
  const day = (secs) => new Date(secs * 1000).toLocaleDateString(W.locale, { day: "numeric", month: "long", year: "numeric" });
  const json = (name, other) => { try { return JSON.parse(store.get(name) ?? "null") ?? other; } catch { return other; } };
  return Object.freeze({ el, make, drawing, picture, amount, price, category, line, row, plain, say, step, options, countries, country, cash, currency, language, day, json });
}
