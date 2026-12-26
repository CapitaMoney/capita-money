// SPDX-License-Identifier: AGPL-3.0-only
// A checked file on the screen (task 2.82, ADR 0183): a picture, a film with
// its subtitles, a sound, a text. For what was bought (own.js) and for free
// samples (buy.js). Whatever a stranger put in is drawn by the browser as a
// picture, a film or a sound, or stands there as letters; nothing of it ever
// becomes part of the page, and nothing in it can load anything. Books and
// PDFs have a file of their own (reader.js), loaded with the first of them.
import { lettersOf } from "./logic.js";

/** Letters shown at once: a long text would hold up an old phone. */
export const LETTERS = 20_000;

/**
 * { el, player, close() } of what the engine gave (`openWork`, `sample`);
 * `player`: the audio or video element, else null. `label`: its name for
 * who does not see it; `lang`: the language of the work; `store`, `place`,
 * `setPlace(at)`: of books and PDFs, for the size of the screen and where one stopped.
 */
export async function shown(L, t, { kind, blob, subtitles = [] }, { label, lang = "", ...reads }) {
  if (kind === "book" || kind === "pages") return (await import("./reader.js")).reader(L, t, blob, { label, lang, ...reads });
  const urls = [], url = (b) => { urls.push(URL.createObjectURL(b)); return urls.at(-1); };
  const end = (el, player = null) => ({
    el, player,
    close() {
      player?.pause();
      player?.removeAttribute("src");
      urls.forEach((u) => URL.revokeObjectURL(u));
      el.replaceChildren?.();
      el.remove();
    },
  });
  if (kind === "picture") return end(L.make("img", { alt: label, src: url(blob) }));
  if (kind === "sound") {
    const el = L.make("audio", { controls: true, preload: "metadata", src: url(blob) });
    el.setAttribute("aria-label", label);
    return end(el, el);
  }
  if (kind === "film") {
    const el = L.make("video", { controls: true, playsInline: true, preload: "metadata", src: url(blob) });
    el.setAttribute("aria-label", label);
    for (const { lang: code, vtt } of subtitles) {
      const name = /^[A-Za-z]{2,3}(-[A-Za-z0-9]{2,8})*$/.test(code) ? code : "";
      el.append(L.make("track", { kind: "subtitles", srclang: name || "und", label: L.language(name) || t("Subtitles"), src: url(new Blob([vtt], { type: "text/vtt" })) }));
    }
    return end(el, el);
  }
  // Text: a piece at a time.
  const letters = lettersOf(new Uint8Array(await blob.arrayBuffer())), box = L.el("div"), text = L.el("div", "long");
  text.lang = lang;
  const more = L.make("button", { type: "button", className: "btn small", textContent: t("Go on reading") });
  let at = 0;
  const go = () => {
    // Not in the middle of a line, if one ends near by.
    const line = letters.indexOf("\n", at + LETTERS), to = line > 0 && line < at + LETTERS * 1.2 ? line + 1 : at + LETTERS;
    const piece = L.el("p", "", letters.slice(at, to));
    piece.tabIndex = -1;
    text.append(piece);
    if (at) piece.focus({ preventScroll: true });
    at = to;
    more.hidden = at >= letters.length;
  };
  more.addEventListener("click", go);
  box.append(text, more);
  go();
  return end(box);
}
