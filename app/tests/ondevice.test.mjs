// SPDX-License-Identifier: AGPL-3.0-only
// The face check on the phone (ADR 0038): models only with the right hash,
// kept for the next time; and – where app/scripts/build-face-wasm.sh has
// built the module – the module's request digest is the shared vector of
// services/face/tests/vectors/document-v2.json.

import { test } from "node:test";
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { existsSync } from "node:fs";
import { loadModels, openFace, sha256Hex, requestDigestV2 } from "../native/ondevice.js";

const enc = new TextEncoder();

function fakeCaches() {
  const kept = new Map();
  return {
    kept,
    open: async () => ({
      match: async (url) => (kept.has(String(url)) ? new Response(kept.get(String(url))) : undefined),
      put: async (url, response) => { kept.set(String(url), new Uint8Array(await response.arrayBuffer())); },
    }),
  };
}

test("models load only with the hash the service names, and are kept", async () => {
  const a = enc.encode("detector bytes"), b = enc.encode("recogniser bytes");
  const models = [
    { file: "a.onnx", sha256: await sha256Hex(a), url: "/v1/face-models/a.onnx" },
    { file: "b.onnx", sha256: await sha256Hex(b), url: "/v1/face-models/b.onnx" },
  ];
  let fetched = [];
  const serve = (files) => {
    globalThis.fetch = async (url) => {
      fetched.push(String(url));
      const body = files[new URL(url).pathname.split("/").pop()];
      return body ? new Response(body) : new Response("", { status: 404 });
    };
  };
  const loaded = [];
  const face = { loadModel: (bytes) => loaded.push(new TextDecoder().decode(bytes)) };
  const caches = fakeCaches();
  serve({ "a.onnx": a, "b.onnx": b });
  await loadModels(face, "https://id.example", models, caches);
  assert.deepEqual(loaded, ["detector bytes", "recogniser bytes"]);
  assert.deepEqual(fetched, ["https://id.example/v1/face-models/a.onnx", "https://id.example/v1/face-models/b.onnx"]);
  // the next time from the cache
  fetched = [];
  await loadModels(face, "https://id.example", models, caches);
  assert.deepEqual(fetched, []);
  // a kept copy that changed is fetched again
  caches.kept.set("https://id.example/v1/face-models/a.onnx", enc.encode("changed"));
  await loadModels(face, "https://id.example", models, caches);
  assert.deepEqual(fetched, ["https://id.example/v1/face-models/a.onnx"]);
  // a served file that is not the named one is refused
  serve({ "a.onnx": enc.encode("evil"), "b.onnx": b });
  await assert.rejects(loadModels(face, "https://id.example", models, fakeCaches()), /not the expected file/);
  serve({});
  await assert.rejects(loadModels(face, "https://id.example", models, null), /404/);
});

const built = new URL("../features/verify/face.wasm", import.meta.url);

test("the module's request digest is the shared vector", { skip: !existsSync(built) && "face.wasm not built here" }, async () => {
  const face = await openFace(await readFile(built));
  const v = JSON.parse(await readFile(new URL("../../services/face/tests/vectors/document-v2.json", import.meta.url), "utf8"));
  const b64 = (h) => (h ? Buffer.from(h, "hex").toString("base64") : undefined);
  const chip = {
    sod: b64(v.sod), dg1: b64(v.dg1), dg2: b64(v.dg2),
    dg14: b64(v.dg14), dg15: b64(v.dg15), active: b64(v.active),
    chipAuthenticated: v.chipAuthenticated,
  };
  const { digest, dg2Digests } = requestDigestV2(face, b64(v.nonce), v.session, chip, v.steps.split(","), b64(v.outcome));
  assert.equal(Buffer.from(digest, "base64").toString("hex"), v.digest);
  assert.equal(Buffer.from(dg2Digests, "base64").toString("hex"), v.dg2Digests);
  // face dedup: the face print of the chip photo is signed with the rest
  const withPrint = requestDigestV2(face, b64(v.nonce), v.session, chip, v.steps.split(","), b64(v.outcome), b64(v.print));
  assert.equal(Buffer.from(withPrint.digest, "base64").toString("hex"), v.digestWithPrint);
  assert.throws(() => face.loadModel(enc.encode("not a model")), /pinned/);
  assert.throws(() => face.measure({ steps: "left", rules: {}, dg2: "", frames: [] }), Error);
});
