// SPDX-License-Identifier: AGPL-3.0-only
// Handing in the month's ratings from the chat (ADR 0173, 0184): numbers
// only, without a name, proved like a petition's signature (petition.js) and
// sent without signer after a random wait. The chat keeps the ratings and
// says what is due ("chat.ratings-due" answers { month, report }); it hears
// "chat.ratings-handed" once a month is done with, one way or the other.
//
// It asks for a look into the camera, like a vote: the look opens the voting
// secret (ADR 0053). Offene Frage (ADR 0184): a report of numbers may need
// none; the recommendation is to keep it.
import * as V from "./chain.js";
import { randomHex } from "./wasm.js";
import { Left } from "../../native/unlock.js";

export const html = `
  <section class="screen" data-screen="ratings">
    <button class="back" data-back aria-label="Back">‹</button>
    <h2>Your ratings of this month</h2>
    <p>Only numbers go out: how often each kind of message came from verified people and from others. No name, no message, and nobody sees that they are yours.</p>
    <div class="cam" id="ratings-cam" hidden><video id="ratings-video" playsinline muted></video></div>
    <button class="btn primary" id="ratings-send" hidden>Hand in</button>
    <p class="sub" id="ratings-status" role="status"></p>
    <button class="btn" id="ratings-passport" hidden>Check my passport</button>
    <button class="btn" id="ratings-polls" data-go="polls" hidden>Take part in polls</button>
    <button class="link fine" id="ratings-now" hidden>Send now</button>
  </section>`;

/** Why the ledger refused: 60 not open, 61 handed in already, 62 proof, 63 numbers. */
const refused = (e) => /Custom error: (\d+)/.exec(`${e?.data ?? ""} ${e?.message ?? e}`)?.[1];

/** `help` is what the feature's polls already have: { withKey, keys, pages, opened, passport, wait, words }. */
export function installRatings(core, help) {
  const { bus, words: W, device: D } = core;
  const t = W.t;
  const $ = (sel) => document.querySelector(sel);
  const say = (text) => { $("#ratings-status").textContent = text; };
  let busy = false;

  const due = async () => (await bus.emit("chat.ratings-due"))[0] ?? null;
  const handed = (month) => bus.emit("chat.ratings-handed", month);

  async function paint() {
    if (busy) return;
    $("#ratings-send").hidden = $("#ratings-passport").hidden = $("#ratings-polls").hidden = $("#ratings-now").hidden = true;
    say("");
    try {
      if (!(await due())) return say(t("There is nothing to hand in."));
      $("#ratings-send").hidden = false;
    } catch (e) { say(help.words(e)); }
  }

  /** Done with `month`: nothing more to send, and why. */
  async function done(month, why) {
    await handed(month);
    $("#ratings-send").hidden = true;
    say(why);
  }

  async function send() {
    const btn = $("#ratings-send");
    busy = btn.disabled = true;
    $("#ratings-passport").hidden = $("#ratings-polls").hidden = true;
    try {
      const report = await due();
      if (!report) return say(t("There is nothing to hand in."));
      const raw = await D.read(V.ratingsRoundAt());
      const round = raw ? V.decodeRatingsRound(raw) : null;
      if (round && round.month > report.month) return await done(report.month, t("That month is closed already."));
      if (!round || round.month !== report.month || Date.now() / 1000 >= round.until) return say(t("The network does not take them yet. Try again another day."));
      const mine = await help.keys();
      if (!mine.length) {
        $("#ratings-polls").hidden = false;
        return say(t("To hand them in, this phone has to take part in polls."));
      }
      const leaves = V.censusOf(round, await help.pages(round.censusSize));
      const key = mine.find((k) => leaves.includes(k.commitment));
      if (!key) return await done(report.month, t("This phone came to the polls after the list for this month was made. Next month it counts."));
      if (!(await help.opened(say, "ratings"))) return;
      D.useCheck(); // as with a vote: a passport check opens one thing
      const m = await help.withKey();
      const made = m.run("ratings", {
        genesis: String(D.current().audience).replace(/^0x/, ""), month: report.month, report: report.report,
        secret: key.secret, root: round.root, leaves, random: randomHex(32),
      });
      btn.hidden = true;
      say(t("Ready. It goes out within minutes, so that the moment does not point to you – keep this screen open."));
      await help.wait($("#ratings-now"));
      say(t("Sending…"));
      try {
        await D.submitBare(Uint8Array.from(made.call.match(/../g), (h) => parseInt(h, 16)));
      } catch (e) {
        // Handed in already, or numbers this ledger does not take: done with either way.
        if (["61", "63"].includes(refused(e))) return await done(report.month, t("The network did not take them: this month is done."));
        throw e;
      }
      // Only what a block holds is handed in (ADR 0173); what is lost on the
      // way is sent again another time, and the ledger takes one.
      const at = V.ratingsHandedAt(report.month, made.nullifier);
      if (!(await D.waitFor(async () => !!(await D.read(at)), 90))) return say(t("Sent. The network has not shown it yet – look again in a minute."));
      await done(report.month, t("Handed in. Thank you."));
    } catch (e) {
      if (!(e instanceof Left)) say(help.words(e));
    } finally {
      busy = btn.disabled = false;
    }
  }
  $("#ratings-send").addEventListener("click", send);
  $("#ratings-passport").addEventListener("click", help.passport);

  return paint;
}
