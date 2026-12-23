// SPDX-License-Identifier: AGPL-3.0-only
// The app's language follows the phone (rule 25, task 2.60, ADR 0047): the
// first language of the phone the app speaks, else English. Its table
// (lang/<lang>.json) is read once at start, before any screen shows; English
// needs none. Screens are written in English and put into the language as
// the core places them: every text and the words people hear or read in
// attributes (aria-label, placeholder, title).
import { LANGUAGES, useLanguage, t, fill } from "./words.js";

/** Languages written from right to left; the screens turn with `dir` (their styles say start and end, not left and right). */
export const RIGHT_TO_LEFT = Object.freeze(["ar", "ckb", "dv", "fa", "he", "ps", "ug", "ur", "yi"]);

/** The phone's languages (["de-AT", "en"]) → the first the app speaks, else "en". */
export function choose(phone) {
  for (const tag of phone ?? []) {
    const code = String(tag).slice(0, 2).toLowerCase();
    if (LANGUAGES.includes(code)) return code;
  }
  return "en";
}

/** A text of the markup as its key: spaces and line breaks as one space. */
export const key = (text) => text.replace(/\s+/g, " ").trim();
/** Whether a piece of markup has words to put into the language (not only names, figures or signs). */
export const hasWords = (text) => /\p{L}{2}/u.test(text.replace(/\{\w+\}|\S+:\/\/\S+/g, ""));

/** Attributes whose words people read or hear; all others only get the names. */
export const SAID = Object.freeze(["aria-label", "placeholder", "title", "alt", "data-t-hell", "data-t-dunkel"]);

/** Puts `root` (an element or a template's content) into the language and fills the names. */
export function translate(root) {
  const doc = root.ownerDocument ?? root;
  const walk = doc.createTreeWalker(root, 4 /* NodeFilter.SHOW_TEXT */);
  for (let n = walk.nextNode(); n; n = walk.nextNode()) {
    if (n.parentNode?.closest?.("script,style")) continue;
    const k = key(n.data);
    if (!k) continue;
    n.data = n.data.replace(n.data.trim(), hasWords(k) ? t(k) : fill(k));
  }
  const elements = root.querySelectorAll ? [...(root.nodeType === 1 ? [root] : []), ...root.querySelectorAll("*")] : [];
  for (const el of elements) {
    for (const a of [...el.attributes]) {
      if (!a.value.includes("{") && !SAID.includes(a.name)) continue;
      const k = key(a.value);
      el.setAttribute(a.name, SAID.includes(a.name) && hasWords(k) ? t(k) : fill(a.value));
    }
  }
}

/**
 * Picks the language, reads its table and puts the core's page into it.
 * Without its table (offline before the first copy was kept) the app stays English.
 */
export async function language(phone = globalThis.navigator?.languages ?? [globalThis.navigator?.language]) {
  const code = choose(phone);
  if (code !== "en") {
    try {
      const r = await fetch(new URL(`../lang/${code}.json`, import.meta.url));
      if (!r.ok) throw new Error(String(r.status));
      useLanguage(code, await r.json());
    } catch (e) {
      console.warn(`language ${code} not loaded`, e);
      useLanguage("en");
    }
  }
  const html = document.documentElement;
  html.lang = code === "de" ? "de-DE" : "en-GB";
  html.dir = RIGHT_TO_LEFT.includes(code) ? "rtl" : "ltr";
  translate(html);
  return code;
}
