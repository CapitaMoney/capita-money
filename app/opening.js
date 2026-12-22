// SPDX-License-Identifier: AGPL-3.0-only
// What people see until the app itself is there. On a slow network that can
// take a while, and a part may not arrive at all: then an empty sheet would
// be all there is. A plain script, read with the page, that needs nothing
// else – so its few words are here and not in lang/ (core/words.js has the
// languages; tests/lang.test.mjs checks that none is missing).
(() => {
  const TEXTS = {
    en: ["One moment …", "The connection is slow or gone. Your money is safe.", "Try again"],
    de: ["Einen Moment …", "Die Verbindung ist langsam oder weg. Ihr Guthaben ist sicher.", "Noch einmal versuchen"],
  };
  const lang = (navigator.languages ?? [navigator.language]).map((l) => String(l).slice(0, 2)).find((l) => TEXTS[l]) ?? "en";
  const [wait, slow, again] = TEXTS[lang];
  const box = document.getElementById("opening"), says = box.querySelector("p"), button = box.querySelector("button");
  // Most of the time the app is faster than this and nobody sees it.
  const soon = setTimeout(() => { says.textContent = wait; box.hidden = false; }, 1200);
  const late = setTimeout(stuck, 25000);
  function stuck() {
    says.textContent = slow;
    button.textContent = again;
    box.hidden = button.hidden = false;
  }
  button.addEventListener("click", () => location.reload());
  // A module that did not arrive (the event does not bubble, but it is seen on the way down).
  addEventListener("error", (e) => { if (e.target?.tagName === "SCRIPT") stuck(); }, true);
  // The core opens the first screen (core/index.js).
  addEventListener("capita-open", () => { clearTimeout(soon); clearTimeout(late); box.remove(); }, { once: true });
})();
