// SPDX-License-Identifier: AGPL-3.0-only
// Kudos (rule 38, 45; tasks 2.38, 2.64): {units} given to a site or a person
// whose work one values – never a sale. Three parts:
// - Your kudos button: the link a creator puts on their own site (by hand, or
//   with the WordPress plugin in integrations/wordpress/). It carries the
//   same payment code as the Receive screen (device.payCode), without an
//   amount: the giver chooses.
// - A visitor who follows such a link: the app keeps whom it names until the
//   home screen, asks there, and hands over to the wallet ("wallet.give"),
//   which sends and writes "Kudos to …" in the history.
// - Kudos for somebody without an account (ADR 0048): the giver reserves
//   {units} under a one-time key (pallet-capita-kudos); they stay in the
//   giver's account, locked, for kudos.reserve_for. The app looks for the
//   contact address and opens the giver's own mail program with a true,
//   editable text and the link that carries the key's secret. Whoever opens
//   the link keeps it until they are a verified member, then takes the
//   kudos from the home screen – and is offered their own kudos button.
// Keeps (prefixed "kudos."): "waiting" – the person a followed link named,
// until given or put aside; "reserved" – the giver's reservations with their
// secrets (to write again); "claims" – secrets of links followed, until
// taken; "badge" – what arrived, until the kudos button was offered.
import { at, reserve as reserveCall, claim as claimCall, claimMessage, decodeOpen, decodeGiver } from "./chain.js";
import { RULES } from "./rules.js";
import {
  newSeed, oneTime, claimLink, readClaimLink, addressOf, findContact, getPage,
  formatCents, parseCents, mailText, mailtoUrl,
} from "./reserve.js";
import * as C from "../../chain/calls.js";
import { hex, fromHex } from "../../chain/keys.js";

export const manifest = Object.freeze({
  id: "kudos",
  title: "Kudos",
  screens: ["kudos", "kudos-reserve"],
  entries: [],
  settings: [{ label: "Your kudos button", go: "kudos" }, { label: "Kudos for someone not yet here", go: "kudos-reserve" }],
  parts: ["home.top"],
  rules: ["kudos"],
  uses: [
    "go", "toast", "words", "store", "bus", "account.name", "device.on", "device.hasKey", "device.payCode", "device.readCode",
    "device.act", "device.read", "device.account", "device.current",
  ],
  events: { on: ["core.screen.home"], emit: ["wallet.give"] },
  styles: ["kudos.css"],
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
    <div id="kudos-reserved-box" hidden>
      <h3>Reserved by you</h3>
      <ul class="kudos-list" id="kudos-reserved"></ul>
    </div>
    <button class="btn" data-go="kudos-reserve">Kudos for someone not yet here</button>
  </section>

  <section class="screen" data-screen="kudos-reserve">
    <button class="back" data-back aria-label="Back">‹</button>
    <h2>Kudos for someone not yet here</h2>
    <div id="kr-form">
      <p id="kr-intro"></p>
      <label class="label" for="kr-who">Their website or e-mail address</label>
      <input id="kr-who" class="field small" inputmode="url" autocomplete="off" spellcheck="false">
      <label class="label" for="kr-name">Their name, for the greeting (if you like)</label>
      <input id="kr-name" class="field small" autocomplete="off">
      <label class="label" for="kr-amount">How many {units}</label>
      <input id="kr-amount" class="field small" inputmode="decimal" autocomplete="off">
      <button class="btn primary" id="kr-reserve">Set them aside</button>
    </div>
    <div id="kr-mail" hidden>
      <p class="lead" id="kr-done"></p>
      <p class="sub" id="kr-found"></p>
      <a class="link" id="kr-site" target="_blank" rel="noopener noreferrer" hidden>Open their site</a>
      <label class="label" for="kr-to">Send to</label>
      <input id="kr-to" class="field small" type="email" autocomplete="off" spellcheck="false">
      <label class="label" for="kr-text">Your mail – change it as you like</label>
      <textarea id="kr-text" class="field small kudos-text" rows="12" spellcheck="true"></textarea>
      <a class="btn primary kudos-send" id="kr-send" href="mailto:">Open my mail program</a>
      <p class="fine">{app} sends nothing. The mail goes from your own mail program, in your name. Whoever has the link can take the kudos: send it only to them.</p>
    </div>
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
    </div>
    <div class="card" id="kudos-claim" hidden>
      <p class="label">Kudos for you</p>
      <p id="kudos-claim-text"></p>
      <div class="row">
        <button class="btn small primary" id="kudos-take" hidden>Take them</button>
      </div>
    </div>
    <div class="card" id="kudos-badge" hidden>
      <p class="label">Kudos</p>
      <p id="kudos-badge-text"></p>
      <div class="row">
        <button class="btn small primary" id="kudos-badge-go">Your kudos button</button>
        <button class="btn small" id="kudos-badge-later">Not now</button>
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

/**
 * Where a reservation stands, from the giver's open list on the chain
 * (`open`, decodeOpen) at `now` (seconds): "waiting", "claimed" (gone
 * before its end) or "ended" (its end has passed).
 */
export function standing(entry, open, now) {
  const found = open.find((r) => r.key === entry.key);
  if (found) return now < found.until ? "waiting" : "ended";
  if (entry.state === "claimed" || entry.state === "ended") return entry.state;
  return entry.until && now >= entry.until ? "ended" : "claimed";
}

const clean = (url) => String(url ?? "").trim().replace(/\/+$/, "");

export function install(core) {
  const { go, toast, store, bus, account, words: W, device: D } = core;
  const t = W.t;
  const $ = (sel) => document.querySelector(sel);
  const real = () => D.on() && D.hasKey();
  const json = (name, empty) => { try { return JSON.parse(store.get(name) ?? "null") ?? empty; } catch { return empty; } };
  const amount = (cents) => formatCents(cents, W.decimal);
  const day = (secs) => new Date(secs * 1000).toLocaleDateString(W.locale, { day: "numeric", month: "long", year: "numeric" });
  const service = () => D.current()?.service ?? "";

  // A followed link: keep what it carries and take it off the address, so a
  // reload does not ask again. Kudos buttons come in the query, reserved
  // kudos after "#" (no web server sees that part).
  const q = new URLSearchParams(location.search);
  if (q.has("give")) {
    const who = named(location.search, D.readCode, t("Someone"));
    if (who && !who.sameService) toast(t("That kudos button belongs to another network."));
    else if (who) store.set("waiting", JSON.stringify({ name: who.name, account: who.account }));
    q.delete("give");
    const rest = q.toString();
    history.replaceState(null, "", location.pathname + (rest ? `?${rest}` : "") + location.hash);
  }
  const link = readClaimLink(location.hash);
  if (link) {
    if (link.service && service() && clean(link.service) !== clean(service())) {
      toast(t("These kudos belong to another network."));
    } else {
      const claims = json("claims", []).filter((c) => c.seed !== link.seed);
      store.set("claims", JSON.stringify([...claims, link]));
    }
    history.replaceState(null, "", location.pathname + location.search);
  }

  // ------------------------------------------------ a kudos button followed
  const waiting = () => json("waiting", null);
  function paintWaiting() {
    const w = waiting();
    $("#kudos-waiting").hidden = !w;
    if (w) $("#kudos-waiting-text").textContent = t("{name} has a kudos button. Give them some of your {units}?", { name: w.name });
  }
  $("#kudos-give").addEventListener("click", () => {
    const w = waiting();
    store.del("waiting");
    paintWaiting();
    if (w) bus.emit("wallet.give", { name: w.name, account: w.account, kind: "kudos" }).catch(() => toast(t("Sending is not possible here.")));
  });
  $("#kudos-later").addEventListener("click", () => { store.del("waiting"); paintWaiting(); });

  // ------------------------------------------------ reserved kudos waiting for this person
  let claim = null; // { seed, key, cents, until, member } of the first claim kept
  async function lookClaim() {
    const claims = json("claims", []);
    claim = null;
    if (!claims.length) return paintClaim();
    const c = claims[0];
    if (!real()) { claim = { seed: c.seed }; return paintClaim(); }
    try {
      const one = await oneTime(fromHex(c.seed));
      const giver = decodeGiver(await D.read(at.giverOf(one.key)));
      if (!giver) {
        // Taken, or its time is over: nothing to show any more.
        store.set("claims", JSON.stringify(claims.slice(1)));
        return lookClaim();
      }
      const found = decodeOpen(await D.read(at.open(fromHex(giver)))).find((r) => r.key === hex(one.key));
      const me = C.decodeAccount(await D.read(C.at.capitaAccount(D.account())));
      claim = { seed: c.seed, key: one.key, sign: one.sign, cents: found?.cents ?? null, until: found?.until ?? null, member: !!me?.person };
    } catch {
      claim = { seed: c.seed };
    }
    paintClaim();
  }
  function paintClaim() {
    $("#kudos-claim").hidden = !claim;
    if (!claim) return;
    const parts = [];
    parts.push(claim.cents
      ? t("Someone set aside {amount} {units} for you as kudos.", { amount: amount(claim.cents) })
      : t("Someone set aside {units} for you as kudos."));
    if (claim.until) parts.push(t("They wait for you until {date}.", { date: day(claim.until) }));
    if (!real()) parts.push(t("Make your account and verify yourself to take them."));
    else if (claim.member === false) parts.push(t("Verify yourself, then take them here."));
    $("#kudos-claim-text").textContent = parts.join(" ");
    $("#kudos-take").hidden = !(real() && claim.member && claim.key);
  }
  $("#kudos-take").addEventListener("click", async () => {
    if (!claim?.key) return;
    const button = $("#kudos-take");
    button.disabled = true;
    try {
      const signature = await claim.sign(claimMessage(claim.key, D.account()));
      await D.act(claimCall(claim.key, signature), t("Take your kudos"));
      if (await D.read(at.giverOf(claim.key))) throw new Error(t("The network did not hand them over. Try again later."));
      store.set("claims", JSON.stringify(json("claims", []).filter((c) => c.seed !== claim.seed)));
      if (claim.cents) store.set("badge", String(claim.cents));
      toast(t("The kudos are yours."));
      await lookClaim();
      paintBadge();
    } catch (e) {
      toast(e?.message || t("That did not work. Try again later."));
    } finally {
      button.disabled = false;
    }
  });

  // ------------------------------------------------ after joining: the badge
  function paintBadge() {
    const cents = Number(store.get("badge") ?? 0);
    $("#kudos-badge").hidden = !cents;
    if (cents) $("#kudos-badge-text").textContent = t("{amount} {units} came to you as kudos. Put your own kudos button on your site: whoever likes what you do can give you {units} too.", { amount: amount(cents) });
  }
  $("#kudos-badge-go").addEventListener("click", () => { store.del("badge"); paintBadge(); go("kudos"); });
  $("#kudos-badge-later").addEventListener("click", () => { store.del("badge"); paintBadge(); });

  bus.on("core.screen.home", () => { paintWaiting(); paintBadge(); lookClaim(); });

  // ------------------------------------------------ the giver: your kudos button and reserved kudos
  const reserved = () => json("reserved", []);
  const keep = (list) => store.set("reserved", JSON.stringify(list));
  function kudos() {
    $("#kudos-mine").hidden = !real();
    $("#kudos-none").hidden = real();
    if (real()) $("#kudos-link").value = kudosLink(W.web, D.payCode(account.name()));
    listReserved();
  }
  async function listReserved() {
    const list = reserved();
    $("#kudos-reserved-box").hidden = !list.length;
    if (!list.length) return;
    let open = null;
    if (real()) { try { open = decodeOpen(await D.read(at.open(D.account()))); } catch { /* no network now */ } }
    const now = Date.now() / 1000;
    const kept = list.map((e) => (open ? { ...e, state: standing(e, open, now) } : e))
      // A month after its end it leaves the list.
      .filter((e) => !e.until || now < e.until + 30 * 86400);
    keep(kept);
    const ul = $("#kudos-reserved");
    ul.replaceChildren(...kept.map((e) => {
      const li = document.createElement("li");
      const what = document.createElement("p");
      what.textContent = t("{amount} {units} for {who}", { amount: amount(e.cents), who: e.who });
      const state = document.createElement("p");
      state.className = "sub";
      state.textContent = e.state === "claimed" ? t("Taken – thank you.")
        : e.state === "ended" ? t("Not taken in time: yours again.")
        : t("Reserved until {date}.", { date: day(e.until) });
      li.append(what, state);
      if (e.state !== "claimed" && e.state !== "ended") {
        const again = document.createElement("button");
        again.className = "btn small";
        again.textContent = t("Write again");
        again.addEventListener("click", () => { writing = e.key; go("kudos-reserve"); });
        li.append(again);
      }
      return li;
    }));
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

  let writing = null; // the key of the reservation whose mail is shown
  function reserveScreen() {
    $("#kr-intro").textContent = t("A site, a creator or a service you value is not with {app} yet? Set {units} aside for them. They stay in your account, but you cannot spend them. When they join, they take them; if not, they are yours again after {days} days.", { days: RULES.reserveForDays });
    const e = writing && reserved().find((r) => r.key === writing);
    writing = null;
    $("#kr-form").hidden = !!e;
    $("#kr-mail").hidden = !e;
    if (e) showMail(e);
  }

  $("#kr-reserve").addEventListener("click", async () => {
    const who = addressOf($("#kr-who").value);
    if (!who) return toast(t("Type a website or an e-mail address."));
    const cents = parseCents($("#kr-amount").value);
    if (!cents) return toast(t("Type how many {units}."));
    if (!real()) return toast(t("Kudos need an account on a network."));
    const button = $("#kr-reserve");
    button.disabled = true;
    const seed = newSeed();
    let entry = null;
    try {
      const one = await oneTime(seed);
      entry = { seed: hex(seed), key: hex(one.key), who: who.mail ?? new URL(who.site).hostname, site: who.site ?? "", mail: who.mail ?? "", name: $("#kr-name").value.trim().slice(0, 60), cents, until: 0 };
      // The secret is kept before the network hears of it: no reservation without it.
      keep([...reserved(), entry]);
      await D.act(reserveCall(one.key, cents), t("Set kudos aside"));
      const mine = decodeOpen(await D.read(at.open(D.account()))).find((r) => r.key === entry.key);
      if (!mine) throw new Error(t("The network did not set them aside. Are that many {units} free in your account?"));
      entry.until = mine.until;
      keep(reserved().map((r) => (r.key === entry.key ? entry : r)));
      ["#kr-who", "#kr-name", "#kr-amount"].forEach((s) => { $(s).value = ""; });
      $("#kr-form").hidden = true;
      $("#kr-mail").hidden = false;
      showMail(entry);
    } catch (e) {
      if (entry) keep(reserved().filter((r) => r.key !== entry.key));
      toast(e?.message || t("That did not work. Try again later."));
    } finally {
      button.disabled = false;
    }
  });

  function sendLink() {
    $("#kr-send").href = mailtoUrl($("#kr-to").value.trim(), { subject: t("Kudos for you"), body: $("#kr-text").value });
  }
  $("#kr-to").addEventListener("input", sendLink);
  $("#kr-text").addEventListener("input", sendLink);

  async function showMail(e) {
    $("#kr-done").textContent = t("{amount} {units} are reserved for {who} until {date}.", { amount: amount(e.cents), who: e.who, date: day(e.until) });
    const { body } = mailText(t, {
      name: e.name, amount: amount(e.cents), until: day(e.until),
      link: claimLink(W.web, fromHex(e.seed), service()), from: account.name(),
    });
    $("#kr-text").value = body;
    $("#kr-to").value = e.mail;
    $("#kr-site").hidden = !e.site;
    if (e.site) $("#kr-site").href = e.site;
    $("#kr-found").textContent = e.mail ? "" : t("Looking for their address …");
    sendLink();
    if (e.mail || !e.site) return;
    const found = await findContact(e.site, (url) => getPage(url));
    if ($("#kr-to").value.trim()) return; // typed meanwhile
    $("#kr-to").value = found ?? "";
    $("#kr-found").textContent = found
      ? t("Found on their site. Check that it is the right one.")
      : t("No address found on their site. Look on its contact page or imprint, and type it here.");
    if (found) keep(reserved().map((r) => (r.key === e.key ? { ...r, mail: found } : r)));
    sendLink();
  }

  return { render: { kudos, "kudos-reserve": reserveScreen } };
}
