// SPDX-License-Identifier: AGPL-3.0-only
// Helping someone verify (ADR 0024, 0025): this phone scans the code on the
// other person's Verify screen, then checks their document and face for
// their account. The check itself is the verify feature's: this one asks
// for it with "verify.for". A new device's code scanned here goes on to the
// devices feature ("devices.link").
import { phoneCheckPossible } from "../../native/phone.js";

export const manifest = Object.freeze({
  id: "helper",
  title: "Help someone verify",
  screens: ["helper"],
  room: "you",
  entries: [{ room: "you", label: "Help someone verify", go: "helper" }],
  parts: [],
  rules: ["identity"],
  uses: ["go", "toast", "words", "scan", "bus", "device.on", "device.fromHexAccount"],
  events: { on: [], emit: ["verify.for", "devices.link"] },
});

export const html = `
  <section class="screen" data-screen="helper">
    <button class="back" data-back aria-label="Back">‹</button>
    <h2>Help someone verify</h2>
    <p>Your phone reads their passport and films their face. The identity service checks both and forgets them – your phone keeps nothing either.</p>
    <div class="card">
      <p class="label">They have {app}</p>
      <p>They open Verify and choose “Use a phone”. Scan the code they show – it can be your own laptop too.</p>
      <button class="btn primary" id="helper-scan">Scan their code</button>
    </div>
    <div class="card muted">
      <p class="label">They have no phone</p>
      <p>Coming later: an account they use by showing their passport and face at a helper, each time.</p>
    </div>
    <p class="fine" id="helper-note"></p>
  </section>`;

export function install(core) {
  const { go, toast, bus, words: W, device: D } = core;
  const t = W.t;
  const $ = (sel) => document.querySelector(sel);
  // A request nobody hears (that feature is off) is said, not swallowed.
  const ask = async (name, data, otherwise) => {
    if (!(await bus.emit(name, data)).length) { toast(otherwise); go("helper", true); }
  };

  $("#helper-scan").addEventListener("click", () => core.scan(t("Scan their code"), t("The code on their Verify screen."), (code) => {
    if (code.what === "verify") {
      ask("verify.for", { account: D.fromHexAccount(code.account), name: code.name, box: code.box, key: code.key }, t("This app cannot check documents."));
    } else if (code.what === "link") {
      ask("devices.link", { code }, t("This app cannot add devices."));
    } else if (code.what === "library") {
      toast(t("That code hands over purchases: scan it in the market, in “Your library”."));
      go("helper", true);
    } else {
      toast(t("That is a payment code. Ask for the code on their Verify screen."));
      go("helper", true);
    }
  }));

  return {
    render: {
      helper() {
        $("#helper-note").textContent = phoneCheckPossible() ? "" : t("This device cannot read passports: helpers need the {app} app on a phone with NFC.");
        $("#helper-scan").disabled = !phoneCheckPossible() || !D.on();
      },
    },
    entries: manifest.entries.map((e) => ({ ...e, visible: () => D.on() })),
  };
}
