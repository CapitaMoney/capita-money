// SPDX-License-Identifier: AGPL-3.0-only
// The face check on the phone (ADR 0038): the WebAssembly module of
// capita-face (crates/capita-face-wasm, built by app/scripts/build-face-wasm.sh)
// measures liveness and likeness here; the photo of the chip and the
// pictures of the camera never leave the phone. What leaves it: the numbers
// (13 bytes), the hashes of the photo, and the phone key's signature over
// the request digest – computed by the same module, the same Rust code the
// identity service recomputes it with.
//
// The two models come from the identity service (`faceCheck.models` of
// /v1/info) and must have the SHA-256 the service names – which the module
// checks again against the hashes it was built with.
import { t } from "../core/words.js";
const dec = new TextDecoder();
const enc = new TextEncoder();

const hex = (b) => Array.from(b, (x) => x.toString(16).padStart(2, "0")).join("");

/** SHA-256 of bytes, as hexadecimal text. */
export const sha256Hex = async (bytes) => hex(new Uint8Array(await crypto.subtle.digest("SHA-256", bytes)));

/** Opens the module from its bytes. Answers { loadModel(bytes), measure(request), digest(request) }. */
export async function openFace(wasmBytes) {
  const { instance } = await WebAssembly.instantiate(wasmBytes, {});
  const x = instance.exports;
  function call(code, input) {
    const ptr = x.face_alloc(input.length);
    new Uint8Array(x.memory.buffer, ptr, input.length).set(input);
    const packed = BigInt.asUintN(64, BigInt(x.face_call(code, ptr, input.length)));
    x.face_free(ptr, input.length);
    const at = Number(packed >> 32n), len = Number(packed & 0xffffffffn);
    const text = dec.decode(new Uint8Array(x.memory.buffer, at, len).slice());
    x.face_free(at, len);
    const answer = JSON.parse(text);
    if (answer.error) throw new Error(answer.error);
    return answer.ok;
  }
  return {
    loadModel: (bytes) => call(0, bytes),
    measure: (request) => call(1, enc.encode(`measure\n${JSON.stringify(request)}`)),
    digest: (request) => call(1, enc.encode(`digest\n${JSON.stringify(request)}`)),
    steps: (request) => call(1, enc.encode(`steps\n${JSON.stringify(request)}`)),
    unlock: (request) => call(1, enc.encode(`unlock\n${JSON.stringify(request)}`)),
  };
}

/** The module shipped with the app (features/verify/face.wasm). */
export async function faceModule(base = new URL("../features/verify/", import.meta.url)) {
  const r = await fetch(new URL("face.wasm", base));
  if (!r.ok) throw new Error(t("This app was built without the face check."));
  return openFace(await r.arrayBuffer());
}

const CACHE = "capita-face-models";

/**
 * Fetches the models the identity service names (`faceCheck.models`), checks
 * each against its SHA-256, keeps them for the next time, and loads them
 * into the module. `caches` is the browser's Cache Storage (absent: no
 * keeping).
 */
export async function loadModels(face, service, models, caches = globalThis.caches) {
  const store = caches ? await caches.open(CACHE) : null;
  for (const { file, sha256, url } of models) {
    const at = new URL(url, service);
    let bytes = null;
    const kept = await store?.match(at);
    if (kept) {
      const b = new Uint8Array(await kept.arrayBuffer());
      if ((await sha256Hex(b)) === sha256) bytes = b;
    }
    if (!bytes) {
      const r = await fetch(at);
      if (!r.ok) throw new Error(t("The face check could not be prepared ({file}: {status}).", { file, status: r.status }));
      bytes = new Uint8Array(await r.arrayBuffer());
      if ((await sha256Hex(bytes)) !== sha256) {
        throw new Error(t("The face check could not be prepared ({file} is not the expected file).", { file }));
      }
      await store?.put(at, new Response(bytes));
    }
    face.loadModel(bytes);
  }
}

/**
 * Measures the answer to the challenge `steps` (words): the document photo
 * (DG2, base64) against the pictures (data addresses), with the service's
 * rule values (`faceCheck`). Answers { outcome (base64), likeness, depth, blinkSeen, fault, frames },
 * and with `print` (face dedup, ADR 0030) the face print of the chip photo
 * (base64) – the only part of the photo that ever leaves the phone.
 */
export const measure = (face, steps, rules, dg2, frames, print = false) =>
  face.measure({ steps: steps.join(","), rules, dg2, frames, ...(print ? { print: true } : {}) });

/**
 * A look into the camera that opens a vote (ADR 0053): `newSteps` makes a
 * challenge from `random` (16 bytes, base64), `unlock` compares the pictures
 * with the face print this phone kept from its last document check. Answers
 * { passed, why }; nothing of it leaves the phone.
 */
export const newSteps = (face, random, rules) => face.steps({ random, rules });
export const unlock = (face, steps, rules, print, frames) => face.unlock({ steps: steps.join(","), rules, print, frames });

/**
 * The request digest v2 the phone key signs, and the hashes of DG2 the
 * service gets instead of the photo. `chip`: what chip.js read (base64);
 * `print`: the face print of the chip photo, only for face dedup.
 * Answers { digest, dg2Digests } (base64).
 */
export const requestDigestV2 = (face, nonce, session, chip, steps, outcome, print) =>
  face.digest({
    nonce, session,
    sod: chip.sod, dg1: chip.dg1, dg2: chip.dg2,
    ...(chip.dg14 ? { dg14: chip.dg14 } : {}),
    ...(chip.dg15 ? { dg15: chip.dg15 } : {}),
    ...(chip.active ? { active: chip.active } : {}),
    chipAuthenticated: !!chip.chipAuthenticated,
    steps: steps.join(","),
    outcome,
    ...(print ? { print } : {}),
  });

/**
 * The face check in a worker, where there is one (else here): answers
 * { prepare(service, models), measure(steps, rules, dg2, frames, print), digest(nonce, session, chip, steps, outcome, print),
 *   steps(random, rules), unlock(steps, rules, print, frames), close() },
 * each a promise.
 */
export function faceCheck() {
  if (typeof Worker === "undefined") {
    let face = null;
    return {
      prepare: async (service, models) => { face ??= await faceModule(); await loadModels(face, service, models); },
      measure: async (...a) => measure(face, ...a),
      digest: async (...a) => requestDigestV2(face, ...a),
      steps: async (...a) => newSteps(face, ...a),
      unlock: async (...a) => unlock(face, ...a),
      close: () => {},
    };
  }
  const worker = new Worker(new URL("./face-worker.js", import.meta.url), { type: "module" });
  const waiting = new Map();
  let next = 0;
  worker.onmessage = ({ data: { id, ok, error } }) => {
    const w = waiting.get(id);
    waiting.delete(id);
    if (error) w?.reject(new Error(error));
    else w?.resolve(ok);
  };
  const ask = (op, args) => new Promise((resolve, reject) => {
    const id = next++;
    waiting.set(id, { resolve, reject });
    worker.postMessage({ id, op, args });
  });
  return {
    prepare: (service, models) => ask("prepare", [String(service), models]),
    measure: (...a) => ask("measure", a),
    digest: (...a) => ask("digest", a),
    steps: (...a) => ask("steps", a),
    unlock: (...a) => ask("unlock", a),
    close: () => worker.terminate(),
  };
}
