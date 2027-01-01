// SPDX-License-Identifier: AGPL-3.0-only
// Helping someone verify (ADR 0024, 0025): this phone scans the code on the
// other person's Verify screen, then checks their document and face for
// their account. The check itself is the verify feature's: this one asks
// for it with "verify.for". A new device's code scanned here goes on to the
// devices feature ("devices.link").
//
// And people without a phone or without a document (ADR 0195): this phone
// reads their card and passes on what it signed (cards.js); people who know
// somebody without a document scan a code here and give their word. Both are
// off by rule (rules.js: `card.on`, `vouching.on`).
//
// Whoever's card was read stays on the screens only until the next person:
// nothing of them is kept on this phone.
import { phoneCheckPossible } from "../../native/phone.js";
import { cancelCard, cardReader, weakPin, withCard } from "../../native/card.js";
import * as C from "../../chain/calls.js";
import { RULES } from "./rules.js";

export const manifest = Object.freeze({
  id: "helper",
  title: "Help someone verify",
  screens: ["helper", "way", "card", "card-pay", "card-pin", "vouched", "vouch"],
  room: "you",
  entries: [{ room: "you", label: "Help someone verify", go: "helper" }],
  parts: [],
  rules: ["identity", "card", "vouching"],
  uses: [
    "go", "toast", "words", "scan", "bus", "need", "task", "ui",
    "device.on", "device.current", "device.account", "device.fromHexAccount", "device.put", "device.waitFor", "device.vouchCode",
    "device.read", "device.act", "device.fit", "device.justMade", "device.addressed",
  ],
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
    <div class="card">
      <p class="label">They have no phone</p>
      <p id="helper-card-later">Coming later: a card of their own with a PIN, which a helper's phone reads.</p>
      <div id="helper-card" hidden>
        <p>They have a card of their own with a PIN. Your phone reads it and passes on what the card signed – with your name beside it.</p>
        <button class="btn" id="card-read">Read their card</button>
        <button class="btn" id="card-new">Set up a new card</button>
        <p class="fine" id="helper-card-note" role="status"></p>
      </div>
    </div>
    <p class="fine" id="helper-note"></p>
  </section>

  <!-- a phone's account: with a document or without -->
  <section class="screen" data-screen="way">
    <button class="back" data-back aria-label="Back">‹</button>
    <h2>What do they have with them?</h2>
    <button class="btn primary" id="way-document">A passport or ID card</button>
    <button class="btn" id="way-none">No document at all</button>
  </section>

  <!-- the person whose card was read -->
  <section class="screen" data-screen="card">
    <button class="back" data-back aria-label="Back">‹</button>
    <h2>Their card</h2>
    <p class="amount big"><span id="card-cents"></span> <small>{units}</small></p>
    <p class="sub" id="card-state"></p>
    <p class="fine" id="card-waits" hidden></p>
    <div class="grow"></div>
    <div class="ways" id="card-ways"></div>
    <button class="link" id="card-done">Finished with this person</button>
  </section>

  <section class="screen" data-screen="card-pay">
    <button class="back" data-back aria-label="Back">‹</button>
    <h2>Pay with their card</h2>
    <form id="card-pay-form" autocomplete="off">
      <p class="label">Who gets it</p>
      <p class="who" id="card-pay-who"></p>
      <div class="row">
        <button class="btn small" type="button" id="card-pay-scan">Scan a code</button>
        <button class="btn small" type="button" id="card-pay-card">Read a card</button>
      </div>
      <label class="label" for="card-pay-amount">How many {units}</label>
      <input id="card-pay-amount" class="field small" inputmode="decimal" autocomplete="off" required aria-describedby="card-pay-most">
      <p class="fine" id="card-pay-most"></p>
      <div class="grow"></div>
      <button class="btn primary" type="submit">Continue</button>
    </form>
  </section>

  <!-- what the card shall sign, then the PIN: typed by the person, never by the helper -->
  <section class="screen" data-screen="card-pin">
    <button class="back" data-back aria-label="Back">‹</button>
    <h2 id="pin-title">Their PIN</h2>
    <p class="amount mid" id="pin-amount" hidden></p>
    <p id="pin-what"></p>
    <form id="pin-form" autocomplete="off">
      <p>Hand over the phone: the person checks this and types the PIN themselves.</p>
      <label class="label" for="pin-one" id="pin-one-label">PIN</label>
      <input id="pin-one" class="field small" type="password" inputmode="numeric" autocomplete="off" required aria-describedby="pin-note">
      <div id="pin-again" hidden>
        <label class="label" for="pin-two">The same PIN again</label>
        <input id="pin-two" class="field small" type="password" inputmode="numeric" autocomplete="off">
      </div>
      <p class="fine" id="pin-note"></p>
      <div class="grow"></div>
      <button class="btn primary" type="submit">Hold the card to the phone</button>
    </form>
    <div id="pin-hold" hidden>
      <div class="tick" aria-hidden="true">▭</div>
    </div>
    <p class="sub" id="pin-say" role="status"></p>
  </section>

  <!-- somebody without any document: others who know them, then the face -->
  <section class="screen" data-screen="vouched">
    <button class="back" data-back aria-label="Back">‹</button>
    <h2>No document</h2>
    <p>Others who know the person give their word, here and now. Then your phone films the face.</p>
    <div class="card">
      <p class="label">1. Their word</p>
      <p>Who knows the person scans this code with “Help someone verify”.</p>
      <div class="qr" id="vouched-qr" role="img" aria-label="Code for those who know the person"></div>
      <p class="sub" id="vouched-words" role="status"></p>
      <button class="btn small" id="vouched-me">I give my word too</button>
    </div>
    <form class="card" id="vouched-form" autocomplete="off">
      <p class="label">2. Their face</p>
      <label class="label" for="vouched-born">Date of birth, as they say it</label>
      <input id="vouched-born" class="field small" type="date" required>
      <p class="fine" id="vouched-lid"></p>
      <label class="choice">
        <input type="checkbox" id="vouched-yes" required>
        <span>The person agrees: the identity service keeps a sealed print of their face, to find a second account of the same person. No photo, no name. It is forgotten when the account closes.</span>
      </label>
      <button class="btn primary" type="submit" id="vouched-film" disabled>Film their face</button>
    </form>
  </section>

  <section class="screen" data-screen="vouch">
    <button class="back" data-back aria-label="Back">‹</button>
    <h2>Do you know this person?</h2>
    <p>Somebody without a document stands beside you. If you know them, give your word: this is a real person, and they have no account yet or cannot get into it any more.</p>
    <p>Your word is kept with your account. If it was not true, you can never give it again, nor help others verify.</p>
    <div class="grow"></div>
    <button class="btn primary" id="vouch-yes">I give my word</button>
    <button class="link" data-back>Not now</button>
  </section>`;

/** "12,5" → 1250; null if it is no amount above 0. */
export function centsOf(text) {
  const m = /^\s*(\d{1,7})(?:[.,](\d{0,2}))?\s*$/.exec(String(text));
  const cents = m ? Number(m[1]) * 100 + Number((m[2] || "").padEnd(2, "0")) : 0;
  return cents > 0 ? cents : null;
}

export function install(core) {
  const { go, toast, bus, task, need, ui, words: W, device: D } = core;
  const t = W.t;
  const $ = (sel) => document.querySelector(sel);
  const { card: CARD, vouching: VOUCH } = RULES;
  // What is done for cards is loaded when somebody needs it: both are off by
  // rule so far, and the app opens sooner without.
  let loading = null;
  const shop = async (stop) => (await (loading ??= import("./cards.js").catch((e) => { loading = null; throw e; })))
    .cards({ D, withCard: (use) => withCard(CARD.kind, use, stop) });
  const amount = (cents) => `${Math.floor(cents / 100)}${W.decimal}${String(cents % 100).padStart(2, "0")}`;
  const day = (secs) => new Date(secs * 1000).toLocaleDateString(W.locale, { day: "numeric", month: "long", year: "numeric" });
  /** What the ledger or the card did not do, in words. */
  const SAYS = {
    "other-card": () => t("That is another card."),
    "counted": () => t("The network has dealt with this already. Look at what the card holds now."),
    "other-birthday": (e) => t("Their account says: born on {date}. Without a document it stays as it was said first. Film the face again with that date.", { date: day(Date.parse(e.born) / 1000) }),
    "not-carried": () => t("The network did not take it from this phone. Try again – or is your time as a helper over?"),
    "not-paid": () => t("The network did not make the payment."),
    "not-taken": () => t("The network did not accept the verification."),
    "too-much": () => t("That is more than this card can pay now."),
    "no-word": () => t("The network did not count this word. Only who was verified with a document can give it, each person once."),
  };
  const words = (e) => SAYS[e?.code]?.(e) ?? ui.plain(e);
  /** After these the ledger is past it: the same once more would do nothing. */
  const OVER = ["counted", "not-paid", "not-taken", "no-word", "other-birthday"];
  // A request nobody hears (that feature is off) is said, not swallowed.
  const ask = async (name, data, otherwise) => {
    if (!(await bus.emit(name, data)).length) { toast(otherwise); go("helper", true); }
  };
  const check = (who) => ask("verify.for", who, t("This app cannot check documents."));

  // ------------------------------------------------------------ scanning
  let phone = null; // the code of somebody with a phone: with a document or without?
  let waiting = null; // whose word is asked for (hex)
  $("#helper-scan").addEventListener("click", () => core.scan(t("Scan their code"), t("The code on their Verify screen."), async (code) => {
    if (code.what === "verify") {
      phone = { account: D.fromHexAccount(code.account), name: code.name, box: code.box, key: code.key };
      if (VOUCH.on && (await shop().then((s) => s.isHelper()).catch(() => false))) return go("way", true);
      check(phone);
    } else if (code.what === "vouch" && VOUCH.on) {
      waiting = code.account;
      go("vouch", true);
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
  $("#way-document").addEventListener("click", () => check(phone));
  $("#way-none").addEventListener("click", () => {
    const { account, box } = phone;
    without = {
      hex: Array.from(account, (b) => b.toString(16).padStart(2, "0")).join(""), account, back: "vouched",
      async take(answer) {
        await D.put(box, "claim", answer);
        toast(t("The other device finishes by itself."));
        go("helper", true);
      },
    };
    go("vouched");
  });

  // ------------------------------------------------------------ the card at the back of the phone
  let person = null; // whose card was read
  const held = (screen) => task.run(screen, () => cancelCard().catch(() => {})); // leaving the screen stops waiting
  /** Reads a card on `screen`, with the words for it on `el`. Answers undefined if there was none. */
  async function touch(screen, el) {
    const signal = held(screen);
    el.textContent = t("Hold the card to the back of the phone and keep it there.");
    try {
      const out = await (await shop(signal)).read();
      if (signal.aborted) return undefined;
      task.stop();
      el.textContent = "";
      return out;
    } catch (e) {
      if (!signal.aborted) el.textContent = words(e) ?? "";
      return undefined;
    }
  }
  $("#card-read").addEventListener("click", async () => {
    const found = await touch("helper", $("#helper-card-note"));
    if (found === undefined) return;
    if (!found) { $("#helper-card-note").textContent = t("This card is new: set it up first."); return; }
    person = found;
    go("card");
  });
  $("#card-new").addEventListener("click", () => sign({
    fresh: true, title: t("A new card"), back: "helper",
    what: t("The person chooses a PIN of {n} digits that nobody else knows, not even you. Three wrong ones in a row lock the card for good.", { n: CARD.pinDigits }),
    run: async (pin, stop) => (await shop(stop)).begin(pin, t("Open an account for a card")),
    done: () => toast(t("The card is set up. Verify the person next.")),
  }));
  $("#card-done").addEventListener("click", () => { person = null; go("helper", true); });

  // ------------------------------------------------------------ what the card shall sign, and the PIN
  /** { title, what, cents?, fresh?, back, run(pin) → the person after, done(after)?, then? } */
  let job = null;
  function sign(j) { job = j; go("card-pin", !!j.replace); }
  function pinScreen() {
    if (!job) return go("helper", true);
    $("#pin-title").textContent = job.title;
    $("#pin-what").textContent = job.what;
    $("#pin-amount").hidden = !job.cents;
    $("#pin-amount").textContent = job.cents ? W.fill(`${amount(job.cents)} {units}`) : "";
    $("#pin-one-label").textContent = job.fresh ? t("Choose a PIN") : t("PIN");
    $("#pin-again").hidden = !job.fresh;
    $("#pin-two").required = !!job.fresh;
    for (const id of ["#pin-one", "#pin-two"]) $(id).maxLength = CARD.pinDigits;
    $("#pin-note").textContent = job.fresh ? t("Not a birthday, not digits in a row. Nobody can look it up later.") : t("It goes to the card only. This phone does not keep it.");
    hold(false);
  }
  function hold(on, say = "") {
    $("#pin-form").hidden = on;
    $("#pin-hold").hidden = !on;
    $("#pin-say").textContent = say;
    $("#pin-form").reset(); // no PIN stays in a field
  }
  $("#pin-form").addEventListener("submit", async (e) => {
    e.preventDefault();
    const pin = $("#pin-one").value, again = $("#pin-two").value, now = job;
    const wrong = !new RegExp(`^\\d{${CARD.pinDigits}}$`).test(pin) ? t("The PIN has {n} digits.", { n: CARD.pinDigits })
      : now.fresh && pin !== again ? t("The two PINs are not the same.")
      : now.fresh && weakPin(pin) ? t("That PIN is too easy to guess.") : null;
    if (wrong) { hold(false, wrong); return $("#pin-one").focus(); }
    const signal = held("card-pin");
    hold(true, t("Hold the card to the back of the phone and keep it there."));
    try {
      const after = await now.run(pin, signal);
      now.done?.(after);
      if (signal.aborted) return; // sent before they left; somebody else may stand there by now
      person = after;
      task.stop();
      job = null;
      go(now.then ?? "card", true);
    } catch (fault) {
      if (signal.aborted) { const why = words(fault); if (why) toast(why); return; }
      const fresh = OVER.includes(fault.code) && person ? await shop().then((s) => s.look(person.key)).catch(() => null) : null;
      if (signal.aborted) return;
      if (fresh) {
        person = fresh; job = null;
        task.stop();
        toast(words(fault));
        return go("card", true);
      }
      hold(false, words(fault) ?? "");
      $("#pin-one").focus();
    }
  });

  // ------------------------------------------------------------ the person
  /** What the card holds, and what it can do: one button each. */
  function cardScreen() {
    if (!person) return go("helper", true);
    const p = person, can = [];
    $("#card-cents").textContent = amount(p.cents);
    const state = !p.account ? t("The account is not open yet.")
      : p.movesAt ? t("Their old account moves to this card on {date}.", { date: day(p.movesAt) })
      : p.account.status !== "active" ? t("This account is locked.")
      : !p.level ? t("Not verified.")
      : p.account.heldUntil ? t("Verified. The first {units} can be fetched from {date}.", { date: day(p.account.heldUntil) })
      : p.until ? t("Verified until {date}.", { date: day(p.until) }) : t("Verified.");
    $("#card-state").textContent = state;
    $("#card-waits").hidden = !p.waitsCents;
    $("#card-waits").textContent = t("{amount} {units} more wait until a document proves the age.", { amount: amount(p.waitsCents) });
    if (!p.account) {
      can.push([t("Open the account"), () => sign({
        title: t("Open the account"), what: t("The card opens its account."), run: async (pin, stop) => (await shop(stop)).open(p, pin, t("Open an account for a card")),
      })]);
    } else if (!p.movesAt) {
      if (p.level) {
        can.push([t("Pay"), () => { to = null; $("#card-pay-form").reset(); go("card-pay"); }]);
        can.push([t("Fetch what is due"), () => sign({
          title: t("Fetch what is due"), what: t("Birthdays since the last time come to this account."),
          run: async (pin, stop) => (await shop(stop)).claim(p, pin, t("Fetch for a card")),
          done: (after) => toast(after.came ? t("It has arrived.") : t("Nothing is due now.")),
        })]);
      }
      if (phoneCheckPossible()) can.push([t("Verify with a passport"), () => check({ account: p.id, name: null, back: "card", take: bring(p) })]);
      if (VOUCH.on && p.level < 2) can.push([t("Verify without a document"), () => { without = { hex: p.hex, account: p.id, back: "vouched", take: bring(p) }; go("vouched"); }]);
      if (VOUCH.on && p.level >= 2) can.push([t("Give their word for somebody"), () => core.scan(t("Give their word for somebody"), t("The code on the helper's phone."), (code) => {
        if (code.what !== "vouch") { toast(t("That is not the code of somebody without a document.")); return go("card", true); }
        sign({
          replace: true, title: t("Their word"),
          what: t("“I know this person. They are real and have no account yet, or cannot get into it any more.” If it is not true, this card can never say it again."),
          run: async (pin, stop) => { const s = await shop(stop); await s.vouchWith(p, code.account, pin, t("Pass on somebody's word")); return s.look(p.key); },
          done: () => toast(t("Their word counts.")),
        });
      }, "card")]);
    }
    $("#card-ways").replaceChildren(...can.map(([text, run], i) => ui.button(text, i === 0, run)));
  }
  /** The answer of the identity service, for the card to sign. */
  const bring = (p) => (answer) => sign({
    replace: true, title: t("Checked"), what: t("The card takes the verification into its account."),
    run: async (pin, stop) => (await shop(stop)).present(p, answer, pin, t("Verify the holder of a card")),
    done: () => toast(t("Verified.")),
  });

  // ------------------------------------------------------------ paying
  let to = null; // { account (hex), name }
  const payScreen = () => {
    if (!person) return go("helper", true);
    $("#card-pay-who").textContent = to ? to.name : t("Nobody yet");
    $("#card-pay-most").textContent = t("At most {amount} now: a card pays no more than {limit} a day.", { amount: amount(person.payCents), limit: amount(CARD.dailyLimitCents) });
  };
  $("#card-pay-scan").addEventListener("click", () => core.scan(t("Who gets it"), t("The payment code of the other person."), (code) => {
    if (code.what !== "pay") toast(t("That is not a payment code."));
    else {
      to = { account: code.account, name: code.name.trim().slice(0, 60) || t("Someone") };
      if (code.cents) $("#card-pay-amount").value = amount(code.cents);
    }
    go("card-pay", true);
  }, "card-pay"));
  $("#card-pay-card").addEventListener("click", async () => {
    const other = await touch("card-pay", $("#card-pay-who"));
    if (other === undefined) return;
    if (!other?.account) { $("#card-pay-who").textContent = t("This card is new: set it up first."); return; }
    if (other.hex === person.hex) { $("#card-pay-who").textContent = t("That is the card that pays."); return; }
    to = { account: other.hex, name: t("The holder of the other card") };
    payScreen();
  });
  $("#card-pay-form").addEventListener("submit", (e) => {
    e.preventDefault();
    const cents = centsOf($("#card-pay-amount").value), payer = person, receiver = to;
    if (!receiver) return toast(t("Scan first who gets it."));
    if (!cents) return toast(t("That is not an amount."));
    if (cents > payer.payCents) return toast(SAYS["too-much"]());
    e.target.reset();
    sign({
      replace: true, title: t("Pay"), cents, what: t("to {name}", { name: receiver.name }),
      run: async (pin, stop) => (await shop(stop)).pay(payer, receiver.account, cents, pin, t("Pass on a payment")),
      done: () => toast(t("Paid.")),
    });
  });

  // ------------------------------------------------------------ somebody without a document
  let without = null; // { hex, account, take(answer), back }
  async function vouchedScreen() {
    const who = without;
    if (!who) return go("helper", true);
    ui.drawQr($("#vouched-qr"), D.vouchCode(who.hex));
    $("#vouched-lid").textContent = t("Birthdays above {lid} are paid only once a document proves the age.", { lid: RULES.unprovenAgeLid });
    $("#vouched-film").disabled = true;
    $("#vouched-words").textContent = t("One moment …");
    // Nothing stays of the person before. Who has an account was born when it says.
    const born = $("#vouched-born");
    $("#vouched-form").reset();
    born.readOnly = false;
    const signal = task.run("vouched");
    D.read(C.at.capitaAccount(who.account)).then((bytes) => {
      const known = C.decodeAccount(bytes)?.born;
      if (known && !signal.aborted) { born.value = known; born.readOnly = true; }
    }).catch(() => { /* the ledger compares it too */ });
    const enough = await D.waitFor(async () => {
      const said = await (await shop()).words(who.hex);
      if (signal.aborted) return false;
      $("#vouched-words").textContent = said.done ? t("They gave their word before.")
        : t("A helper: {helper} · Others: {n} of {all}", { helper: said.helper ? "✓" : "–", n: said.others, all: VOUCH.vouchers });
      $("#vouched-me").hidden = said.mine || said.done;
      return said.done || (said.helper && said.others >= VOUCH.vouchers);
    }, 3600, signal, 3000).catch(() => null);
    if (enough && !signal.aborted) $("#vouched-film").disabled = false;
  }
  $("#vouched-me").addEventListener("click", async () => {
    try {
      await (await shop()).vouch(without.hex, t("Give your word"));
      $("#vouched-me").hidden = true;
    } catch (e) { const why = words(e); if (why) toast(why); }
  });
  $("#vouched-form").addEventListener("submit", (e) => {
    e.preventDefault();
    const born = $("#vouched-born").value;
    e.target.reset();
    task.stop();
    check({ ...without, name: null, born });
  });
  $("#vouch-yes").addEventListener("click", async () => {
    if (!waiting) return go("helper", true);
    try {
      await (await shop()).vouch(waiting, t("Give your word"));
      waiting = null;
      toast(t("Thank you. Your word counts."));
      go("home", true);
    } catch (e) { const why = words(e); if (why) toast(why); }
  });

  // ------------------------------------------------------------ the first screen
  async function helper() {
    person = job = null;
    const reads = phoneCheckPossible();
    $("#helper-note").textContent = reads ? "" : t("This device cannot read passports: helpers need the {app} app on a phone with NFC.");
    // Whoever gives their word for somebody needs a camera only.
    $("#helper-scan").disabled = !(reads || VOUCH.on) || !D.on();
    $("#helper-card").hidden = !CARD.on;
    $("#helper-card-later").hidden = CARD.on;
    if (!CARD.on) return;
    const buttons = ["#card-read", "#card-new"].map($), note = $("#helper-card-note");
    for (const b of buttons) b.disabled = true;
    const reader = await cardReader().catch(() => "no");
    const may = reader === "yes" && D.on() && (await shop().then((s) => s.mayCarry()).catch(() => false));
    for (const b of buttons) b.disabled = !may;
    note.textContent = reader === "no" ? t("This device cannot read cards.")
      : reader === "off" ? t("Switch on NFC in the phone's settings first.")
      : may ? "" : t("Only accredited helpers can do this.");
  }

  return {
    render: {
      helper,
      way() { if (!phone) go("helper", true); },
      card: need(cardScreen),
      "card-pay": need(payScreen),
      "card-pin": need(pinScreen),
      vouched: need(vouchedScreen),
      vouch: need(() => { if (!waiting) go("helper", true); }),
    },
    entries: manifest.entries.map((e) => ({ ...e, visible: () => D.on() })),
  };
}
