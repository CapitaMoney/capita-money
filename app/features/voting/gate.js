// SPDX-License-Identifier: AGPL-3.0-only
// Whether the voter may vote now (ADR 0053), apart from screens, clock and
// camera, so that every way through it is tested (tests/votelook.test.mjs).
// It never ends in a final no: every refusal says what to do next.
import { Left } from "../../native/unlock.js";

/**
 * `needed`: this network checks documents, or this phone holds a print.
 * `onPhone`: this is the app on a phone. `checked`: a full check passed just
 * now. `kept`: the face print of this account. `look()`: the look into the
 * camera. Answers { open } or { open: false, why, passport } – `passport`:
 * offer the check of the passport. `t`: the core's words.
 */
export async function gate({ t, needed, onPhone, checked, kept, look }) {
  if (!needed || checked) return { open: true };
  const no = (why, passport = true) => ({ open: false, why, passport });
  if (!onPhone) return no(t("Vote in the {app} app on your phone: it asks for a look into the camera, so that nobody votes with accounts they collected."), false);
  if (!kept) return no(t("To vote, this phone has to know your face. Check your passport once, then vote."));
  try {
    if (await look()) return { open: true };
    return no(t("Your face was not recognised this time. Try again in better light, or check your passport: it opens your vote as well."));
  } catch (e) {
    if (e instanceof Left) throw e;
    if (e?.name === "NotAllowedError") return no(t("The camera is needed for a look at you. Allow it in the phone's settings, or check your passport."));
    return no(t("The look into the camera did not work. Try again, or check your passport: it opens your vote as well."));
  }
}
