// SPDX-License-Identifier: AGPL-3.0-only
// From looking around to an account (task 2.14, ADR 0181): the age wheel
// before the first room, and the e-mail address with the code of its mail
// (mail.js). The name comes after it and is the core's, and with it the key
// and the account are made. Turned off, an account begins with the name.
//
// Keeps (prefixed "join."): "age" – what the wheel said, on this phone only
// and only until there is an account; and what mail.js keeps.
// Never a countdown, never a word about what one would lose (owner O142).
import { DIGITS, mail } from "./mail.js";

export const manifest = Object.freeze({
  id: "join",
  title: "Joining",
  room: null,
  screens: [{ id: "age", account: "none" }, { id: "email", account: "any" }, { id: "emailcode", account: "any" }],
  visit: "age",
  steps: { email: "email" },
  entries: [],
  parts: [],
  rules: [],
  uses: ["go", "toast", "words", "store", "bus", "news", "account.exists", "ui.plain", "device.on", "device.current", "device.mailStart", "device.mailConfirm", "device.checksNow"],
  events: { on: ["core.account.created", "core.account.gone", "core.network.left", "core.screen.home"], emit: ["wallet.promise"] },
  styles: ["join.css"],
});

export const html = `
  <!-- 10–25 s: what it would bring, by an age that stays on the phone -->
  <section class="screen center" data-screen="age">
    <button class="back" data-back aria-label="Back">‹</button>
    <h2 id="age-title">How old are you?</h2>
    <div class="wheel" id="age-wheel" role="slider" tabindex="0" aria-labelledby="age-title"></div>
    <p class="lead" id="age-birthday"></p>
    <p id="age-past"></p>
    <div class="grow"></div>
    <button class="btn primary" id="age-go">Go on</button>
    <button class="link" id="age-skip">Skip</button>
    <p class="fine">Your age stays on this phone. Nobody else sees it.</p>
  </section>

  <section class="screen" data-screen="email">
    <button class="back" data-back aria-label="Back">‹</button>
    <h2>Your e-mail address</h2>
    <p>A mail with a code comes to you. Afterwards the address is forgotten: nobody keeps it, and it never stands on the ledger.</p>
    <form id="email-form">
      <input id="email-to" class="field" type="email" name="email" maxlength="254" autocomplete="email" autocapitalize="none" spellcheck="false" enterkeyhint="send" aria-label="Your e-mail address" placeholder="name@example.org" required>
      <p class="sub start" id="email-demo" hidden>This is the demo: no mail is sent, any address will do.</p>
      <p class="sub" id="email-state" role="status"></p>
      <div class="grow"></div>
      <button class="btn primary" type="submit" id="email-send">Send me the code</button>
      <button class="link" type="button" data-back>Not now</button>
    </form>
  </section>

  <section class="screen" data-screen="emailcode">
    <button class="back" data-back aria-label="Back">‹</button>
    <h2>The code from the mail</h2>
    <p id="emailcode-to"></p>
    <!-- where no mail is really sent: the demo, a test network -->
    <p class="card demo" id="emailcode-play" hidden></p>
    <form id="emailcode-form" autocomplete="off">
      <input id="emailcode-in" class="field code" inputmode="numeric" autocomplete="one-time-code" maxlength="${DIGITS + 4}" enterkeyhint="done" aria-label="The code from the mail" placeholder="${"0".repeat(DIGITS)}" required>
      <p class="sub" id="emailcode-state" role="status"></p>
      <div class="grow"></div>
      <button class="btn primary" type="submit" id="emailcode-go">Continue</button>
      <button class="link" type="button" id="emailcode-again">Send a new code</button>
      <button class="link" type="button" id="emailcode-other">Another address</button>
    </form>
  </section>`;

export const parts = {};

/** The ages of the wheel, and where it stands at first. */
const [YOUNGEST, OLDEST, FIRST] = [1, 110, 30];
const inRange = (n) => Math.min(OLDEST, Math.max(YOUNGEST, n));
/** "1 + 2 + … + 45": the years behind somebody of `age`. */
export const sumOf = (age) => (age <= 4 ? Array.from({ length: age }, (_, i) => i + 1).join(" + ") : `1 + 2 + … + ${age}`);

export function install(core) {
  const { go, toast, store, bus, news, account, ui, words: W, device: D } = core;
  const t = W.t;
  const $ = (sel) => document.querySelector(sel);
  const post = mail({ store, D });

  // ------------------------------------------------------------ the age wheel
  /** The age the person gave, or null. */
  const kept = () => { const n = Number(store.get("age")); return n >= YOUNGEST && n <= OLDEST ? n : null; };
  /**
   * What the wallet says a birthday brings at `age`, by the rules and numbers
   * of today: words, or nothing where nobody knows.
   */
  async function promise(age) {
    const [p] = await bus.emit("wallet.promise", { age }).catch(() => []);
    if (!p) return { birthday: "", past: "" };
    return {
      birthday: p.amount ? t("Each birthday would bring you {units} by your age: {amount} at today's numbers.", { amount: p.amount })
        : t("Each birthday would bring you {units} by your age, as soon as sales between members cover them."),
      past: p.years ? t("And the years behind you, one after the other: {sum}.", { sum: sumOf(age) }) : "",
    };
  }
  const wheel = $("#age-wheel");
  wheel.setAttribute("aria-valuemin", YOUNGEST);
  wheel.setAttribute("aria-valuemax", OLDEST);
  wheel.append(...Array.from({ length: OLDEST - YOUNGEST + 1 }, (_, i) => Object.assign(document.createElement("span"), { textContent: YOUNGEST + i, ariaHidden: "true" })));
  let age = null;
  const row = () => wheel.firstElementChild.getBoundingClientRect().height;
  let high = 0; // the rows' height the wheel was turned with
  function turnTo(n) {
    high = row();
    wheel.scrollTo({ top: (inRange(n) - YOUNGEST) * high, behavior: "instant" });
  }
  async function shows(n) {
    if (n === age) return;
    wheel.children[age - YOUNGEST]?.classList.remove("on");
    age = n;
    wheel.children[n - YOUNGEST].classList.add("on");
    wheel.setAttribute("aria-valuenow", n);
    const said = await promise(n);
    if (age !== n) return; // turned on meanwhile
    $("#age-birthday").textContent = said.birthday;
    $("#age-past").textContent = said.past;
    $("#age-past").hidden = !said.past;
  }
  wheel.addEventListener("scroll", () => {
    if (!row()) return;
    // The rows changed under the wheel (a font came, larger letters): the
    // same place is another age now, and nobody chose that one.
    if (age !== null && Math.abs(row() - high) > 0.01) return turnTo(age);
    shows(inRange(YOUNGEST + Math.round(wheel.scrollTop / row())));
  }, { passive: true });
  // The age counts at once, not when the wheel has got there.
  const choose = (n) => { shows(inRange(n)); turnTo(n); };
  wheel.addEventListener("click", (e) => { if (e.target !== wheel) choose(Number(e.target.textContent)); });
  wheel.addEventListener("keydown", (e) => {
    const to = { ArrowUp: age + 1, ArrowRight: age + 1, ArrowDown: age - 1, ArrowLeft: age - 1, PageUp: age + 10, PageDown: age - 10, Home: YOUNGEST, End: OLDEST }[e.key];
    if (to === undefined || e.ctrlKey || e.metaKey || e.altKey) return;
    e.preventDefault();
    choose(to);
  });
  // Larger letters make higher rows: the wheel keeps the age, not the place.
  new ResizeObserver(() => { if (age !== null && row()) turnTo(age); }).observe(wheel.firstElementChild);
  $("#age-go").addEventListener("click", () => { store.set("age", String(age)); go("first"); });
  $("#age-skip").addEventListener("click", () => { store.del("age"); go("first"); });

  // ------------------------------------------------------------ what waits on Money for who looks around
  bus.on("core.screen.home", async () => {
    if (account.exists()) return;
    post.waiting();
    if (!asked) askNetwork();
    const said = kept() ? await promise(kept()) : null;
    if (account.exists()) return;
    news("step", {
      kind: "step", tag: "join",
      title: t("An account of your own"),
      text: [said?.birthday, said?.past].filter(Boolean).join(" ") || t("This is what it looks like. Nothing is asked until you want one."),
      do: [{ label: t("Take part"), go: "join" }, { label: t("How old are you?"), go: "age", plain: true }],
    });
  });

  // ------------------------------------------------------------ the address and its code
  const WORDS = {
    "unreadable": () => t("That is not an e-mail address."),
    "wrong-code": () => t("That is not the code. Look at the mail again."),
    "over": () => t("This code does not count any more. Let us send you a new one."),
    "wait": () => t("A mail went out a moment ago. Look for it, also in the spam folder."),
    "too-many": () => t("Too many mails to this address today. Try again tomorrow."),
    "not-sent": () => t("The mail could not be sent. Try again later."),
  };
  const said = (e) => WORDS[e?.code]?.() ?? ui.plain(e) ?? "";
  /** Whether this network sends mails may have changed since the phone joined it; asked once while the app is open, and when it matters. */
  let asked = false;
  async function askNetwork() {
    if (!D.on()) return;
    asked = true;
    await D.checksNow().catch(() => { asked = false; });
  }
  /** On to the name, or back to what the person wanted. */
  const onward = () => go(account.exists() ? "onward" : "name", true);
  let busy = false;
  /** One thing at a time; what goes wrong is said at `state`. */
  async function run(button, state, fn) {
    if (busy) return;
    busy = button.disabled = true;
    $(state).textContent = "";
    try { await fn(); } catch (e) { $(state).textContent = said(e); } finally { busy = button.disabled = false; }
  }
  $("#email-form").addEventListener("submit", (e) => {
    e.preventDefault();
    run($("#email-send"), "#email-state", async () => {
      try { await post.start($("#email-to").value, W.lang); } catch (err) {
        if (err.code !== "off") throw err;
        await askNetwork();
        if (post.done()) return onward();
        throw err;
      }
      go("emailcode");
    });
  });
  $("#emailcode-form").addEventListener("submit", (e) => {
    e.preventDefault();
    run($("#emailcode-go"), "#emailcode-state", async () => {
      try { await post.confirm($("#emailcode-in").value); } catch (err) { $("#emailcode-in").focus(); throw err; }
      $("#email-to").value = $("#emailcode-in").value = "";
      onward();
    });
  });
  $("#emailcode-again").addEventListener("click", () => run($("#emailcode-again"), "#emailcode-state", async () => {
    // An address whose code ran out while the screen was open is still in the field before.
    const to = post.waiting()?.to ?? $("#email-to").value;
    if (!to) return go("email", true);
    await post.start(to, W.lang);
    emailcode();
    toast(t("A new code is on its way."));
  }));
  $("#emailcode-other").addEventListener("click", () => { post.drop(); $("#email-to").value = ""; go("email", true); });

  function emailcode() {
    if (post.done()) return onward();
    const w = post.waiting();
    if (!w) return go("email", true);
    $("#emailcode-in").value = "";
    $("#emailcode-state").textContent = "";
    $("#emailcode-to").textContent = t("It is on its way to {address}. That can take a few minutes; look in the spam folder too.", { address: w.to });
    $("#emailcode-play").hidden = !w.code;
    $("#emailcode-to").hidden = !!w.code;
    $("#emailcode-play").textContent = w.code ? t("No mail is sent here. The code in it would be: {code}", { code: w.code }) : "";
  }

  // The address goes with what it was asked for, whatever way that ended.
  post.waiting(); // or its time ran out while the app was closed
  bus.on("core.account.created", () => { store.del("age"); post.drop(); news("step", null); });
  bus.on("core.account.gone", () => { store.del("age"); age = null; post.forget(); });
  bus.on("core.network.left", () => post.forget());

  return {
    render: {
      age() { const n = kept() ?? age ?? FIRST; age = null; shows(n); turnTo(n); },
      email() {
        if (post.done()) return onward();
        if (post.waiting()) return go("emailcode", true);
        $("#email-state").textContent = "";
        $("#email-demo").hidden = post.way() !== "play";
        askNetwork().then(() => { if (location.hash === "#email" && post.done()) onward(); });
      },
      emailcode,
    },
    // In the demo nobody is sent back for an address that proves nothing.
    steps: { email: () => post.done() || (post.way() === "play" && account.exists()) },
  };
}
