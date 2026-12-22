// SPDX-License-Identifier: AGPL-3.0-only
// The face check's module in a worker (ADR 0038): measuring takes seconds
// of computing; the screen stays responsive meanwhile. Messages:
// { id, op: "prepare" | "measure" | "digest" | "steps" | "unlock", args } → { id, ok } | { id, error }.
import { faceModule, loadModels, measure, newSteps, requestDigestV2, unlock } from "./ondevice.js";

let face = null;

self.onmessage = async ({ data: { id, op, args } }) => {
  try {
    let ok;
    if (op === "prepare") {
      face ??= await faceModule();
      await loadModels(face, ...args);
      ok = true;
    } else if (!face) {
      throw new Error("The face check is not prepared.");
    } else if (op === "measure") {
      ok = measure(face, ...args);
    } else if (op === "digest") {
      ok = requestDigestV2(face, ...args);
    } else if (op === "steps") {
      ok = newSteps(face, ...args);
    } else if (op === "unlock") {
      ok = unlock(face, ...args);
    } else {
      throw new Error(`unknown operation ${op}`);
    }
    self.postMessage({ id, ok });
  } catch (e) {
    self.postMessage({ id, error: e?.message ?? String(e) });
  }
};
