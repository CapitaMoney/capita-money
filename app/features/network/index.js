// SPDX-License-Identifier: AGPL-3.0-only
// Joining and leaving a test network (ADR 0020, 0033): the chain address
// (a node, or a chain description for the light client) and the identity
// service. The connection itself is the core's (core/device.js); this is
// the screen for it. A link with ?node=…&service=… fills it in (for testers).
export const manifest = Object.freeze({
  id: "network",
  title: "Test network",
  screens: [{ id: "network", account: "any" }],
  entries: [],
  settings: [],
  parts: ["welcome.end", "settings.end"],
  rules: [],
  uses: [
    "go", "toast", "words", "account.name", "ui.plain",
    "device.on", "device.current", "device.connect", "device.hasKey", "device.makeKey", "device.ensureOpen", "device.forget",
  ],
  events: {},
});

export const html = `
  <section class="screen" data-screen="network">
    <button class="back" data-back aria-label="Back">‹</button>
    <h2>Test network</h2>
    <p>For testing with the people who build {app}: a test chain and an identity service on a computer near you. Test money only.</p>
    <form id="net-form" autocomplete="off">
      <label class="label" for="net-node">Chain address</label>
      <input id="net-node" class="field small" inputmode="url" spellcheck="false" placeholder="http://192.168.1.20:9944" required>
      <label class="label" for="net-service">Identity service address</label>
      <input id="net-service" class="field small" inputmode="url" spellcheck="false" placeholder="http://192.168.1.20:8787" required>
      <p class="sub" id="net-state"></p>
      <div class="grow"></div>
      <button class="btn primary" type="submit">Connect</button>
    </form>
    <button class="link" id="net-leave" hidden>Leave the test network</button>
  </section>`;

export const parts = {
  "welcome.end": `
    <button class="link fine" data-go="network">Test network</button>`,
  "settings.end": `
    <button class="link fine" data-go="network">Test network</button>`,
};

export function install(core) {
  const { go, toast, account, ui, words: W, device: D } = core;
  const t = W.t;
  const $ = (sel) => document.querySelector(sel);

  function network() {
    const c = D.current();
    if (D.on() || !$("#net-node").value) {
      $("#net-node").value = c?.node ?? "";
      $("#net-service").value = c?.service?.replace(/\/$/, "") ?? "";
    }
    $("#net-state").textContent = D.on() ? t("Connected.") : "";
    $("#net-leave").hidden = !D.on();
  }
  $("#net-form").addEventListener("submit", async (e) => {
    e.preventDefault();
    $("#net-state").textContent = t("Connecting …");
    try {
      await D.connect($("#net-node").value, $("#net-service").value);
      const name = account.name();
      if (name && !D.hasKey()) {
        $("#net-state").textContent = t("Making this device's key …");
        await D.makeKey(name);
        await D.ensureOpen().catch(() => {});
      }
      toast(t("Connected to the test network."));
      // Not "back": opened from a link, the page before is not the app's.
      go(account.name() ? "home" : "welcome", true);
    } catch (err) {
      $("#net-state").textContent = ui.plain(err) ?? "";
    }
  });
  $("#net-leave").addEventListener("click", async () => {
    await D.forget();
    toast(t("Left the test network. This device's key is gone."));
    network();
  });

  // A link with ?node=…&service=… fills in the test network (for testers).
  const q = new URLSearchParams(location.search);
  if (q.get("node") && q.get("service") && !D.on()) {
    $("#net-node").value = q.get("node");
    $("#net-service").value = q.get("service");
    history.replaceState(null, "", location.pathname + "#network");
  }

  return { render: { network } };
}
