// SPDX-License-Identifier: AGPL-3.0-only
// A copy of a bought file, out of the app (task 2.82, ADR 0183). A browser
// downloads it, an iPhone opens its sheet („Save to Files", another app), and
// Android asks where to put it (CapitaPhonePlugin.saveFile): its web view
// can neither download nor share.

/** Bytes handed to Android at once; a multiple of three, so that the pieces of base64 join. */
const PIECE = 384 * 1024;

/** Kept as plain text in the app; Android would add „.txt" to their names. */
const PLAIN = /\.(csv|vtt)$/;

function base64(bytes) {
  let out = "";
  for (let i = 0; i < bytes.length; i += 0x6000) out += btoa(String.fromCharCode(...bytes.subarray(i, i + 0x6000)));
  return out;
}

/** Saves `blob` as `name`. Answers "saved", "asked" (the browser does the rest) or "stopped" (by the person). */
export async function save(blob, name, { shell = globalThis.Capacitor, nav = globalThis.navigator, doc = globalThis.document } = {}) {
  const phone = shell?.getPlatform?.() ?? "web";
  if (phone === "android") {
    const P = shell.Plugins.CapitaPhone;
    const { chosen } = await P.saveFile({ name, mime: PLAIN.test(name) ? "application/octet-stream" : blob.type || "application/octet-stream" });
    if (!chosen) return "stopped";
    let whole = false;
    try {
      for (let at = 0; at < blob.size; at += PIECE) {
        await P.savePiece({ data: base64(new Uint8Array(await blob.slice(at, at + PIECE).arrayBuffer())) });
      }
      whole = true;
    } finally { await P.saveEnd({ whole }); }
    return "saved";
  }
  if (phone === "ios") {
    try { await nav.share({ files: [new File([blob], name, { type: blob.type })] }); } catch (e) {
      if (e?.name === "AbortError") return "stopped";
      throw e;
    }
    return "asked";
  }
  // Never opened as a page of the app: only bytes, whatever is in them.
  const href = URL.createObjectURL(new Blob([blob], { type: "application/octet-stream" }));
  const a = Object.assign(doc.createElement("a"), { href, download: name });
  a.click();
  setTimeout(() => URL.revokeObjectURL(href), 60_000);
  return "asked";
}
