// SPDX-License-Identifier: AGPL-3.0-only
// The eyes of the quick way to sell (task 2.91, ADR 0187): the camera with
// its barcodes, the code on a photo, and what may be on it (picture-worker.js).
// All of it happens on this phone; no picture leaves it here.
import { greyOf, inPicture, numberIn } from "./codes.js";

/** Not upc_e: its last digit checks another, longer number. */
const FORMATS = ["ean_13", "ean_8", "upc_a", "qr_code"];
/** Longest side of what is searched for a code: a frame of the camera, a photo. */
const FRAME = 1280, STILL = 2000;
const VIEW = 224;
/** The model is given back after this long without a photo. */
const REST = 60_000;

/** The phone's own reader of barcodes, where it has one. */
let own;
async function ownReader() {
  if (own !== undefined) return own;
  try {
    const can = "BarcodeDetector" in globalThis ? await BarcodeDetector.getSupportedFormats() : [];
    own = can.includes("ean_13") ? new BarcodeDetector({ formats: FORMATS.filter((f) => can.includes(f)) }) : null;
  } catch { own = null; }
  return own;
}
/** The reader of QR codes the core has (core/scan.js), for phones without their own. */
let squares = null;
function qrReader() {
  if (globalThis.jsQR) return Promise.resolve(globalThis.jsQR);
  squares ??= new Promise((ok) => {
    const s = document.createElement("script");
    s.src = "vendor/jsQR.js";
    s.onload = () => ok(globalThis.jsQR);
    s.onerror = () => { squares = null; ok(null); };
    document.head.append(s);
  });
  return squares;
}

const paper = (w, h) => { const c = Object.assign(document.createElement("canvas"), { width: w, height: h }); return [c, c.getContext("2d", { willReadFrequently: true })]; };
/** A picture on a canvas, at most `most` along its longer side. */
function laid(source, w, h, most) {
  const scale = Math.min(1, most / Math.max(w, h)), [c, g] = paper(Math.max(1, Math.round(w * scale)), Math.max(1, Math.round(h * scale)));
  g.drawImage(source, 0, 0, c.width, c.height);
  return [c, g];
}

/** The number in a picture, or null: the phone's reader, else ours, then QR codes. `squaresToo`: that one is slower. */
async function codeOf(source, w, h, most, squaresToo) {
  const reader = await ownReader();
  if (reader) {
    // What it cannot read it answers with an empty list; a fault of it (none on this machine) with ours.
    const all = await reader.detect(source).catch(() => { own = null; return []; });
    for (const { rawValue } of all) { const n = numberIn(rawValue); if (n) return n; }
    if (own) return null;
  }
  const [c, g] = laid(source, w, h, most), { data } = g.getImageData(0, 0, c.width, c.height);
  // A photo comes once and is searched closely; the camera shows the next picture anyway.
  const n = inPicture(greyOf(data), c.width, c.height, most === STILL ? 160 : 48);
  if (n || !squaresToo) return n;
  const [s, sg] = laid(c, c.width, c.height, 800), read = await qrReader();
  const said = read?.(sg.getImageData(0, 0, s.width, s.height).data, s.width, s.height, { inversionAttempts: "dontInvert" })?.data;
  return said ? numberIn(said) : null;
}

/**
 * Opens the back camera into `video` until `signal` ends it, and says every
 * number it sees to `found`. Answers { shot }: takes what the camera sees
 * now, as a picture file.
 */
export async function camera(video, found, signal) {
  if (!navigator.mediaDevices?.getUserMedia) throw new DOMException("no camera", "NotFoundError");
  let stream = null;
  const stop = (s) => { for (const t of s?.getTracks() ?? []) t.stop(); };
  const end = () => { stop(stream); stream = video.srcObject = null; };
  async function start() {
    const got = await navigator.mediaDevices.getUserMedia({ video: { facingMode: "environment", width: { ideal: 1920 }, height: { ideal: 1080 } }, audio: false });
    if (signal.aborted) { stop(got); throw new DOMException("stopped", "AbortError"); }
    if (document.hidden) return stop(got);
    end();
    video.srcObject = stream = got;
    video.muted = true;
    video.playsInline = true;
    try { await video.play(); } catch (e) { if (stream !== got) return; end(); throw e; }
  }
  signal.addEventListener("abort", end, { once: true });
  await start();
  // Nobody looks: the camera is off, not only unread.
  if (document.hidden) end();
  document.addEventListener("visibilitychange", () => { if (document.hidden) end(); else if (!stream) start().catch(() => {}); }, { signal });
  (async () => {
    for (let k = 0; !signal.aborted; k++) {
      if (stream && video.videoWidth) {
        const n = await codeOf(video, video.videoWidth, video.videoHeight, FRAME, k % 3 === 2).catch(() => null);
        if (n && !signal.aborted) found(n);
      }
      await new Promise((r) => setTimeout(r, 180));
    }
  })();
  return Object.freeze({
    async shot() {
      if (!stream || !video.videoWidth) throw new TypeError("camera: nothing to see");
      const [c] = laid(video, video.videoWidth, video.videoHeight, Infinity);
      const blob = await new Promise((ok) => c.toBlob(ok, "image/jpeg", 0.92));
      if (!blob) throw new TypeError("camera: nothing to see");
      return new File([blob], "photo.jpg", { type: "image/jpeg" });
    },
  });
}

/** The words that may go with a picture: [[English word, category, how sure]], none when this phone cannot tell. */
let worker = null, count = 0, resting = 0, unable = false;
const waiting = new Map();
function rest() { worker?.terminate(); worker = null; for (const ok of waiting.values()) ok([]); waiting.clear(); }
function guess(points) {
  // Who saves data on the way is not sent 8 MB for a few words.
  if (unable || navigator.connection?.saveData || typeof Worker === "undefined") return Promise.resolve([]);
  if (!worker) {
    worker = new Worker(new URL("picture-worker.js", import.meta.url), { type: "module" });
    worker.onmessage = ({ data }) => {
      waiting.get(data.n)?.(data.near ?? []);
      waiting.delete(data.n);
      if (data.never) { unable = true; return rest(); }
      // Only once all is answered: a slow line may need minutes for the model.
      if (!waiting.size) resting = setTimeout(rest, REST);
    };
    worker.onerror = rest;
  }
  clearTimeout(resting);
  return new Promise((ok) => { const n = ++count; waiting.set(n, ok); worker.postMessage({ n, points }, [points.buffer]); });
}

/** What a photo tells: { number } first, and `near`: the words, a moment later (none unless `look`). */
export async function seenOn(file, look = true) {
  const picture = await createImageBitmap(file, { imageOrientation: "from-image" });
  const { width: w, height: h } = picture;
  const [, g] = paper(VIEW, VIEW), scale = VIEW / Math.min(w, h);
  g.imageSmoothingQuality = "high";
  g.fillStyle = "#fff";
  g.fillRect(0, 0, VIEW, VIEW);
  g.drawImage(picture, (VIEW - w * scale) / 2, (VIEW - h * scale) / 2, w * scale, h * scale);
  const points = new Uint8Array(g.getImageData(0, 0, VIEW, VIEW).data);
  const number = await codeOf(picture, w, h, STILL, true).catch(() => null);
  picture.close();
  return { number, near: look ? guess(points).catch(() => []) : Promise.resolve([]) };
}
/** Gives everything back: the room was left for good. */
export const close = () => { clearTimeout(resting); rest(); };
