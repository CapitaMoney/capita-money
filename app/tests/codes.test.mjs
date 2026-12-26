// SPDX-License-Identifier: AGPL-3.0-only
// The numbers on things (task 2.91, ADR 0187): which numbers hold, what a QR
// code may say, and the stripes of a barcode read out of pictures as a phone
// takes them: turned, blurred, grainy, half in the shadow, with swollen ink.
import test from "node:test";
import assert from "node:assert/strict";
import * as C from "../features/market/codes.js";

test("a number counts only when its last digit fits, however it is written", () => {
  for (const [text, n] of [
    ["4006381333931", "4006381333931"], [" 4 006381 333931 ", "4006381333931"], ["96385074", "96385074"],
    ["036000291452", "0036000291452"], ["ISBN 978-3-16-148410-0", "9783161484100"], ["3-16-148410-X", "9783161484100"], ["ISBN-10: 316148410X", "9783161484100"],
    ["04006381333931", "4006381333931"], ["00000096385074", "96385074"],
  ]) assert.equal(C.number(text), n, text);
  for (const no of ["4006381333932", "316148410X0", "3161484109", "", "0000000000000", "00000000", "12", "14006381333938", "hello", "12345678901234567890"]) assert.equal(C.number(no), null, no);
});

test("of a QR code only a product number is taken, never the address", () => {
  assert.equal(C.numberIn("https://id.gs1.org/01/09506000134352/10/ABC?x=1"), "9506000134352");
  assert.equal(C.numberIn("https://example.com/shop/01/00036000291452"), "0036000291452");
  assert.equal(C.numberIn("9783161484100"), "9783161484100");
  for (const no of ["https://example.com/", "https://example.com/?u=/01/09506000134352", "capita:pay?to=5F", "javascript:/01/09506000134352", "WIFI:S:x;", "https://example.com/01/095060001343521"]) assert.equal(C.numberIn(no), null, no);
});

test("books, goods, and the numbers a shop gives itself", () => {
  for (const [n, kind] of [["9783161484100", "book"], ["9791090636071", "book"], ["9790060115615", "goods"], ["4006381333931", "goods"], ["2012345678900", "own"], ["0212345678901", "own"], ["96385074", "goods"], ["20123451", "own"]]) assert.equal(C.kindOf(n), kind, n);
});

// ------------------------------------------------------------ pictures
let seed = 7;
const chance = () => ((seed = (seed * 1103515245 + 12345) % 2147483648) / 2147483648);
/** A photo of a code, grey: `part` points a stripe, turned by `turn` degrees, `blur` points, `grain`, a shadow, ink that swells by `ink` parts. */
function photo(n, { w = 900, h = 700, part = 3, turn = 0, blur = 0, grain = 0, shadow = 0, ink = 0, tall = 60, cx = 0.5, cy = 0.5 } = {}) {
  const bars = C.drawn(n), long = bars.length * part, a = (turn * Math.PI) / 180, [co, si] = [Math.cos(a), Math.sin(a)];
  const dark = (u) => {
    const x = u / part;
    if (x < -ink || x > bars.length + ink) return 0;
    for (const d of [0, -ink, ink]) if (bars[Math.floor(x + d)] === "1") return 1;
    return 0;
  };
  let pic = new Float32Array(w * h);
  for (let y = 0; y < h; y++) for (let x = 0; x < w; x++) {
    const [dx, dy] = [x - cx * w, y - cy * h], u = dx * co + dy * si + long / 2, v = -dx * si + dy * co;
    let ink4 = 0;
    if (Math.abs(v) < (tall * part) / 2) for (const s of [-0.375, -0.125, 0.125, 0.375]) ink4 += dark(u + s) / 4;
    // Around the label something else: a table with some pattern.
    const paper = Math.abs(v) < (tall * part) / 2 + 20 && u > -12 * part && u < long + 12 * part;
    pic[y * w + x] = paper ? 225 - ink4 * 190 : 120 + 50 * Math.sin(x / 9 + y / 31) * Math.sin(y / 7);
  }
  for (let pass = 0; pass < blur; pass++) {
    const next = new Float32Array(pic);
    for (let y = 1; y < h - 1; y++) for (let x = 1; x < w - 1; x++) { const i = y * w + x; next[i] = (pic[i] * 4 + (pic[i - 1] + pic[i + 1] + pic[i - w] + pic[i + w]) * 2 + pic[i - w - 1] + pic[i - w + 1] + pic[i + w - 1] + pic[i + w + 1]) / 16; }
    pic = next;
  }
  const out = new Uint8ClampedArray(w * h);
  for (let y = 0; y < h; y++) for (let x = 0; x < w; x++) { const i = y * w + x; out[i] = pic[i] * (1 - shadow * (x / w)) + (chance() - 0.5) * 2 * grain; }
  return [out, w, h];
}

const CODES = ["4006381333931", "9783161484100", "0036000291452", "9506000134352", "96385074", "5901234123457", "8711253001202"];
test("reads a barcode however the thing is held", () => {
  for (const n of CODES) for (const turn of [0, 12, 45, 90, 133, 180, 262]) assert.equal(C.inPicture(...photo(n, { turn })), n, `${n} turned by ${turn}°`);
});
test("reads it blurred, grainy, in the shadow, with swollen ink, small and off the middle", () => {
  for (const n of CODES) {
    assert.equal(C.inPicture(...photo(n, { blur: 3, grain: 12, turn: 7 })), n, `${n} blurred and grainy`);
    assert.equal(C.inPicture(...photo(n, { shadow: 0.7, grain: 5 })), n, `${n} in the shadow`);
    assert.equal(C.inPicture(...photo(n, { ink: 0.18, turn: 185 })), n, `${n} with swollen ink`);
    assert.equal(C.inPicture(...photo(n, { part: 2, cx: 0.4, cy: 0.62, turn: 3 })), n, `${n} small`);
  }
});
test("says nothing where there is no code, and never a wrong number", () => {
  for (let k = 0; k < 40; k++) {
    // Stripes that are none: random widths, all heights the same, the worst case.
    const w = 800, h = 200, line = new Uint8ClampedArray(w);
    for (let x = 0, dark = false; x < w; dark = !dark) for (let n = 3 * (1 + Math.floor(chance() * 4)); n-- && x < w;) line[x++] = dark ? 30 : 220;
    const pic = new Uint8ClampedArray(w * h);
    for (let y = 0; y < h; y++) pic.set(line, y * w);
    assert.equal(C.inPicture(pic, w, h), null, `stripes ${k}`);
  }
  assert.equal(C.inPicture(new Uint8ClampedArray(300 * 300).fill(200), 300, 300), null);
  assert.equal(C.inPicture(new Uint8ClampedArray(20 * 20), 20, 20), null);
  // Too bad to be read: nothing, or the right one.
  for (const n of CODES) for (const blur of [6, 9, 14]) assert.ok([null, n].includes(C.inPicture(...photo(n, { blur, part: 1.6, grain: 20 }))), `${n}, blur ${blur}`);
});
