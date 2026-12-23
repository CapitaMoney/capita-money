// SPDX-License-Identifier: AGPL-3.0-only
// Photos of offers: drawn anew and small, so that nothing of what the camera
// noted (where, when, whose phone) is published. The hosts check the same
// (crates/capita-market/src/photo.rs).

/** The longest side, in pixels; then smaller until it fits. */
const SIDES = [1600, 1200, 900, 640];
const QUALITY = [0.82, 0.7, 0.55, 0.4];

/**
 * A JPEG without notes: some browsers (Safari) write Exif into what they
 * draw. Leaves the picture and its colours, takes out the rest.
 */
export function withoutNotes(jpeg) {
  const no = () => { throw new TypeError("photo: not a JPEG"); };
  if (jpeg[0] !== 0xff || jpeg[1] !== 0xd8) no();
  const keep = [jpeg.subarray(0, 2)];
  let i = 2;
  for (;;) {
    if (i + 4 > jpeg.length || jpeg[i] !== 0xff) no();
    const marker = jpeg[i + 1];
    if (marker === 0xff) { i++; continue; } // filled up
    if (marker === 0xda) break;
    const end = i + 2 + ((jpeg[i + 2] << 8) | jpeg[i + 3]);
    if (end < i + 4 || end > jpeg.length) no();
    const note = marker === 0xfe || (marker >= 0xe1 && marker <= 0xef && marker !== 0xe2 && marker !== 0xee);
    if (!note) keep.push(jpeg.subarray(i, end));
    i = end;
  }
  keep.push(jpeg.subarray(i));
  const out = new Uint8Array(keep.reduce((n, k) => n + k.length, 0));
  let o = 0;
  for (const k of keep) { out.set(k, o); o += k.length; }
  return out;
}

const drawOnPage = async (file, side, quality) => {
  const picture = await createImageBitmap(file, { imageOrientation: "from-image" });
  const scale = Math.min(1, side / Math.max(picture.width, picture.height));
  const canvas = document.createElement("canvas");
  canvas.width = Math.max(1, Math.round(picture.width * scale));
  canvas.height = Math.max(1, Math.round(picture.height * scale));
  const paper = canvas.getContext("2d");
  paper.fillStyle = "#fff"; // under a picture with see-through parts
  paper.fillRect(0, 0, canvas.width, canvas.height);
  paper.drawImage(picture, 0, 0, canvas.width, canvas.height);
  picture.close();
  const blob = await new Promise((ok) => canvas.toBlob(ok, "image/jpeg", quality));
  if (!blob) throw new TypeError("photo: cannot be drawn");
  return new Uint8Array(await blob.arrayBuffer());
};

/** A photo of at most `most` bytes from any picture the phone can show. */
export async function small(file, most, draw = drawOnPage) {
  for (const side of SIDES) {
    for (const quality of QUALITY) {
      const jpeg = withoutNotes(await draw(file, side, quality));
      if (jpeg.length <= most) return jpeg;
    }
  }
  throw Object.assign(new Error("photo: too large"), { code: "too-much" });
}
