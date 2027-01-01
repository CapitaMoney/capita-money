// SPDX-License-Identifier: AGPL-3.0-only
// Verification (ADR 0021, 0024, 0025; docs/app-full.md step 5): which ways
// this device has, the document, the check of chip and face, and the
// hand-over to a phone. Real on a test network; the demo verifies at a tap.
// Words only – no keys, addresses or codes are ever shown; QR codes carry
// them.
//
// Sends "verify.done" { onLedger } once a person is verified – the wallet
// books the welcome gift it brought (an answer false: the demo could not verify) –
// then shows the "verified" screen. Hears "verify.for" { account, name, box }:
// check someone else's document on this phone (features/helper). With `take`
// the answer goes to that function instead of a box, and `back` names the
// screen it came from; with `born` the person has no document (ADR 0195).
//
// Behind a front desk (ADR 0056) the answer comes later: keeps (prefixed
// "verify.") "waiting" – the session, the key that opens the answer, when it
// was sent – until the person is verified or told why not. The home screen
// looks for the answer when it is opened; no timer, no push server.
import { chipReader, cancelChip } from "../../native/chip.js";
import { phoneCheckPossible } from "../../native/phone.js";
import { answerBefore, deskAnswer, verifyWithDocument, verifyWithoutDocument } from "../../native/verify.js";
import { openAnswer } from "../../native/desk.js";
import { VERIFIED_ID, ask as askNotify, canAsk, schedule } from "../../native/reminder.js";
import { openCamera, close as closeCamera } from "../../native/film.js";

export const manifest = Object.freeze({
  id: "verify",
  title: "Verification",
  room: "you",
  screens: ["verify", "doc", { id: "check", alone: true }, "handover", "held", "double", "queued"],
  entries: [{ room: "you", label: "Verification", go: "verify" }],
  steps: { id: "verify" },
  parts: [],
  rules: ["identity", "verification"],
  uses: [
    "go", "toast", "words", "store", "need", "bus", "news", "task", "account.name", "ui",
    "device.on", "device.current", "device.account", "device.checkFor", "device.put", "device.take",
    "device.present", "device.putFace", "device.takeFace", "device.newBox", "device.verifyCode", "device.waitFor", "device.wordFor",
  ],
  events: { on: ["verify.for", "core.look"], emit: ["verify.done"] },
});

export const parts = {};

export const html = `
  <section class="screen" data-screen="verify">
    <button class="back" data-back aria-label="Back">‹</button>
    <h2>Verify once</h2>
    <p>We check that you are a real person with only one account. Then the check forgets you: no copy of your documents is kept.</p>
    <div class="card">
      <p class="label">You receive</p>
      <p class="amount mid"><span>Your welcome gift</span><small>after a week</small></p>
      <p>Then {units} by your age on every birthday – as many as sales between members cover.</p>
      <p class="label">It costs</p>
      <p>Nothing.</p>
    </div>
    <div class="grow"></div>
    <div class="ways" id="verify-ways"></div>
    <button class="link" data-back>Not now</button>
  </section>

  <!-- verification: the document, then the chip, then the face (ADR 0021, 0024) -->
  <section class="screen" data-screen="doc">
    <button class="back" data-back aria-label="Back">‹</button>
    <h2 id="doc-title">Your document</h2>
    <p class="sub" id="doc-for" hidden></p>
    <div class="row" role="group" aria-label="Document">
      <button class="btn small" type="button" data-doc="passport" aria-pressed="true">Passport</button>
      <button class="btn small" type="button" data-doc="card" aria-pressed="false">ID card</button>
    </div>
    <form id="doc-form" autocomplete="off">
      <div class="fields" data-fields="mrz">
        <label class="label" for="doc-number">Document number</label>
        <input id="doc-number" class="field small" autocapitalize="characters" maxlength="12" spellcheck="false" required>
        <label class="label" for="doc-born">Date of birth</label>
        <input id="doc-born" class="field small" type="date" required>
        <label class="label" for="doc-expiry">Valid until</label>
        <input id="doc-expiry" class="field small" type="date" required>
      </div>
      <div class="fields" data-fields="can" hidden>
        <label class="label" for="doc-can">The six digits on the front</label>
        <input id="doc-can" class="field small" inputmode="numeric" maxlength="6" pattern="[0-9]{6}">
        <button type="button" class="link" id="doc-mrz">Use the numbers on the back instead</button>
      </div>
      <p class="fine">Only to open the chip. Not kept, not sent.</p>
      <!-- it opens votes (ADR 0053) -->
      <p class="fine" id="doc-print">Your phone keeps a print of your face from the chip, so that only you can vote with it. It never leaves this phone.</p>
      <p class="fine" id="doc-print-theirs" hidden>Their phone gets a print of their face from the chip, so that only they can vote with it. It travels sealed; this phone keeps nothing.</p>
      <!-- face dedup (ADR 0030): only when the identity service has it on -->
      <label class="choice" id="doc-dedup" hidden>
        <input type="checkbox" id="doc-dedup-yes">
        <span>I agree: the identity service keeps a sealed print of the face on the document's chip, to find a second account of the same person. No photo, no name. It is forgotten when the account closes.</span>
      </label>
      <p class="fine warn" id="doc-note" hidden>A German ID card does not let anyone but the authorities read its photo. Use a passport – the ID card with its PIN comes later.</p>
      <div class="grow"></div>
      <button class="btn primary" type="submit">Continue</button>
    </form>
  </section>

  <section class="screen center" data-screen="check">
    <div class="cam" id="check-cam" hidden><video id="check-video" playsinline muted></video></div>
    <div class="tick" id="check-icon" aria-hidden="true">◎</div>
    <h2 id="check-say">One moment …</h2>
    <p class="sub" id="check-sub"></p>
    <!-- same name and birthday as an account that exists (ADR 0051) -->
    <div id="check-ask" hidden>
      <p id="ask-why">Someone with the same name and birthday has an account already.</p>
      <p class="sub">If it was yours, its {units} move here after 7 days. If not, a person of the association checks this first.</p>
    </div>
    <div class="grow"></div>
    <button class="btn primary" id="before-yes" hidden>Yes, I had one</button>
    <button class="btn" id="before-no" hidden>No, never</button>
    <button class="btn primary" id="check-done" hidden>Done</button>
    <button class="btn" id="check-again" hidden>Try again</button>
    <button class="link" id="check-cancel">Cancel</button>
  </section>

  <!-- left at the front desk (ADR 0056) -->
  <section class="screen center" data-screen="queued">
    <div class="tick" aria-hidden="true">✉</div>
    <h2>Your check is on its way</h2>
    <p>We'll notify you when you're verified – usually within a few hours.</p>
    <p class="fine">Your document's data are sealed: only the computer that checks them can open them, and it forgets them afterwards. No picture was sent.</p>
    <div class="grow"></div>
    <button class="btn" id="queued-notify" hidden>Allow notifications</button>
    <button class="btn primary" data-go="home">OK</button>
  </section>

  <!-- face dedup (ADR 0030): a person decides, never the machine -->
  <section class="screen center" data-screen="held">
    <div class="tick" aria-hidden="true">◷</div>
    <h2>A person checks this first</h2>
    <p id="held-face">This face looks like someone who has an account already. That can be twins, a lookalike or a mistake of the machine – so a person of the association looks at it, never the machine alone.</p>
    <p id="held-namesake" hidden>Someone with the same name and birthday has an account already. So that nobody loses theirs, a person of the association looks at your document in a short video call.</p>
    <p class="sub" id="held-contact"></p>
    <p class="fine">Nothing is lost. When the check is done, verify again.</p>
    <div class="grow"></div>
    <button class="btn primary" data-go="home">OK</button>
  </section>

  <section class="screen center" data-screen="double">
    <div class="tick" aria-hidden="true">①</div>
    <h2>One person, one account</h2>
    <p>This person holds an account already. The account that exists stays; this one cannot be verified.</p>
    <p class="fine">Lost the phone of the other account? Verify on a new phone with the document of that account: its {units} move over.</p>
    <div class="grow"></div>
    <button class="btn primary" data-go="home">OK</button>
  </section>

  <!-- a device that cannot check hands the check to a phone (ADR 0024, 0025) -->
  <section class="screen center" data-screen="handover">
    <button class="back" data-back aria-label="Back">‹</button>
    <h2>Verify with a phone</h2>
    <p>On a phone with {app} – your own or a helper's – open You, choose “Help someone verify” and scan this code.</p>
    <div class="qr" id="handover-qr" role="img" aria-label="Code for the phone"></div>
    <p class="sub" id="handover-state">Waiting for the phone …</p>
  </section>`;

const platform = () => globalThis.Capacitor?.getPlatform?.() ?? "web";

export function install(core) {
  const { go, toast, bus, task, account, ui, store, words: W, device: D } = core;
  const { plain, button, para } = ui;
  const $ = (sel) => document.querySelector(sel);
  const t = W.t;
  /** Tells the features that a person is verified; false if one says it could not be done. */
  const verified = async (onLedger) => !(await bus.emit("verify.done", { onLedger })).includes(false);

  // ------------------------------------------------------------ which ways this device has
  let target = null; // whom the next document check is for
  const theirs = () => !!(target.box || target.take);
  const origin = () => target?.back ?? (target?.box ? "helper" : "home");
  bus.on("verify.for", async (who) => {
    target = who;
    if (who.born) { check(null); return go("check", true); }
    // A phone that reads no chip shows its code to one that does.
    const reads = theirs() || (phoneCheckPossible() && (await chipReader().catch(() => "no")) !== "no");
    go(reads ? "doc" : "handover", true);
  });

  async function ways() {
    const box = $("#verify-ways");
    box.replaceChildren();
    if (!D.on()) {
      box.append(
        para(t("With your passport: your phone reads its chip and films your face – about two minutes. This demo is not connected to a network, so it verifies at a tap.")),
        button(t("Verify (demo)"), true, async () => {
          if (!(await verified(false))) return toast(t("Not enough {units} to pay the verification."));
          go("verified", true);
        }),
      );
      return;
    }
    if (waiting()) {
      box.append(
        para(t("Your check is on its way. We'll notify you when you're verified – usually within a few hours.")),
        button(t("OK"), true, () => go("home")),
      );
      return;
    }
    const reader = await chipReader().catch(() => "no");
    const canCheck = reader !== "no" && phoneCheckPossible() && (D.current().checks ?? []).includes("document");
    if (canCheck) {
      box.append(
        para(t("Your passport's chip and your face, on this phone – about two minutes.")),
        button(t("Use my passport"), true, () => { target = { account: D.account(), name: null, box: null }; go("doc"); }),
        button(t("Use a phone"), false, () => go("handover")),
      );
      if (reader === "off") box.append(para(t("Switch on NFC in the phone's settings first."), "warn"));
    } else {
      box.append(
        para(t("This device cannot read a passport chip. A phone with {app} – yours or a helper's – does it for this account.")),
        button(t("Use a phone"), true, () => go("handover")),
      );
    }
  }

  // ------------------------------------------------------------ the document
  let kind = "passport";
  let consent = false; // to face dedup, for the one check the form starts
  let dedupShown = false; // the service said so while checking
  let useCan = platform() !== "ios"; // iPhones open a chip only with the numbers
  function docFields() {
    document.querySelectorAll("[data-doc]").forEach((b) => b.setAttribute("aria-pressed", String(b.dataset.doc === kind)));
    const can = kind === "card" && useCan;
    $('[data-fields="mrz"]').hidden = can;
    $('[data-fields="can"]').hidden = !can;
    $("#doc-note").hidden = kind !== "card";
    for (const id of ["#doc-number", "#doc-born", "#doc-expiry"]) $(id).required = !can;
    $("#doc-can").required = can;
    const dedup = !!D.current()?.faceDedup || dedupShown;
    $("#doc-dedup").hidden = !dedup;
    $("#doc-dedup-yes").required = dedup;
  }
  document.querySelectorAll("[data-doc]").forEach((b) => b.addEventListener("click", () => { kind = b.dataset.doc; docFields(); }));
  $("#doc-mrz").addEventListener("click", () => { useCan = false; docFields(); });
  $("#doc-form").addEventListener("submit", (e) => {
    e.preventDefault();
    const can = kind === "card" && useCan;
    const key = can
      ? { can: $("#doc-can").value.trim() }
      : { documentNumber: $("#doc-number").value, birthDate: $("#doc-born").value, expiryDate: $("#doc-expiry").value };
    if (can && !/^\d{6}$/.test(key.can)) return $("#doc-can").focus();
    consent = $("#doc-dedup-yes").checked;
    // The numbers leave the form at once: nothing typed is kept.
    $("#doc-form").reset();
    useCan = platform() !== "ios";
    docFields();
    check(key);
    go("check", true);
  });

  // ------------------------------------------------------------ the check: chip, film, claim
  const say = (text, word) => {
    $("#check-say").textContent = text;
    $("#check-icon").textContent = { chip: "▭", wait: "◎", ask: "?" }[word] ?? "◉";
  };
  function checkView({ camera = false, done = false, again = false, cancel = true, ask = false } = {}) {
    for (const id of ["#check-ask", "#before-yes", "#before-no"]) $(id).hidden = !ask;
    $("#check-cam").hidden = !camera;
    $("#check-icon").hidden = camera;
    $("#check-done").hidden = !done;
    $("#check-again").hidden = !again;
    $("#check-cancel").hidden = !cancel;
  }
  /** Asks whether the person had an account before (ADR 0051); stops with the check. */
  let answered = null;
  const askBefore = (signal, found = true) => new Promise((resolve, reject) => {
    answered = resolve;
    signal.addEventListener("abort", () => reject(new DOMException("stopped", "AbortError")), { once: true });
    checkView({ ask: true });
    $("#ask-why").hidden = !found;
    if (target?.born) $("#ask-why").textContent = t("Someone who looks like this person has an account already.");
    say(t("Did you have an account before?"), "ask");
  });
  $("#before-yes").addEventListener("click", () => answered?.(true));
  $("#before-no").addEventListener("click", () => answered?.(false));
  /** Held for a person (face dedup, ADR 0030; namesakes, ADR 0051), or the double found: its own screen. */
  function heldScreen(code, message) {
    if (!["held", "held-namesake", "double-account"].includes(code)) return false;
    task.stop();
    const contact = /please contact (.+)$/.exec(message)?.[1];
    $("#held-contact").textContent = contact ? t("Write to {contact}; the person will ask to see the document.", { contact }) : "";
    $("#held-face").hidden = code !== "held";
    $("#held-namesake").hidden = code !== "held-namesake";
    go(code === "double-account" ? "double" : "held", true);
    return true;
  }
  /** Why the service checks nobody without a document here, or not this one (ADR 0195). */
  const WITHOUT = {
    "no-vouching": () => t("This identity service does not check people without a document."),
    "has-document": () => t("This account was verified with a document. Renew it with a document too."),
    "not-a-helper": () => t("This identity service does not know you as a helper."),
    "account-of-another-person": () => t("This account belongs to somebody who looks different."),
  };
  async function check(key) {
    // Leaving the screen while the chip is read stops the reader too.
    const signal = task.run("check", () => cancelChip().catch(() => {}));
    const video = $("#check-video");
    let stream = null;
    const helping = theirs();
    let face = null; // the print of the chip photo, for the person's own phone
    $("#check-sub").textContent = helping && target.name ? t("For {name}", { name: target.name }) : "";
    checkView();
    say(t("One moment …"), "wait");
    try {
      const who = D.checkFor(target.account);
      const answer = await (target.born ? verifyWithoutDocument : verifyWithDocument)({
        ...who,
        born: target.born, sign: (tag) => D.wordFor(tag, t("You filmed this person")),
        key, video, say, dedupConsent: consent,
        seen: (what) => { face = what; },
        // Only at a front desk: asked first, because its answer comes later.
        before: async () => {
          if (helping) throw new Error(t("This identity service answers after some hours. Please verify on the phone of the person."));
          const before = await askBefore(signal, false);
          checkView();
          return before;
        },
        // Sent is sent, also if the person leaves the screen meanwhile.
        keep: (w) => {
          if (w) store.set("waiting", JSON.stringify({ ...w, service: who.service, face })); else store.del("waiting");
          result = null;
        },
        camera: async () => { stream = await openCamera(video); checkView({ camera: true }); },
      }).catch(async (e) => {
        if (e.code !== "ask-before" || !e.question) throw e;
        closeCamera(stream); stream = null;
        const before = await askBefore(signal, true);
        checkView();
        say(t("One moment …"), "wait");
        return answerBefore(who.service, e.question, before);
      });
      closeCamera(stream); stream = null;
      if (answer.waiting) {
        remind();
        if (signal.aborted) return;
        task.stop();
        return go("queued", true);
      }
      if (signal.aborted) return;
      if (target.take) return await target.take(answer); // leads to another screen; if it fails, said below
      checkView({ cancel: false });
      if (helping) {
        say(t("Handing over …"), "wait");
        if (face && target.key) await D.putFace(target.box, target.key, face);
        await D.put(target.box, "claim", answer);
        say(t("Done"), "ok");
        $("#check-sub").textContent = target.name ? t("{name}'s {app} finishes by itself.", { name: target.name }) : t("The other device finishes by itself.");
      } else {
        say(t("Almost there …"), "wait");
        await D.present(answer, face);
        await verified(true);
        // The ledger set the welcome gift aside (paid at once, or after the
        // new-member hold, ADR 0044): say so, and what comes next.
        task.stop();
        return go("verified", true);
      }
      $("#check-icon").textContent = "✓";
      checkView({ done: true, cancel: false });
    } catch (e) {
      closeCamera(stream);
      const why = (target.born && WITHOUT[e.code]?.()) || plain(e);
      if (!why || signal.aborted) return;
      if (heldScreen(e.code, e.message)) return;
      if (e.code === "consent") { dedupShown = true; docFields(); }
      checkView({ again: true });
      say(t("Not verified"), "no");
      $("#check-sub").textContent = why;
    }
  }
  $("#check-cancel").addEventListener("click", () => { cancelChip().catch(() => {}); task.stop(); go(origin(), true); });
  $("#check-again").addEventListener("click", () => go(target?.born ? origin() : "doc", true));
  $("#check-done").addEventListener("click", () => go("home", true));

  // ------------------------------------------------------------ left at the front desk (ADR 0056)
  /** How often the desk is asked at most. */
  const LOOK_MS = 60 * 1000;
  /** When the phone reminds to look: "usually within a few hours". */
  const REMIND_MS = 4 * 3600 * 1000;
  let looked = 0;
  let result = null; // the opened answer, in memory only: it holds the birthday
  function waiting() { try { return JSON.parse(store.get("waiting")); } catch { return null; } }
  function remind() {
    const w = waiting();
    schedule(VERIFIED_ID, t("Your verification"), w ? w.at + REMIND_MS : null, t("It may be done by now: open {app} and have a look."));
  }
  $("#queued-notify").addEventListener("click", async () => {
    await askNotify();
    $("#queued-notify").hidden = true;
    remind();
  });
  function paintQueue() {
    const w = waiting(), verifiedNow = result?.status === 200;
    core.news("desk", !w ? null : !result
      ? { kind: "step", tag: "waits", title: t("Your verification"), text: t("We'll notify you when you're verified – usually within a few hours.") }
      : {
        kind: "arrived", tag: "done", title: t("Your verification"),
        text: verifiedNow ? t("Checked. One more tap and you are verified.") : result.body.message,
        do: [{ label: verifiedNow ? t("Finish") : t("Continue"), run: finish }],
      });
  }
  async function lookAtDesk() {
    paintQueue();
    const w = waiting();
    if (!w || result || !(D.on() && D.hasKey()) || Date.now() - looked < LOOK_MS) return;
    looked = Date.now();
    try {
      const a = await deskAnswer(w.service, w.session);
      if (a.state === "waiting") return;
      result = a.state === "done" && a.sealed ? await openAnswer(w.key, w.session, a.sealed)
        : { status: 410, body: { error: "gone", message: t("This check could not be used. Please verify again.") } };
      schedule(VERIFIED_ID, "", null);
    } catch { /* no network now: the next look will tell */ }
    paintQueue();
  }
  function forgetWaiting() {
    const w = waiting();
    store.del("waiting");
    result = null;
    if (w) deskAnswer(w.service, w.session, true).catch(() => { /* it deletes the answer by itself later */ });
    paintQueue();
  }
  async function finish() {
    if (!result) return;
    const { status, body } = result;
    if (status !== 200) {
      forgetWaiting();
      if (!heldScreen(body.error, body.message)) go("verify");
      return;
    }
    // The look into the camera was hours ago: it opens no vote now.
    await D.present(body, waiting()?.face, true);
    forgetWaiting();
    await verified(true);
    go("verified");
  }
  bus.on("core.look", lookAtDesk);

  // ------------------------------------------------------------ hand-over: this device waits for a phone
  async function handover() {
    const signal = task.run("handover");
    const box = D.newBox(), key = D.newBox();
    ui.drawQr($("#handover-qr"), D.verifyCode(box, account.name(), key));
    $("#handover-state").textContent = t("Waiting for the phone …");
    try {
      // The code lives ten minutes (ADR 0025).
      const answer = await D.waitFor(() => D.take(box, "claim"), 600, signal);
      if (!answer) { $("#handover-state").textContent = t("The code ran out. Go back and try again."); return; }
      $("#handover-state").textContent = t("Checked. Confirm on this device …");
      await D.present(answer, await D.takeFace(box, key));
      await verified(true);
      task.stop();
      go("verified", true);
    } catch (e) {
      const why = plain(e);
      if (why && !signal.aborted) $("#handover-state").textContent = why;
    }
  }

  return {
    render: {
      verify: ways,
      held() {},
      double() {},
      async queued() { $("#queued-notify").hidden = !(await canAsk()); },
      doc: core.need(() => {
        if (!target) target = { account: D.account(), name: null, box: null };
        $("#doc-title").textContent = theirs() ? t("Their document") : t("Your document");
        $("#doc-for").hidden = !target.name;
        $("#doc-print").hidden = theirs();
        $("#doc-print-theirs").hidden = !target.box;
        $("#doc-for").textContent = target.name ? t("Verifying {name}", { name: target.name }) : "";
        docFields();
      }),
      handover: core.need(handover),
      check() { if (task.running() !== "check") go("home", true); },
    },
  };
}
