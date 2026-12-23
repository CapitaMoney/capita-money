// SPDX-License-Identifier: AGPL-3.0-only
// Small pieces every screen uses: words for what went wrong, a button, a
// paragraph, a QR code. Words only – no keys, addresses or codes are ever
// shown (rule 16); QR codes carry them.
import qrcode from "../vendor/qrcode.mjs";
import { t } from "./words.js";

/** Words for what went wrong, without codes; null when nothing needs saying (stopped). */
export function plain(e) {
  if (e?.name === "AbortError") return null;
  if (e?.name === "NotAllowedError") return t("Not confirmed. Nothing was sent.");
  if (e instanceof TypeError && /fetch/i.test(e.message)) return t("No connection to the test network.");
  // Messages of the app are in its language already; t() finds those that are not.
  return e?.message ? t(e.message) : t("Something went wrong.");
}

export function button(text, primary, onClick) {
  const b = document.createElement("button");
  b.className = "btn" + (primary ? " primary" : "");
  b.textContent = text;
  b.addEventListener("click", onClick);
  return b;
}

/**
 * A row of a list that can be pressed: the finger hits the whole row, the
 * keyboard reaches it, a screen reader calls it a button (app.css `.pick`).
 */
export function row(onClick, ...inside) {
  const li = document.createElement("li"), b = document.createElement("button");
  b.type = "button";
  b.append(...inside);
  b.addEventListener("click", onClick);
  li.append(b);
  return li;
}

export function para(text, cls) {
  const p = document.createElement("p");
  if (cls) p.className = cls;
  p.textContent = text;
  return p;
}

/** Draws `text` as a QR code into `el`. */
export function drawQr(el, text) {
  const qr = qrcode(0, "M");
  qr.addData(text);
  qr.make();
  el.innerHTML = qr.createSvgTag({ cellSize: 6, margin: 0, scalable: true });
  // The box around it says what the code is (role and aria-label in the screens).
  el.firstElementChild.setAttribute("aria-hidden", "true");
}
