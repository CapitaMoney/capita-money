// SPDX-License-Identifier: AGPL-3.0-only
// The devices of one account (ADR 0020, 0024): the list, adding a device by
// its code, leaving, the main device and what happens when it is lost – and
// the new device's side, joining an account. Real on a test network only.
//
// Hears "devices.link" { code }: a new device's code scanned elsewhere
// (features/helper). A device that joins an account makes the core's
// account (the core then says core.account.created).
export const manifest = Object.freeze({
  id: "devices",
  title: "Devices",
  screens: ["devices", "adddevice", { id: "link", account: "none" }],
  entries: [],
  settings: [{ label: "Your devices", go: "devices" }],
  parts: ["welcome.join", "settings.cards"],
  rules: ["keys"],
  uses: [
    "go", "toast", "need", "scan", "bus", "task", "account.name", "account.create", "ui",
    "device.on", "device.hasKey", "device.current", "device.keysOf", "device.homeClaim", "device.hex", "device.keyRaw",
    "device.HOME_DELAY_SECS", "device.keepHome", "device.takeHomeNow", "device.askHome", "device.removeKey", "device.forget",
    "device.put", "device.take", "device.waitFor", "device.addKey", "device.newBox", "device.linkCode", "device.makeKey",
    "device.fromHexAccount", "device.handKey", "device.ownerOf", "device.joined",
  ],
  events: { on: ["devices.link", "core.screen.welcome", "core.screen.settings"], emit: [] },
});

export const html = `
  <!-- devices of one account (ADR 0020, 0024) -->
  <section class="screen" data-screen="devices">
    <button class="back" data-back aria-label="Back">‹</button>
    <h2 class="glow">Your devices</h2>
    <ul class="list" id="devices-list"><li class="empty">One moment …</li></ul>
    <div class="card" id="devices-claim" hidden></div>
    <button class="btn" id="devices-add">Use Capita on another device</button>
    <div class="card" id="devices-lost"></div>
    <p class="fine">Up to three devices. Removing Capita from a device removes its key.</p>
  </section>

  <section class="screen" data-screen="adddevice">
    <button class="back" data-back aria-label="Back">‹</button>
    <h2 class="glow">Add this device?</h2>
    <p id="add-what">It will pay from your account, like this phone.</p>
    <p class="sub" id="add-state">Waiting for the other device …</p>
    <div class="grow"></div>
    <button class="btn primary" id="add-go" disabled>Add</button>
    <button class="link" data-back>Not now</button>
  </section>

  <section class="screen center" data-screen="link">
    <button class="back" data-back aria-label="Back">‹</button>
    <h2 class="glow">Join your account</h2>
    <p>On your phone: Settings → Your devices → “Use Capita on another device”. Then scan this code.</p>
    <div class="qr" id="link-qr" role="img" aria-label="Code for your phone"></div>
    <p class="sub" id="link-state">Waiting for your phone …</p>
  </section>`;

export const parts = {
  "welcome.join": `
    <button class="link" data-go="link" id="welcome-link" hidden>I already use Capita on another device</button>`,
  "settings.cards": `
    <div class="card" id="settings-lost">
      <p class="label">Lost your phone?</p>
      <p>Install Capita on the new one and verify again. Your Capita move over after a week – no passwords or secret words to keep.</p>
    </div>`,
};

const platform = () => globalThis.Capacitor?.getPlatform?.() ?? "web";
const day = (t) => new Date(t).toLocaleDateString("en-GB", { day: "numeric", month: "short" });

export function install(core) {
  const { go, toast, bus, task, account, ui, device: D } = core;
  const { plain, button, para } = ui;
  const $ = (sel) => document.querySelector(sel);

  bus.on("core.screen.welcome", () => { $("#welcome-link").hidden = !D.on(); });
  bus.on("core.screen.settings", () => { $("#settings-lost").hidden = D.on(); });
  bus.on("devices.link", ({ code }) => takeLink(code));

  // ------------------------------------------------------------ the list
  async function devices() {
    const ul = $("#devices-list");
    const claimCard = $("#devices-claim");
    const lost = $("#devices-lost");
    try {
      const [keys, claim] = await Promise.all([D.keysOf(), D.homeClaim()]);
      const mine = D.current().key.raw;
      const home = keys[0]?.raw && D.hex(keys[0].raw);
      const iAmHome = home === mine;
      const added = D.current().added ?? {};
      ul.replaceChildren(...(keys.length ? keys : [{ raw: D.keyRaw(), kind: D.current().key.kind }]).map((k, i) => {
        const id = D.hex(k.raw);
        const li = document.createElement("li");
        const left = document.createElement("span");
        const what = id === mine ? (platformName()) : k.kind === "hardware" ? "A phone" : "A laptop or browser";
        left.textContent = what;
        if (i === 0) { const tag = document.createElement("span"); tag.className = "tag"; tag.textContent = "main"; left.append(tag); }
        const when = document.createElement("span");
        when.className = "when";
        when.textContent = added[id] ? `Added ${day(added[id])}` : "";
        left.append(when);
        li.append(left);
        if (keys.length > 1 && (iAmHome || id === mine)) {
          li.append(button(id === mine ? "Leave" : "Remove", false, () => remove(k.raw, id === mine)));
          li.lastChild.classList.add("small");
        }
        return li;
      }));
      $("#devices-add").hidden = keys.length >= 3;
      claimCard.hidden = !claim;
      claimCard.replaceChildren();
      lost.replaceChildren();
      if (claim && iAmHome) {
        claimCard.append(
          para("Another of your devices asked to become the main device", "label"),
          para(`It takes over on ${day((claim.since + D.HOME_DELAY_SECS) * 1000)}. If you did not ask for this, keep this phone as the main one.`),
          button("Keep this phone as main", true, () => act(D.keepHome, "This phone stays the main device.")),
        );
      } else if (claim && D.hex(claim.key.raw) === mine) {
        const due = (claim.since + D.HOME_DELAY_SECS) * 1000;
        claimCard.append(para("This device becomes the main device", "label"));
        if (Date.now() >= due) claimCard.append(button("Become the main device now", true, () => act(D.takeHomeNow, "This is now your main device.")));
        else claimCard.append(para(`On ${day(due)} – unless your main phone says no before.`));
      }
      if (iAmHome) {
        lost.append(para("Lost this phone?", "label"), para(keys.length > 1
          ? "Your other device can become the main one after seven days. Until then, this phone can say no."
          : "Install Capita on the new phone and verify again. Your Capita move over after a week – nothing to write down."));
      } else if (!claim) {
        lost.append(
          para("Lost your main phone?", "label"),
          para("Make this device the main one. It takes seven days; if the phone is still in use, it can say no."),
          button("Make this the main device", false, () => act(D.askHome, "Asked. This device becomes the main one in seven days.")),
        );
      }
    } catch (e) {
      ul.replaceChildren(para(plain(e) ?? "", "empty"));
    }
  }
  const platformName = () => (platform() === "web" ? "This device" : "This phone");
  async function act(fn, done) {
    try { await fn(); toast(done); } catch (e) { const w = plain(e); if (w) toast(w); }
    devices();
  }
  async function remove(raw, self) {
    try {
      const gone = await D.removeKey(raw);
      toast(gone ? (self ? "This device left your account." : "Removed.") : "The network did not remove it.");
      if (gone && self) { await D.forget(); location.reload(); return; }
    } catch (e) { const w = plain(e); if (w) toast(w); }
    devices();
  }
  $("#devices-add").addEventListener("click", () => core.scan("Scan the new device",
    "On the new device: open Capita, choose “I already use Capita on another device”.", (code) => {
      if (code.what !== "link") { toast("That is not the code of a new device."); return go("devices", true); }
      takeLink(code);
    }));

  // ------------------------------------------------------------ the phone's side of linking
  // Hand the account over, wait for the key, add it.
  let handed = null;
  async function takeLink(code) {
    go("adddevice", true);
    const signal = task.run("adddevice");
    handed = null;
    $("#add-go").disabled = true;
    $("#add-what").textContent = "It will pay from your account, like this phone.";
    $("#add-state").textContent = "Confirm on the new device …";
    try {
      await D.put(code.box, "account", { account: D.current().account, name: account.name() ?? "" });
      handed = await D.waitFor(() => D.take(code.box, "key"), 300, signal);
      if (!handed) { $("#add-state").textContent = "The new device did not answer. Try again."; return; }
      $("#add-what").textContent = handed.key.startsWith("02")
        ? "A phone will pay from your account, like this one."
        : "A laptop or browser will pay from your account, like this phone.";
      $("#add-state").textContent = "";
      $("#add-go").disabled = false;
    } catch (e) {
      const why = plain(e);
      if (why && !signal.aborted) $("#add-state").textContent = why;
    }
  }
  $("#add-go").addEventListener("click", async () => {
    $("#add-go").disabled = true;
    $("#add-state").textContent = "Adding …";
    try {
      await D.addKey(handed);
      toast("Added. The new device is ready.");
      go("devices", true);
    } catch (e) {
      $("#add-state").textContent = plain(e) ?? "";
      $("#add-go").disabled = false;
    }
  });

  // ------------------------------------------------------------ the new device's side
  // Show a code, wait for the account, sign, wait for the chain.
  async function link() {
    if (!D.on()) { toast("Connect to the test network first."); return go("network", true); }
    const signal = task.run("link");
    const box = D.newBox();
    ui.drawQr($("#link-qr"), D.linkCode(box));
    $("#link-state").textContent = "Waiting for your phone …";
    try {
      const got = await D.waitFor(() => D.take(box, "account"), 600, signal);
      if (!got) { $("#link-state").textContent = "The code ran out. Go back and try again."; return; }
      $("#link-state").textContent = "Confirm on this device …";
      if (!D.hasKey() || D.current().opened) await D.makeKey(got.name, D.fromHexAccount(got.account));
      await D.handKey(box, got.account);
      $("#link-state").textContent = "Now confirm on your phone …";
      const mine = D.keyRaw();
      const ok = await D.waitFor(async () => (await D.ownerOf(mine)) === got.account, 300, signal);
      if (!ok) { $("#link-state").textContent = "Your phone did not add this device. Try again."; return; }
      D.joined(got.account);
      await account.create(got.name || "Me");
      toast("This device joined your account.");
      go("home", true);
    } catch (e) {
      const why = plain(e);
      if (why && !signal.aborted) $("#link-state").textContent = why;
    }
  }

  return {
    render: {
      devices: core.need(devices),
      adddevice() { if (task.running() !== "adddevice") go("devices", true); },
      link,
    },
    settings: manifest.settings.map((e) => ({ ...e, visible: () => D.on() })),
  };
}
