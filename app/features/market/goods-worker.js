// SPDX-License-Identifier: AGPL-3.0-only
// One file of a seller made ready, in a worker of its own (ADR 0151): a file
// that takes too long, or stops the module, ends this worker and nothing
// else. goods.js starts one per file. Message: { head, files: [Blob] } →
// { begun } once the module is there, then { head, files: [Uint8Array] } or
// { stopped }; { missing } without the module.
import init from "./module/goods.js";
import { run } from "./goods.js";

self.onmessage = async ({ data: { head, files } }) => {
  let w;
  try { w = await init(); } catch (e) { self.postMessage({ missing: String(e?.message ?? e) }); return; }
  self.postMessage({ begun: true });
  try {
    const bytes = [];
    for (const f of files) bytes.push(new Uint8Array(await f.arrayBuffer()));
    const answer = run(w, head, bytes);
    self.postMessage(answer, answer.files.map((f) => f.buffer));
  } catch (e) {
    self.postMessage({ stopped: String(e?.message ?? e) });
  }
};
