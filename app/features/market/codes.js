// SPDX-License-Identifier: AGPL-3.0-only
// The numbers on things (task 2.91, ADR 0187): the barcode of a shop (EAN-13,
// EAN-8, UPC-A), the ISBN of a book, the product number in a QR code. Read on
// this phone from a grey picture, without a library: iPhones and Firefox have
// no reader of their own, and a barcode is only stripes. Nothing here knows a
// camera or the network (eyes.js, lookup.js); tests/codes.test.mjs runs it.

const digit = (c) => c.charCodeAt(0) - 48;
/** Whether the last digit fits the others (GS1, also ISBN-13). */
export function holds(digits) {
  let sum = 0;
  for (let i = digits.length - 2, w = 3; i >= 0; i--, w = 4 - w) sum += digit(digits[i]) * w;
  return (10 - (sum % 10)) % 10 === digit(digits.at(-1));
}

/**
 * What somebody typed or a reader said, as the one number of the thing: 13
 * digits (UPC-A and ISBN-10 are written as such) or 8; null when it is none.
 */
export function number(text) {
  const s = String(text).trim().replace(/^ISBN(?:-1[03])?:?\s*/i, "").replace(/[\s-]/g, "").toUpperCase();
  if (/^\d{9}[\dX]$/.test(s)) {
    const sum = [...s].reduce((n, c, i) => n + (c === "X" ? 10 : digit(c)) * (10 - i), 0);
    if (sum % 11) return null;
    const body = `978${s.slice(0, 9)}`;
    for (let d = 0; d < 10; d++) if (holds(body + d)) return body + d;
  }
  if (!/^\d+$/.test(s) || /^0+$/.test(s) || !holds(s)) return null;
  if (s.length > 8 && /^0+$/.test(s.slice(0, -8)) && s.length > 12) return s.slice(-8); // the short number, filled up
  if (s.length === 8 || s.length === 13) return s;
  if (s.length === 12) return `0${s}`;
  return s.length === 14 && s[0] === "0" ? s.slice(1) : null; // the number of one piece, not of a carton
}

/**
 * The number in the text of a code: the number itself, or the one in a
 * product address (GS1 Digital Link, "…/01/09506000134352"). The address
 * itself is never opened.
 */
export function numberIn(text) {
  const s = String(text).slice(0, 2000);
  const link = /^https?:\/\/[^\s?#]+?\/01\/(\d{8,14})(?=[/?#]|$)/i.exec(s);
  return number(link ? link[1] : s);
}

/**
 * What the number stands for: "book" (ISBN), "own" (numbers a shop gives
 * its own scales and shelves: they say nothing elsewhere), else "goods".
 */
export function kindOf(n) {
  if (/^97(8|9[1-9])/.test(n) && n.length === 13) return "book";
  if (n.length === 13 && /^(2|0[24])/.test(n)) return "own";
  return n.length === 8 && /^[02]/.test(n) ? "own" : "goods";
}

// ------------------------------------------------------------ reading the stripes
// Widths of the four stripes of a digit, 7 parts in all; the left half of an
// EAN-13 says the first digit by which of its digits are mirrored.
const L = ["3211", "2221", "2122", "1411", "1132", "1231", "1114", "1312", "1213", "3112"].map((w) => [...w].map(Number));
const G = L.map((w) => [...w].reverse());
const FIRST = ["LLLLLL", "LLGLGG", "LLGGLG", "LLGGGL", "LGLLGG", "LGGLLG", "LGGGLL", "LGLGLG", "LGLGGL", "LGGLGL"];
/** How far four stripes may be from a digit, in parts, summed; and by how much the best has to be better than the next. */
const OFF = 1.7, CLEAR = 0.25;

/**
 * The stripes along a line of grey values: the places where dark and light
 * change, between two values if need be. The border is the middle of what is
 * dark and light nearby, so that a shadow across the code does not matter.
 */
export function stripes(line) {
  const n = line.length, near = Math.max(12, Math.round(n / 24));
  // Darkest and lightest of each piece, then of the piece and its neighbours.
  const pieces = Math.ceil(n / near), low = new Float32Array(pieces).fill(255), high = new Float32Array(pieces);
  for (let i = 0; i < n; i++) { const p = (i / near) | 0; if (line[i] < low[p]) low[p] = line[i]; if (line[i] > high[p]) high[p] = line[i]; }
  const mid = new Float32Array(pieces);
  let before = 128;
  for (let p = 0; p < pieces; p++) {
    let lo = 255, hi = 0;
    for (let q = Math.max(0, p - 1); q <= Math.min(pieces - 1, p + 1); q++) { lo = Math.min(lo, low[q]); hi = Math.max(hi, high[q]); }
    // Plain paper has no border of its own: all of it is light (or dark) by the last one.
    mid[p] = before = hi - lo > 24 ? (lo + hi) / 2 : hi > before + 4 ? lo - 4 : hi + 4;
  }
  const border = (i) => {
    const x = Math.min(pieces - 1, Math.max(0, (i - near / 2) / near)), p = Math.floor(x);
    return mid[p] + (mid[Math.min(pieces - 1, p + 1)] - mid[p]) * (x - p);
  };
  const at = [];
  let dark = line[0] < border(0), was = line[0] - border(0);
  const starts = dark;
  for (let i = 1; i < n; i++) {
    const now = line[i] - border(i);
    if (now < 0 !== dark) { at.push(i - 1 + (was === now ? 0.5 : Math.abs(was) / (Math.abs(was) + Math.abs(now)))); dark = !dark; }
    was = now;
  }
  return { at, dark: starts };
}

/** The digit of four stripes: [digit, mirrored], or null. */
function digitOf(w, from, mirrored) {
  const all = w[from] + w[from + 1] + w[from + 2] + w[from + 3];
  let best = null, off = 9, next = 9;
  for (let k = 0; k < (mirrored ? 20 : 10); k++) {
    const code = k < 10 ? L[k] : G[k - 10];
    let d = 0;
    for (let i = 0; i < 4; i++) d += Math.abs((w[from + i] * 7) / all - code[i]);
    // Two neighbours together: swollen or thin ink moves the border between them, not the outer ones.
    for (let i = 0; i < 3; i++) d += Math.abs(((w[from + i] + w[from + i + 1]) * 7) / all - code[i] - code[i + 1]);
    if (d < off) { next = off; off = d; best = [k % 10, k >= 10]; } else if (d < next) next = d;
  }
  return off <= OFF * 1.5 && next - off >= CLEAR ? best : null;
}
/** Whether stripes i … i + count are each about one part wide. */
function even(w, i, count, part) {
  let sum = 0;
  for (let k = 0; k < count; k++) { sum += w[i + k]; if (w[i + k] < part * 0.3 || w[i + k] > part * 2) return false; }
  return Math.abs(sum / count - part) < part * 0.45;
}

/** Codes along one line of grey values, read in one direction. */
function along(widths, firstDark) {
  const out = [];
  for (let i = firstDark; i + 43 <= widths.length; i += 2) {
    const free = i === 0 ? 0 : widths[i - 1];
    for (const [count, half, parts, digits] of [[59, 24, 95, 6], [43, 16, 67, 4]]) {
      if (i + count > widths.length) continue;
      let all = 0;
      for (let k = 0; k < count; k++) all += widths[i + k];
      const part = all / parts;
      // Paper before and after: at least a few parts, or the edge of the picture.
      if (part < 0.9 || (i > 0 && free < part * 4) || (i + count < widths.length && widths[i + count] < part * 4)) continue;
      // Each border next to the digits beside it: on a crumpled bag one half may be narrower than the other.
      const near = (from, stripes) => { let sum = 0; for (let k = 0; k < stripes; k++) sum += widths[from + k]; return sum / ((stripes / 4) * 7); };
      if (!even(widths, i, 3, near(i + 3, 4)) || !even(widths, i + 3 + half, 5, near(i + half - 1, 4) / 2 + near(i + half + 8, 4) / 2) || !even(widths, i + count - 3, 3, near(i + count - 7, 4))) continue;
      let text = "", kinds = "", ok = true;
      for (let k = 0; k < digits * 2 && ok; k++) {
        const right = k >= digits, d = digitOf(widths, i + 3 + k * 4 + (right ? 5 : 0), digits === 6 && !right);
        if (!d) { ok = false; break; }
        text += d[0];
        if (!right) kinds += d[1] ? "G" : "L";
      }
      if (!ok) continue;
      if (digits === 6) { const first = FIRST.indexOf(kinds); if (first < 0) continue; text = first + text; }
      if (holds(text) && !/^0+$/.test(text)) out.push(text);
    }
  }
  return out;
}

/** All codes on a line of grey values, whichever way round the thing is held. */
export function onLine(line) {
  const { at, dark } = stripes(line);
  if (at.length < 42) return [];
  const widths = [];
  let last = 0;
  for (const a of [...at, line.length - 1]) { widths.push(a - last); last = a; }
  const back = [...widths].reverse(), endsDark = widths.length % 2 ? dark : !dark;
  return [...along(widths, dark ? 0 : 1), ...along(back, endsDark ? 0 : 1)];
}

/** Lines that have to say the same before it counts; of the short code more, it says less about itself. */
const AGREE = { 13: 2, 8: 3 };

/**
 * The number of the barcode in a grey picture (one byte a point), or null.
 * Lines run across, down and along both diagonals: a code lies in a photo as
 * it likes.
 */
export function inPicture(grey, w, h, rows = 48) {
  const seen = new Map();
  const hear = (line) => {
    for (const code of new Set(onLine(line))) {
      const n = (seen.get(code) ?? 0) + 1;
      seen.set(code, n);
      if (n >= AGREE[code.length]) return code;
    }
    return null;
  };
  const SLANTS = [[1, 0], [0, 1], [1, 1], [1, -1]];
  for (const [dx, dy] of SLANTS) {
    seen.clear();
    // From the middle outwards: there the code is, most of the time.
    const [mx, my] = [(w - 1) / 2, (h - 1) / 2], norm = Math.hypot(dx, dy), [ux, uy] = [dx / norm, dy / norm];
    const reach = (Math.abs(uy) * w + Math.abs(ux) * h) / 2, step = (reach * 2) / rows;
    for (let k = 0; k < rows; k++) {
      const aside = (k % 2 ? -1 : 1) * Math.ceil(k / 2) * step, [cx, cy] = [mx - uy * aside, my + ux * aside];
      // The piece of the line inside the picture.
      let [from, to] = [-Infinity, Infinity];
      for (const [c, u, most] of [[cx, ux, w - 1], [cy, uy, h - 1]]) {
        if (Math.abs(u) < 1e-9) { if (c < 0 || c > most) from = Infinity; continue; }
        const [a, b] = [-c / u, (most - c) / u];
        from = Math.max(from, Math.min(a, b));
        to = Math.min(to, Math.max(a, b));
      }
      const long = Math.floor(to - from);
      if (!(long > 60)) continue;
      const line = new Float32Array(long);
      // Three lines beside each other as one: takes the grain out of a dark photo.
      for (let i = 0; i < long; i++) {
        const [x, y] = [cx + ux * (from + i), cy + uy * (from + i)];
        let sum = 0;
        for (let s = -1; s <= 1; s++) {
          const px = Math.min(w - 1, Math.max(0, Math.round(x - uy * s))), py = Math.min(h - 1, Math.max(0, Math.round(y + ux * s)));
          sum += grey[py * w + px];
        }
        line[i] = sum / 3;
      }
      const code = hear(line);
      if (code) return number(code);
    }
  }
  return null;
}

/** Red, green, blue, see-through (a canvas) → grey. */
export function greyOf(rgba) {
  const out = new Uint8Array(rgba.length / 4);
  for (let i = 0, k = 0; k < out.length; i += 4, k++) out[k] = (rgba[i] * 77 + rgba[i + 1] * 150 + rgba[i + 2] * 29) >> 8;
  return out;
}

/** The stripes of a number, 1 = dark, for tests and pictures of examples. */
export function drawn(n) {
  const right = (d) => L[d], part = (code, dark) => code.map((k, i) => String((i + dark) % 2).repeat(k)).join("");
  const eight = n.length === 8, lefts = eight ? "LLLL" : FIRST[digit(n[0])], body = eight ? n : n.slice(1);
  const left = [...lefts].map((k, i) => part((k === "L" ? L : G)[digit(body[i])], 0)).join("");
  return `101${left}01010${[...body.slice(lefts.length)].map((c) => part(right(digit(c)), 1)).join("")}101`;
}
