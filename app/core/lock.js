// SPDX-License-Identifier: AGPL-3.0-only
// One lock for everything that is not open yet (task 2.90, ADR 0180): the
// thing is there, grey; a tap says in one sentence what opens it, with one
// button to that step, and afterwards the person is back where they were.
// Which step opens what: RULES.unlock (rules/app.toml). This is only the
// sign on the door: vote and money are locked by the ledger.
//
// Markup says data-lock="vote"; the core paints and catches the tap.
import { RULES } from "./rules.js";

/** The steps, one after the other. */
export const STEPS = Object.freeze(["visitor", "email", "id"]);

/** What a tap says, per missing step: title, one sentence, the button to the step (English; core/index.js puts them into the language). */
export const SAYS = Object.freeze({
  email: ["Almost there", "This opens with your e-mail address. Afterwards you are back here.", "Go on"],
  // the same step where no address is asked for, or it is confirmed already
  account: ["Almost there", "This opens with an account of your own; only a name is asked. Afterwards you are back here.", "Go on"],
  id: ["Open to verified people", "This opens once you are verified: free, about two minutes. Afterwards you are back here.", "Verify"],
  later: ["Opens later", "Nobody can use this yet. Nothing is asked of you until then.", null],
});

/**
 * The step missing for `what`: null (open), "email", "id" or "later" (nobody
 * can use it yet: then nobody is sent to verify for nothing).
 * `reached(step)`: whether this person has done it.
 */
export function missing(what, { reached, table = RULES.unlock }) {
  const step = table[what];
  if (step === undefined) throw new Error(`no lock "${what}" in rules/app.toml`);
  if (step === "later") return "later";
  for (const s of STEPS.slice(1, STEPS.indexOf(step) + 1)) if (!reached(s)) return s;
  return null;
}
