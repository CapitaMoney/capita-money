// SPDX-License-Identifier: AGPL-3.0-only
// Looks at a photo in a worker of its own, so that the camera goes on
// meanwhile (eyes.js, ADR 0187). Message: { n, points } (224 × 224, four
// bytes each) → { n, near: [[English word, category, how sure]] } or
// { n, stopped, never } – `never`: this phone cannot run it, whatever comes.
// The module, the model (8.5 MB) and its words are fetched
// from where the app itself comes from, with the first photo.
const near = (name) => new URL(name, import.meta.url);
const bytes = async (name) => {
  const r = await fetch(near(name));
  if (!r.ok) throw new Error(`${name}: ${r.status}`);
  return new Uint8Array(await r.arrayBuffer());
};
const NONE = 0xffffffffffffffffn;

/** The module's one door: operation and bytes in, bytes out. */
export function door(x) {
  return (op, input) => {
    const at = x.picture_alloc(input.length);
    new Uint8Array(x.memory.buffer, at, input.length).set(input);
    const said = BigInt.asUintN(64, x.picture_call(op, at, input.length));
    if (said === NONE) throw new Error(`picture: operation ${op}`);
    const [long, place] = [Number(said >> 32n), Number(said & 0xffffffffn)];
    const out = new Uint8Array(x.memory.buffer.slice(place, place + long));
    x.picture_free(place, long);
    return out;
  };
}
/** The words of the words' file, in its order: [[word, category]]. */
export function wordsOf(file) {
  const v = new DataView(file.buffer, file.byteOffset, file.length), text = new TextDecoder(), out = [];
  for (let k = 0, o = 10; k < v.getUint16(4, true); k++) { const long = file[o + 1]; out.push([text.decode(file.subarray(o + 2, o + 2 + long)), file[o]]); o += 2 + long; }
  return out;
}
/** A picture through the door → [[word, category, how sure]], the surest first. */
export function looked(call, words, points) {
  const v = new DataView(call(2, points).buffer), out = [];
  for (let o = 0; o < v.byteLength; o += 8) out.push([...words[v.getUint32(o, true)], v.getFloat32(o + 4, true)]);
  return out;
}

let ready = null;
async function load() {
  // The small one first: a phone that cannot run it is not sent the big one.
  const module = await WebAssembly.compile(await bytes("picture.wasm"));
  const [model, words] = await Promise.all([bytes("picture.model"), bytes("picture.words")]);
  const call = door((await WebAssembly.instantiate(module, {})).exports);
  call(0, model);
  call(1, words);
  const list = wordsOf(words);
  return (points) => looked(call, list, points);
}
if (typeof WorkerGlobalScope !== "undefined") self.onmessage = async ({ data: { n, points } }) => {
  try {
    ready ??= load();
    self.postMessage({ n, near: (await ready)(points) });
  } catch (e) { ready = null; self.postMessage({ n, stopped: String(e?.message ?? e), never: typeof WebAssembly === "undefined" || e instanceof WebAssembly.CompileError }); }
};
