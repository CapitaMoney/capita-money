// SPDX-License-Identifier: AGPL-3.0-only
// The funnel notice (owner H3, verification.md §9.7; ADR 0046). The chain
// counts, in the open, how many accounts passed almost all of their latest
// payout to the same address (pallet-capita-funnel). This feature reads
// the account's own record and its receiver's number – nothing leaves the
// phone – and from `funnel.notice_from` senders on shows a private notice
// on the home screen: where the payout went, that the person may stop at
// any time, and how to take the account back (A5, A6: remove unknown
// devices; verify again on a phone of one's own, which locks the account at
// once and moves it after a week). Nobody is punished; {units} already sent
// stay where they went.
// Keeps (prefixed "funnel."): "fine" – the payout and receiver the person
// called fine ("All is well"), until the next one.
import { at, decodePass, decodeSenders, notice } from "./chain.js";
import { RULES } from "./rules.js";
import { fromHex } from "../../chain/keys.js";

export const manifest = Object.freeze({
  id: "funnel",
  title: "Funnel notice",
  screens: ["funnel"],
  entries: [],
  settings: [],
  parts: ["home.top"],
  rules: ["funnel"],
  uses: ["store", "bus", "words", "device.on", "device.hasKey", "device.account", "device.read"],
  events: { on: ["core.screen.home"], emit: [] },
});

export const html = `
  <section class="screen" data-screen="funnel">
    <button class="back" data-back aria-label="Back">‹</button>
    <h2>Your account is yours</h2>
    <p>Almost all of your last payout went to an address that many others pass theirs to as well. If you do this freely – for a cause, for your household – all is well.</p>
    <p>If somebody makes you pass it on, bought your account or holds your phone: you can stop at any time. Nobody punishes you for it, and nobody but you sees this.</p>
    <div class="card">
      <p class="label">Someone else uses your account</p>
      <p>Remove every device you do not know.</p>
      <button class="btn small" data-go="devices">Your devices</button>
    </div>
    <div class="card">
      <p class="label">Someone holds your phone</p>
      <p>Install {app} on a phone of your own and verify again. Your account is locked at once – nobody can spend from it – and moves to your new phone after a week.</p>
    </div>
    <p class="fine">{units} already sent stay where they went.</p>
  </section>`;

export const parts = {
  "home.top": `
    <div class="card" id="funnel-notice" hidden>
      <p class="label">Only you see this</p>
      <p id="funnel-text"></p>
      <div class="row">
        <button class="btn small primary" data-go="funnel">Take back my account</button>
        <button class="btn small" id="funnel-fine">All is well</button>
      </div>
    </div>`,
};

/** How often the home screen asks the chain at most. */
const EVERY_MS = 10 * 60 * 1000;

export function install(core) {
  const { store, bus, words: W, device: D } = core;
  const t = W.t;
  const $ = (sel) => document.querySelector(sel);
  let shown = null;
  let asked = 0;
  let asking = false;

  function paint() {
    const show = shown && store.get("fine") !== shown.key;
    $("#funnel-notice").hidden = !show;
    if (show) {
      $("#funnel-text").textContent = shown.others === 1
        ? t("Almost all of your last payout went to one address. 1 other person passes almost all of theirs to the same address.")
        : t("Almost all of your last payout went to one address. {n} other people pass almost all of theirs to the same address.", { n: shown.others });
    }
  }

  async function look() {
    paint();
    if (!(D.on() && D.hasKey()) || asking || Date.now() - asked < EVERY_MS) return;
    asking = true;
    try {
      const pass = decodePass(await D.read(at.pass(D.account())));
      const senders = pass?.passed && pass.to ? decodeSenders(await D.read(at.senders(fromHex(pass.to)))) : 0;
      shown = notice(pass, senders, RULES.noticeFrom);
      asked = Date.now();
    } catch {
      // No network now: the home screen keeps what it saw last.
    } finally {
      asking = false;
    }
    paint();
  }
  bus.on("core.screen.home", look);
  $("#funnel-fine").addEventListener("click", () => {
    if (shown) store.set("fine", shown.key);
    paint();
  });

  return { render: {} };
}
