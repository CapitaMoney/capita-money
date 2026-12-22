// SPDX-License-Identifier: AGPL-3.0-only
// The look into the camera that opens a vote (owner H1, ADR 0053): the steps
// are made here, filmed as in a document check (film.js) and compared with
// the face print this phone kept from its last document check. No document,
// and no word to anybody: the identity service does not learn that somebody
// is about to vote. (Only if the phone threw its copy of the two public
// models away are they fetched again.)
import { t } from "../core/words.js";
import { faceCheck } from "./ondevice.js";
import { filmMoves } from "./film.js";
import { b64 } from "./phone.js";

/** What the person can do better, per word of the module (`unlock`, `why`). */
export const WHY = Object.freeze({
  blink: "The closed eyes were not seen. Close them for a moment when asked.",
  unseen: "Your face was not seen well enough. Hold the phone closer, in good light.",
  several: "More than one face was seen. Be alone in the picture.",
  flat: "Turn your head a little further.",
  other: "Your face was not recognised. Try it in better light.",
  steps: "The movements were not seen in one take. Follow the steps slowly.",
});

const wait = (ms) => new Promise((r) => setTimeout(r, ms));

/**
 * Up to `kept.rules.tries` looks. `kept`: what device.face() answers;
 * `camera()` opens the camera into `video`. Answers whether the voter was
 * recognised; throws if the screen was left (`signal`) or the check could
 * not run.
 */
export async function lookIntoCamera({ kept, service, video, say, camera, signal, check = faceCheck, film = filmMoves, pause = wait }) {
  const left = () => { if (signal?.aborted) throw new DOMException("stopped", "AbortError"); };
  const { rules, print } = kept;
  const face = check();
  try {
    say(t("One moment …"));
    await face.prepare(service, rules.models);
    left();
    await camera();
    left();
    for (let more = rules.tries; more > 0; more--) {
      const { steps } = await face.steps(b64(crypto.getRandomValues(new Uint8Array(16))), rules);
      const frames = await film({ video, moves: steps, say });
      left();
      say(t("Checking on this phone …"));
      const { passed, why } = await face.unlock(steps, rules, print, frames);
      left();
      if (passed) return true;
      if (more > 1) {
        say(t("{why} Once more, please.", { why: t(WHY[why] ?? WHY.steps) }));
        await pause(3000);
        left();
      }
    }
    return false;
  } finally {
    face.close();
  }
}
