// SPDX-License-Identifier: AGPL-3.0-only
// Kudos (rule 38, 45; task 2.38): {units} given to a site or a person whose
// work one values – never a sale. Two halves:
// - Your kudos button: the link a creator puts on their own site (by hand, or
//   with the WordPress plugin in integrations/wordpress/). It carries the
//   same payment code as the Receive screen (device.payCode), without an
//   amount: the giver chooses.
// - A visitor who follows such a link: the app keeps whom it names until the
//   home screen, asks there, and hands over to the wallet ("wallet.give"),
//   which sends and writes "Kudos to …" in the history.
// Keeps (prefixed "kudos."): "waiting" – the person a followed link named,
// until given or put aside.
export const manifest = Object.freeze({
  id: "kudos",
  title: "Kudos",
  screens: ["kudos"],
  entries: [],
  settings: [{ label: "Your kudos button", go: "kudos" }],
  parts: ["home.top"],
  rules: [],
  uses: ["toast", "words", "store", "bus", "account.name", "device.on", "device.hasKey", "device.payCode", "device.readCode"],
  events: { on: ["core.screen.home"], emit: ["wallet.give"] },
});

export const html = `
  <section class="screen" data-screen="kudos">
    <button class="back" data-back aria-label="Back">‹</button>
    <h2>Your kudos button</h2>
    <p>Put it on your website, blog or channel. Whoever likes your work can give you {units} for it – as thanks, not as payment for something sold.</p>
    <div id="kudos-mine" hidden>
      <label class="label" for="kudos-link">Your kudos link</label>
      <input id="kudos-link" class="field small" readonly spellcheck="false">
      <button class="btn" id="kudos-copy">Copy the link</button>
      <p class="sub">WordPress: install the plugin “Kudos button” and paste the link into its settings. Any other site: make a button or a picture that leads to this link.</p>
      <p class="fine">The link names your account and your name as shown here. It asks for no amount.</p>
    </div>
    <p class="sub" id="kudos-none" hidden>Your button needs an account on a network. The demo has no link to give.</p>
  </section>`;

export const parts = {
  "home.top": `
    <div class="card" id="kudos-waiting" hidden>
      <p class="label">Kudos</p>
      <p id="kudos-waiting-text"></p>
      <div class="row">
        <button class="btn small primary" id="kudos-give">Give kudos</button>
        <button class="btn small" id="kudos-later">Not now</button>
      </div>
    </div>`,
};

/** The link of a kudos button: the web app (`web`, core/words.js) with the payment code. */
export const kudosLink = (web, code) => `${web}?give=${encodeURIComponent(code)}`;

/** Whom a followed link names: { name, account, sameService } or null (no kudos link, or not a payment code). */
export function named(search, readCode, someone = "Someone") {
  const given = new URLSearchParams(search).get("give");
  if (!given) return null;
  const code = readCode(given);
  if (code?.what !== "pay") return null;
  return { name: code.name.trim().slice(0, 60) || someone, account: code.account, sameService: code.sameService };
}

export function install(core) {
  const { toast, store, bus, account, words: W, device: D } = core;
  const t = W.t;
  const $ = (sel) => document.querySelector(sel);
  const real = () => D.on() && D.hasKey();

  // A followed link: keep whom it names and take it off the address, so a
  // reload does not ask again.
  const q = new URLSearchParams(location.search);
  if (q.has("give")) {
    const who = named(location.search, D.readCode, t("Someone"));
    if (who && !who.sameService) toast(t("That kudos button belongs to another network."));
    else if (who) store.set("waiting", JSON.stringify({ name: who.name, account: who.account }));
    q.delete("give");
    const rest = q.toString();
    history.replaceState(null, "", location.pathname + (rest ? `?${rest}` : "") + location.hash);
  }
  const waiting = () => { try { return JSON.parse(store.get("waiting") ?? "null"); } catch { return null; } };

  function paintWaiting() {
    const w = waiting();
    $("#kudos-waiting").hidden = !w;
    if (w) $("#kudos-waiting-text").textContent = t("{name} has a kudos button. Give them some of your {units}?", { name: w.name });
  }
  bus.on("core.screen.home", paintWaiting);
  $("#kudos-give").addEventListener("click", () => {
    const w = waiting();
    store.del("waiting");
    paintWaiting();
    if (w) bus.emit("wallet.give", { name: w.name, account: w.account, kind: "kudos" }).catch(() => toast(t("Sending is not possible here.")));
  });
  $("#kudos-later").addEventListener("click", () => { store.del("waiting"); paintWaiting(); });

  function kudos() {
    $("#kudos-mine").hidden = !real();
    $("#kudos-none").hidden = real();
    if (real()) $("#kudos-link").value = kudosLink(W.web, D.payCode(account.name()));
  }
  $("#kudos-copy").addEventListener("click", async () => {
    try {
      await navigator.clipboard.writeText($("#kudos-link").value);
      toast(t("Copied."));
    } catch {
      $("#kudos-link").select();
      toast(t("Select the link and copy it."));
    }
  });

  return { render: { kudos } };
}
