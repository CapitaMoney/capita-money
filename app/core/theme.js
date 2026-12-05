// SPDX-License-Identifier: AGPL-3.0-only
// The look (design/, the same files as the websites): design/js/designwahl.js
// sets the theme before the first paint and builds the choice in Settings
// ("automatic" = the device's light or dark). Here only what the app adds:
// its own words for the themes and the colour of the system bar.
const WORDS = {
  auto: "Automatic (as the phone)",
  hell: "Light",
  dunkel: "Dark",
  wildleder: "All suede",
  altpapier: "All old paper",
  papier: "All light paper",
};

const SIZE_WORDS = ["Smaller letters", "Back to the usual size", "Larger letters"];

export function theme(doc = document) {
  const root = doc.documentElement;
  const bar = doc.querySelector('meta[name="theme-color"]');
  const paint = () => {
    const colour = getComputedStyle(root).getPropertyValue("--grund-farbe").trim();
    if (colour) bar.content = colour;
  };
  new MutationObserver(paint).observe(root, { attributes: true, attributeFilter: ["data-grund"] });
  paint();
  // Registered after designwahl.js's listener, so its list is there.
  doc.addEventListener("DOMContentLoaded", () => {
    doc.querySelectorAll("#groesse button").forEach((b, i) => {
      b.title = SIZE_WORDS[i];
      b.setAttribute("aria-label", SIZE_WORDS[i]);
    });
    const list = doc.querySelector("#designwahl select");
    if (!list) return;
    list.id = "theme";
    list.removeAttribute("title");
    list.setAttribute("aria-label", "Look");
    for (const o of list.options) o.textContent = WORDS[o.value] ?? o.textContent;
    paint();
  });
}
