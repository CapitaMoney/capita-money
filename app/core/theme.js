// SPDX-License-Identifier: AGPL-3.0-only
// The look (design/, the same files as the websites): design/js/designwahl.js
// sets the theme before the first paint and works the theme button in the bar
// (it starts light or dark as the phone). Here only what the app adds: its own
// words for the letter sizes and the colour of the system bar.
import { t } from "./words.js";

/** The app's words on the letter-size buttons, in its language (again once core/lang.js has read it). */
export function labelSizes(doc = document) {
  const words = [t("Smaller letters"), t("Back to the usual size"), t("Larger letters")];
  doc.querySelectorAll("#groesse button").forEach((b, i) => {
    b.title = words[i];
    b.setAttribute("aria-label", words[i]);
  });
}

export function theme(doc = document) {
  const root = doc.documentElement;
  const bar = doc.querySelector('meta[name="theme-color"]');
  const paint = () => {
    const colour = getComputedStyle(root).getPropertyValue("--grund-farbe").trim();
    if (colour) bar.content = colour;
  };
  new MutationObserver(paint).observe(root, { attributes: true, attributeFilter: ["data-grund"] });
  paint();
  const win = doc.defaultView;
  win?.addEventListener("scroll", () => root.classList.toggle("rolled", win.scrollY > 0), { passive: true });
  // Registered after designwahl.js's listener, so its list is there.
  doc.addEventListener("DOMContentLoaded", () => labelSizes(doc));
}
