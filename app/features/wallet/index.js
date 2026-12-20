// SPDX-License-Identifier: AGPL-3.0-only
// The wallet (ADR 0034 point 5): the balance, birthdays, receiving and
// sending, the history – and the demo. On a test network the money is the
// ledger's (ADR 0027): balance, payments and birthdays come from the chain,
// every payment is signed by this device's key. Without one the app is a
// demo; its rules live in logic.js.
// Battery: no timers, no polling – money is read and collected when the app
// comes to the screen. One exception: the Receive screen looks for the
// payment it waits for, while it is open.
//
// Keeps (prefixed "wallet."): "demo" – the demo's state, "book" – what this
// device last read from the ledger (money.js), "offset" – the demo's jump
// ahead in time, "country" – where the person lives (said in Settings; until
// then the phone's language tells, price.js), "rates" – today's
// exchange rates (price.js).
import * as L from "./logic.js";
import * as M from "./money.js";
import * as P from "./price.js";
import * as R from "../../native/reminder.js";

export const manifest = Object.freeze({
  id: "wallet",
  title: "Wallet",
  screens: ["gift", "verified", "receive", "send", "amount", "sent", "history"],
  start: "gift",
  entries: [],
  settings: [],
  parts: ["home.top", "home.bottom", "settings.about", "settings.more"],
  rules: ["issuance", "verification"],
  uses: [
    "go", "toast", "words", "store", "bus", "scan", "task.run", "account.name", "account.exists", "account.reset", "ui.plain", "ui.drawQr",
    "device.on", "device.hasKey", "device.current", "device.money", "device.claimDue", "device.waitFor",
    "device.canReceive", "device.pay", "device.payCode", "device.wantDays", "device.stopMove",
  ],
  events: {
    on: ["core.account.created", "core.account.renamed", "core.key.ready", "core.screen.home", "core.screen.settings", "verify.done", "wallet.give"],
    emit: [],
  },
});

export const html = `
  <!-- 25–40 s: the moment -->
  <section class="screen center" data-screen="gift">
    <p class="kicker" id="gift-hello">Welcome</p>
    <!-- issuance.welcome.seed of rules/alpha.toml -->
    <div class="amount huge" aria-label="1.00 {units}"><span>1.00</span><small>{units}</small></div>
    <p class="lead">Your welcome gift – everyone gets one, once verified.</p>
    <p>Verify once, free. Then every birthday brings {units} by your age – as many as sales between members cover.</p>
    <div class="grow"></div>
    <button class="btn primary" data-go="home">Open {app}</button>
  </section>

  <!-- the moment after a verification: the welcome gift, at once (ADR 0036) -->
  <section class="screen center" data-screen="verified">
    <div class="tick" aria-hidden="true">✓</div>
    <p class="kicker">Verified</p>
    <div class="amount huge" id="verified-amount"><span id="verified-cents">0.00</span><small>{units}</small></div>
    <p class="lead" id="verified-lead"></p>
    <p id="verified-next"></p>
    <div class="grow"></div>
    <button class="btn" id="verified-notify" hidden>Allow notifications</button>
    <p class="sub" id="verified-notify-note" hidden>So {app} can tell you when your birthday {units} arrive.</p>
    <button class="btn primary" data-go="home">Done</button>
  </section>

  <section class="screen center" data-screen="receive">
    <button class="back" data-back aria-label="Back">‹</button>
    <h2>Receive</h2>
    <p>Show this to the person paying you.</p>
    <div class="qr" id="qr" role="img" aria-label="Your payment code"></div>
    <p class="who" id="receive-name"></p>
    <p class="sub" id="receive-state" role="status"></p>
    <details id="price-help">
      <summary>What could I ask?</summary>
      <label class="label" for="price-country">Where you live</label>
      <select id="price-country" class="field small price-country"></select>
      <label class="label" for="price-local" id="price-local-label">Your price</label>
      <input id="price-local" class="field small" inputmode="decimal" placeholder="0.00">
      <p class="sub" id="price-hint" role="status"></p>
      <button class="btn small" id="price-use" hidden></button>
      <p class="fine">A recommendation only – you set the price. Price levels: World Bank (CC BY 4.0).</p>
    </details>
    <label class="label" for="receive-amount">Ask for an amount (optional)</label>
    <input id="receive-amount" class="field small" inputmode="decimal" placeholder="0.00">
  </section>

  <section class="screen" data-screen="send">
    <button class="back" data-back aria-label="Back">‹</button>
    <h2>Send to</h2>
    <button class="btn" id="scan">Scan their code</button>
    <h3 class="section">People</h3>
    <ul class="list pick" id="people"></ul>
  </section>

  <section class="screen" data-screen="amount">
    <button class="back" data-back aria-label="Back">‹</button>
    <h2 id="amount-to">To</h2>
    <div class="amount big entry"><span id="amount-show">0</span><small>{units}</small></div>
    <p class="sub" id="amount-local"></p>
    <p class="sub" id="amount-hint"></p>
    <div class="keys" id="keys">
      <button>1</button><button>2</button><button>3</button>
      <button>4</button><button>5</button><button>6</button>
      <button>7</button><button>8</button><button>9</button>
      <button>.</button><button>0</button><button aria-label="Delete">⌫</button>
    </div>
    <button class="btn primary" id="send-go" disabled>Send</button>
  </section>

  <section class="screen center" data-screen="sent">
    <div class="tick" aria-hidden="true">✓</div>
    <h2 id="sent-text">Sent</h2>
    <div class="grow"></div>
    <button class="btn primary" data-go="home">Done</button>
  </section>

  <section class="screen" data-screen="history">
    <button class="back" data-back aria-label="Back">‹</button>
    <h2>History</h2>
    <!-- task 2.41: this year by kind (money-flows.md) -->
    <div class="overview" id="overview"></div>
    <h3 class="section">Every line</h3>
    <ul class="list" id="all"></ul>
  </section>`;

export const parts = {
  "home.top": `
    <div class="balance">
      <div class="amount big"><span id="balance">0.00</span><small>{units}</small></div>
      <p class="sub" id="balance-sub"></p>
      <!-- rule 2: what one unit is worth today where the person lives -->
      <button class="link value-today" id="value-today" data-go="settings" hidden></button>
    </div>
    <div class="card next" id="next-card"></div>
    <div class="row">
      <button class="btn" data-go="receive">Receive</button>
      <button class="btn" data-go="send">Send</button>
    </div>`,
  "home.bottom": `
    <h3 class="section">Recent</h3>
    <ul class="list" id="recent"></ul>
    <button class="link" data-go="history">See all</button>`,
  "settings.about": `
      <p class="fine" id="verified-until"></p>
      <label class="label" for="home-country">Where you live</label>
      <select id="home-country" class="field small price-country"></select>
      <p class="fine">Shows prices in your own currency too. Until you choose, the country
        comes from your phone's language. The app reads a public table of exchange rates from
        cdn.jsdelivr.net, at most once a day; the request says nothing about you.</p>`,
  "settings.more": `
    <div class="card demo" id="settings-demo">
      <p class="label">Demo</p>
      <div class="row wrap">
        <button class="btn small" id="demo-pay">A friend pays you 2.00</button>
        <button class="btn small" id="demo-week">One week later</button>
        <button class="btn small" id="demo-reset">Start again</button>
      </div>
    </div>`,
};

const DEMO_PEOPLE = ["Anna", "Ben", "Chiara", "Dev", "Ewa"];
/** The ledger's clock follows its blocks: a birthday counts a minute after it began. */
const CLOCK_SLACK = 60000;

export function install(core) {
  const { go, toast, store, bus, account, ui, words: W, device: D } = core;
  const $ = (sel) => document.querySelector(sel);

  // ------------------------------------------------------------ the demo's state
  /** Money on the ledger: this device is on a test network and has its key. */
  const real = () => D.on() && D.hasKey();
  // The demo can jump ahead in time; the ledger's time is the world's.
  const now = () => Date.now() + (real() ? 0 : Number(store.get("offset") || 0));
  let state = load();
  function load() {
    try { const s = JSON.parse(store.get("demo")); return s && s.v === 1 ? s : null; } catch { return null; }
  }
  function save() { store.set("demo", JSON.stringify(state)); }
  /** The state of the account the core knows – made afresh if this feature has none yet. */
  function mine() {
    if (!account.exists()) return (state = null);
    if (!state) { state = L.newAccount(account.name(), now()); save(); }
    return state;
  }
  bus.on("core.account.created", ({ name }) => { state = L.newAccount(name, now()); save(); });
  bus.on("core.account.renamed", ({ name }) => { if (mine()) { state = { ...state, name }; save(); } });

  // ------------------------------------------------------------ screens
  const render = {
    gift() {
      if (!mine()) return go("welcome", true);
      $("#gift-hello").textContent = `Welcome, ${account.name()}`;
    },
    // The moment after a verification: the welcome gift, what birthdays bring
    // at today's numbers, and the ask to allow notifications (ADR 0036).
    verified() {
      if (!mine()) return go("home", true);
      const f = face();
      if (!f.verified) return go("home", true);
      const first = firstCents > 0 || (!!f.held && f.gift > 0);
      $("#verified-amount").hidden = !first;
      $("#verified-cents").textContent = L.formatCents(firstCents || f.gift);
      $("#verified-lead").textContent = f.held ? heldText(f)
        : first ? "Your welcome gift. It is yours now." : "You are verified for a year.";
      const next = f.next;
      $("#verified-next").textContent = !next ? ""
        : next.cents > 0
          ? `From now on every birthday brings ${W.units} by your age, all at once – at today's numbers ${L.formatCents(next.cents)} ${W.units} on ${birthdayText(next.t)}.`
          : `From now on your birthdays bring ${W.units} by your age, as soon as sales between members cover them. Next birthday: ${birthdayText(next.t)}.`;
      offerReminder();
      remind(f);
    },
    receive() {
      $("#receive-name").textContent = account.name();
      $("#receive-state").textContent = "";
      drawQr();
      fillCountries();
      recommend();
      if (real()) watchReceive();
    },
    send() {
      mine();
      // On the ledger: the people this device paid before. Demo: made-up people.
      const recent = [...new Set(state.history.filter((h) => h.who).map((h) => h.who).reverse())];
      const people = real()
        ? theBook().people
        : [...recent, ...DEMO_PEOPLE.filter((p) => !recent.includes(p))].slice(0, 6).map((name) => ({ name }));
      const ul = $("#people");
      if (!people.length) {
        const li = document.createElement("li");
        li.className = "empty";
        li.textContent = "People you pay appear here.";
        return ul.replaceChildren(li);
      }
      ul.replaceChildren(...people.map((p) => {
        const li = document.createElement("li");
        li.textContent = p.name;
        li.tabIndex = 0;
        li.addEventListener("click", () => pickPerson(p));
        li.addEventListener("keydown", (e) => { if (e.key === "Enter") pickPerson(p); });
        return li;
      }));
    },
    amount() {
      if (!sendTo) return go("send", true);
      $("#amount-to").textContent = sendTo.kind === "kudos" ? `Kudos for ${sendTo.name}` : `To ${sendTo.name}`;
      entry = asked ? (asked / 100).toFixed(2) : "";
      asked = null;
      showEntry();
      // What may be sent is the ledger's word, read afresh.
      if (real()) sync().then(() => { if (location.hash === "#amount") showEntry(); }).catch(() => {});
    },
    history() {
      mine();
      const f = face();
      paintOverview(f);
      list($("#all"), [...f.history].reverse());
    },
  };
  bus.on("core.screen.settings", fillCountries);
  bus.on("core.screen.home", () => {
    if (!mine()) return;
    if (real()) refreshHome(); else collectNow();
    paintHome();
    paintValue();
  });
  bus.on("core.screen.settings", () => {
    if (!mine()) return;
    $("#settings-demo").hidden = real();
    const d = real() ? M.daysLeft(view(), now()) : L.daysLeft(state, now());
    $("#verified-until").textContent = d === null ? "Not verified yet." : d > 0 ? `Verified – ${d} days left this year.` : "Verification has run out.";
  });

  function list(ul, items) {
    if (!items.length) {
      const li = document.createElement("li");
      li.className = "empty";
      li.textContent = "Nothing yet";
      return ul.replaceChildren(li);
    }
    ul.replaceChildren(...items.map((h) => {
      const li = document.createElement("li");
      const left = document.createElement("span");
      left.textContent = W.fill(L.describe(h));
      const when = document.createElement("span");
      when.className = "when";
      when.textContent = day(h.t);
      left.append(when);
      const c = document.createElement("span");
      c.className = "c" + (h.cents > 0 ? " plus" : "");
      c.textContent = (h.cents > 0 ? "+" : "") + L.formatCents(h.cents);
      li.append(left, c);
      return li;
    }));
  }
  // The year by kind (task 2.41): last birthday, what came in, what went out.
  // Built from text nodes: names of projects are never read as markup.
  function paintOverview(f) {
    const o = L.overview(f.history, now());
    const el = (tag, cls, text) => {
      const e = document.createElement(tag);
      if (cls) e.className = cls;
      if (text !== undefined) e.textContent = text;
      return e;
    };
    const row = (label, cents, cls = "") => {
      const li = el("li", cls);
      li.append(el("span", "", label), el("span", "c", `${L.formatCents(cents)} ${W.units}`));
      return li;
    };
    const parts = [];
    if (o.lastBirthday) {
      parts.push(el("p", "sub", `Last birthday: +${L.formatCents(o.lastBirthday.cents)} ${W.units} – ${day(o.lastBirthday.t)}`));
    }
    const side = (title, lines, total) => {
      if (!lines.length) return;
      parts.push(el("h3", "section", title));
      const ul = el("ul", "list sums");
      for (const l of lines) {
        ul.append(row(W.fill(l.line), l.cents));
        for (const p of l.projects) ul.append(row(p.name, p.cents, "sub"));
      }
      if (lines.length > 1) ul.append(row("Together", total, "total"));
      parts.push(ul);
    };
    side(`Received in ${o.year}`, o.in, o.inCents);
    side(`Spent in ${o.year}`, o.out, o.outCents);
    if (!o.in.length && !o.out.length) parts.push(el("p", "sub", `Nothing came in or went out in ${o.year} yet.`));
    $("#overview").replaceChildren(...parts);
  }
  function day(t) {
    const n = now();
    if (L.sameDay(t, n)) return "Today";
    if (L.sameDay(t, n - 86400000)) return "Yesterday";
    return new Date(t).toLocaleDateString("en-GB", { day: "numeric", month: "short" });
  }

  /** A birthday as a day: it begins at 00:00 UTC, so the day is read in UTC. */
  /** A move's moment (seconds), as day and time where the person is. */
  function moveText(secs) {
    return new Date(secs * 1000).toLocaleString("en-GB", { day: "numeric", month: "long", hour: "2-digit", minute: "2-digit" });
  }
  // Text M7 (owner draft, verification §9.4c H7).
  function heldText(f) {
    return `Your ${L.formatCents(f.gift)} ${W.units} are created on ${moveText(f.held)} – we use the week to make sure every account is one real person.`;
  }
  function birthdayText(t) {
    return new Date(t).toLocaleDateString("en-GB", { day: "numeric", month: "long", timeZone: "UTC" });
  }

  // ------------------------------------------------------------ notifications
  // Asked once, right after a verification, and only by a tap (rules diary 4).
  // The reminder itself is the phone's (native/reminder.js).
  async function offerReminder() {
    const ask = await R.canAsk();
    $("#verified-notify").hidden = !ask;
    $("#verified-notify-note").hidden = !ask;
  }
  $("#verified-notify").addEventListener("click", async () => {
    await R.ask();
    render.verified();
  });
  /**
   * Sets the reminder for the next birthday, if the verification still holds
   * then (rule 14: a birthday without one brings nothing). Without the
   * ledger's word there is nothing to go by: what is set stays.
   */
  function remind(f) {
    if (real() && !view()) return;
    if (f.held) {
      // The end of the new-member hold: the gift waits for the app.
      R.setReminder(f.held * 1000, `Open ${W.app} to receive your welcome gift.`);
      return;
    }
    const t = f.next?.t;
    const holds = t !== undefined && (real() ? M.isVerified(view(), t) : L.isVerified(state, t));
    // The demo's clock may run ahead of the phone's.
    R.setReminder(holds ? R.remindAt(t, CLOCK_SLACK) - (now() - Date.now()) : null, `Open ${W.app} to see your birthday ${W.units}.`);
  }
  // Started afresh: nothing of the old account is left to remind of.
  if (!account.exists()) R.setReminder(null);

  // ------------------------------------------------------------ what the screens show
  const LAPSED = `Your verification has run out. Your ${W.units} stay – verify again to send them.`;
  // One face for both kinds of money: the ledger's on a test network, else the demo's.
  function face() {
    const t = now();
    if (!real()) {
      return {
        cents: state.balanceCents, spendable: L.isLapsed(state, t) ? 0 : L.spendableCents(state), lapsed: L.isLapsed(state, t),
        verified: L.isVerified(state, t), renew: state.verifiedAt !== null, next: L.nextBirthday(state, t),
        history: state.history, due: 0, note: L.isLapsed(state, t) ? LAPSED : "",
      };
    }
    const v = view();
    return {
      cents: v?.cents ?? 0, spendable: M.isLapsed(v, t) ? 0 : M.spendableCents(v), lapsed: M.isLapsed(v, t),
      verified: M.isVerified(v, t), renew: M.wasVerified(v), next: M.nextBirthday(v, t),
      history: theBook().history, due: waiting ? M.claimableCents(v, t - CLOCK_SLACK) : 0,
      // a key move (ADR 0028): this account leaves for a new key, or one comes to it
      leaving: v?.account?.status === "moving" ? v.account.moveUntil : null, arriving: v?.incoming ?? null,
      // the new-member hold (ADR 0044): the welcome gift waits until then
      held: M.isHeld(v, t) ? M.heldUntil(v) : null, gift: v?.account?.carriedCents ?? 0, release: M.releases(v, t),
      note: note || M.statusNote(v) || (M.isLapsed(v, t) ? LAPSED : "") || (v && !v.account ? `${W.app} opens your account when you verify.` : ""),
    };
  }

  function paintHome() {
    const f = face();
    remind(f);
    $("#balance").textContent = L.formatCents(f.cents);
    const card = $("#next-card");
    $("#balance-sub").textContent = f.note;
    // Built from text nodes: nothing of a person's data is ever read as markup.
    const title = document.createElement("p");
    title.className = "title";
    const text = document.createElement("p");
    const items = [title, text];
    if (f.leaving) {
      // Old phone (text M17, owner O53): money locked, the move, "This was not me".
      title.textContent = "Your account is moving to a new phone";
      text.textContent = `It moves on ${moveText(f.leaving)}. Your money is locked until then. Not you? Tap “This was not me” – then a person of the association checks who it belongs to.`;
      const b = document.createElement("button");
      b.className = "btn";
      b.textContent = "This was not me";
      b.addEventListener("click", async () => {
        b.disabled = true;
        try { await D.stopMove(); toast("The move is stopped. A person of the association will check."); } catch (e) { toast(ui.plain(e) || "Not stopped."); }
        refreshHome();
      });
      items.push(b);
    } else if (f.arriving) {
      // New phone (text M16, owner O53): held for a week, with the date.
      title.textContent = "Welcome back!";
      text.textContent = `Your account is moving to this phone. For your safety your money is held for 7 days and arrives on ${moveText(f.arriving)}. Nothing is lost: birthdays keep counting.`;
    } else if (f.held) {
      // The new-member hold (text M7, verification §9.4c): nothing created yet.
      title.textContent = "Your welcome gift is on its way";
      text.textContent = heldText(f);
    } else if (!f.verified) {
      title.textContent = f.renew ? "Verify again" : "Receive your welcome gift";
      text.textContent = f.renew
        ? `Your year is over. Verify again to receive ${W.units} on your next birthday.`
        : `Verify once – about two minutes, free. Then every birthday brings ${W.units} by your age.`;
      const b = document.createElement("button");
      b.className = "btn primary";
      b.dataset.go = "verify";
      b.textContent = "Verify";
      items.push(b);
    } else if (f.due > 0) {
      // The birthday Capita wait for a confirmation with this device's key.
      title.textContent = f.release ? "Your welcome gift is here" : `${L.formatCents(f.due)} ${W.units} for your birthday`;
      text.textContent = f.release ? "Confirm on this device to receive it." : "Happy birthday! Confirm on this device to receive them.";
      const b = document.createElement("button");
      b.className = "btn primary";
      b.textContent = "Receive";
      b.addEventListener("click", async () => { b.disabled = true; await birthdays(true); paintHome(); });
      items.push(b);
    } else if (f.next) {
      // No promise: sales between members decide what the day pays (ADR 0036).
      if (f.next.cents > 0) {
        title.textContent = `${L.formatCents(f.next.cents)} ${W.units} on your birthday`;
        text.textContent = `By your age, at today's numbers, all at once, on ${birthdayText(f.next.t)}. Sales between members decide the day's amount. They stay yours until you receive them.`;
      } else {
        title.textContent = `${W.units} on your birthdays`;
        text.textContent = `By your age, as soon as sales between members cover them. Next birthday: ${birthdayText(f.next.t)}.`;
      }
    } else {
      title.textContent = "You are verified";
      text.textContent = `${W.units} arrive on your birthdays once your date of birth is known: verify with your passport.`;
    }
    card.replaceChildren(...items);
    list($("#recent"), f.history.slice(-4).reverse());
  }

  // ------------------------------------------------------------ money on the ledger (ADR 0027)
  // The book of this device: what it last read from the ledger and the lines
  // of its history (money.js). The ledger is asked when a screen needs it.
  let book = null;
  let note = ""; // said under the balance when the ledger cannot be reached
  let waiting = false; // birthday Capita wait for a tap (the confirmation did not come by itself)
  let quietUntil = 0; // after a claim that brought nothing: do not ask again at once
  let busy = false;
  let firstCents = 0; // what the verification just made brought, for the Verified screen

  function theBook() {
    const acc = D.current().account;
    if (book?.account === acc) return book;
    try {
      const saved = JSON.parse(store.get("book"));
      book = saved && saved.v === 1 && saved.account === acc ? saved : M.newBook(acc);
    } catch { book = M.newBook(acc); }
    return book;
  }
  function keepBook(next) { book = next; store.set("book", JSON.stringify(book)); }
  const view = () => theBook().view;
  // Every look at the money also reads the live numbers of the days its
  // birthdays would be paid with (payout schedule, ADR 0036).
  D.wantDays((seen) => M.birthdayDays(seen, Date.now()));

  /** Reads the ledger and writes down what changed; `as` names what this device just did. */
  async function sync(as = null) {
    const seen = await D.money();
    keepBook(M.settle(theBook(), seen, Date.now(), as));
    return seen;
  }

  const onHome = () => location.hash === "#home";
  async function refreshHome() {
    if (busy) return;
    busy = true;
    try {
      await sync();
      note = "";
      if (onHome()) paintHome();
      await birthdays(false);
    } catch (e) {
      note = ui.plain(e) ? `No connection – this is what ${W.app} saw last.` : "";
    } finally {
      busy = false;
      if (onHome()) paintHome();
    }
  }
  // The core made this device's key after a new account (first minute).
  bus.on("core.key.ready", () => { if (onHome() && mine()) refreshHome(); });

  /**
   * Claims the birthdays that fell due – by itself when the app comes to the
   * screen. The device's key signs: a phone asks for fingerprint or face. If
   * that is not given (or the browser wants a tap first), the home screen
   * offers it.
   */
  async function birthdays(byTap) {
    const t = Date.now() - CLOCK_SLACK;
    // The first claim after the new-member hold releases the welcome gift
    // and makes the person a member, even if nothing is due (ADR 0044).
    const release = M.releases(view(), t);
    const due = M.claimableCents(view(), t);
    if (due <= 0 && !release) { waiting = false; return; }
    if (!byTap && (waiting || Date.now() < quietUntil)) return;
    try {
      const before = theBook().cents ?? 0;
      const after = await D.claimDue(release ? "Receive your welcome gift" : `Receive your birthday ${W.units}`);
      waiting = false;
      if (!after) { quietUntil = Date.now() + 3600000; return; }
      keepBook(M.settle(theBook(), after, Date.now(), { kind: release ? "welcome" : "birthday" }));
      const got = `+${L.formatCents(after.cents - before)} ${W.units}`;
      toast(release ? `Your welcome gift has arrived! ${got}` : `Happy birthday! ${got}`);
    } catch (e) {
      waiting = true;
      const why = ui.plain(e);
      if (byTap && why) toast(why);
    }
  }

  // ------------------------------------------------------------ collecting (demo)
  function collectNow() {
    if (!state) return;
    const r = L.collect(state, now());
    if (r.state === state) return;
    state = r.state;
    save();
    if (r.collected > 0) toast(`Happy birthday! +${L.formatCents(r.collected)} ${W.units}`);
  }
  document.addEventListener("visibilitychange", () => {
    if (document.visibilityState === "visible" && mine() && onHome()) {
      if (real()) refreshHome(); else collectNow();
      paintHome();
    }
  });

  // ------------------------------------------------------------ verification (features/verify)
  // On a test network the ledger pays the welcome gift in the transaction
  // that takes the claim: the book notes it. The demo verifies at a tap, a
  // person of 30, for free. Answers false when the demo cannot verify.
  bus.on("verify.done", async ({ onLedger }) => {
    if (onLedger) {
      const before = theBook().cents;
      const seen = await sync({ kind: "welcome" });
      firstCents = Math.max(0, seen.cents - (before ?? 0));
      return true;
    }
    if (!mine()) return false;
    const t = now();
    try { state = L.verify(state, t, L.demoBorn(t)); } catch { return false; }
    save();
    firstCents = [...state.history].reverse().find((h) => h.kind === "welcome" && h.t === state.verifiedAt)?.cents ?? 0;
    return true;
  });

  // ------------------------------------------------------------ receive
  function drawQr() {
    const cents = L.parseAmount($("#receive-amount").value);
    // The code carries the address; the screen never shows it.
    const name = account.name();
    ui.drawQr($("#qr"), real() ? D.payCode(name, cents) : `capita:demo/${encodeURIComponent(name)}${cents ? `?amount=${cents}` : ""}`);
  }
  $("#receive-amount").addEventListener("input", drawQr);

  // While the code is shown, the screen looks for the payment (every 3 s, at
  // most 5 minutes) and says when it has come. Leaving the screen stops it.
  async function watchReceive() {
    const signal = core.task.run("receive");
    try {
      await sync();
      const got = await D.waitFor(async () => {
        const before = theBook().cents ?? 0;
        const seen = await sync();
        return seen.cents > before ? seen.cents - before : null;
      }, 300, signal, 3000);
      if (got) $("#receive-state").textContent = `✓ ${L.formatCents(got)} ${W.units} received`;
    } catch { /* left the screen, or no connection: the home screen reads again */ }
  }

  // ------------------------------------------------------------ prices (rule 2)
  let table = null; // prices.json, read when first needed
  async function levels() {
    try {
      table ??= await (await fetch(new URL("prices.json", import.meta.url))).json();
    } catch { /* not there now: no recommendation */ }
    return table;
  }
  /** Where the person lives: as said, else as the phone's language tells ("" = unknown). */
  const country = () => store.get("country") || P.guessCountry(table, navigator.languages ?? [navigator.language]);
  /** The price level where this person lives, or null (unknown, or no rates). */
  async function here() {
    if (!(await levels()) || !country()) return null;
    return P.level(table, await P.rates(store), country());
  }
  /** The value window (rule 2): one unit today, in the money where the person lives. */
  async function paintValue() {
    const l = await here();
    const el = $("#value-today");
    el.hidden = !l;
    if (l) el.textContent = `1 ${W.unit} ≈ ${P.money(P.toLocal(l, 100), l.currency)} today where you live`;
  }
  async function fillCountries() {
    if (!(await levels())) return;
    const names = new Intl.DisplayNames(["en"], { type: "region" });
    const list = Object.keys(table.countries).map((cc) => [cc, names.of(cc)]).sort((a, b) => a[1].localeCompare(b[1]));
    for (const select of document.querySelectorAll(".price-country")) {
      if (!select.options.length) {
        select.replaceChildren(new Option("Choose a country", ""), ...list.map(([cc, name]) => new Option(name, cc)));
      }
      select.value = country();
    }
  }
  let recommended = 0;
  async function recommend() {
    const price = P.parsePrice($("#price-local").value);
    const l = await here();
    const where = country();
    // A later keystroke or choice has its own run.
    if (price !== P.parsePrice($("#price-local").value)) return;
    const currency = table?.countries[where]?.[0];
    $("#price-local-label").textContent = currency ? `Your price in ${currency}` : "Your price";
    recommended = l && price ? P.toCapita(l, price) : 0;
    // The largest amount a code can ask for.
    if (recommended > 999999999) recommended = 0;
    $("#price-use").hidden = !recommended;
    $("#price-use").textContent = `Ask for ${L.formatCents(recommended)} ${W.units}`;
    $("#price-hint").textContent = !where || !price ? ""
      : recommended ? `Recommended: ${L.formatCents(recommended)} ${W.units}`
        : "No recommendation right now.";
  }
  for (const select of document.querySelectorAll(".price-country")) {
    select.addEventListener("change", () => {
      store.set("country", select.value);
      for (const other of document.querySelectorAll(".price-country")) other.value = country();
      recommend();
      paintValue();
    });
  }
  $("#price-local").addEventListener("input", recommend);
  $("#price-use").addEventListener("click", () => {
    $("#receive-amount").value = L.formatCents(recommended).replace(/ /g, "");
    drawQr();
  });
  /** The grey figure for the buyer: about this much in their own money. */
  async function paintLocal(cents) {
    const l = cents > 0 ? await here() : null;
    if (cents !== (L.parseAmount(entry || "0") ?? 0)) return;
    $("#amount-local").textContent = l ? `≈ ${P.money(P.toLocal(l, cents), l.currency)} where you live` : "";
  }

  // ------------------------------------------------------------ send
  let sendTo = null; // { name, account } – the demo's people have no account
  let asked = null; // cents a scanned code asks for
  let entry = "";
  function pickPerson(p) { sendTo = p; asked = null; go("amount"); }
  // Kudos (features/kudos): a followed kudos button names whom to give to;
  // the payment is a plain one, the history says "Kudos to …" (rule 38: never a sale).
  bus.on("wallet.give", ({ name, account: to, kind }) => {
    if (!mine()) return;
    pickPerson({ name: L.cleanName(name) || "Someone", account: to, kind: kind === "kudos" ? "kudos" : "out" });
  });
  // Paying: the code on the other person's Receive screen (ADR 0027).
  $("#scan").addEventListener("click", () => {
    if (!real()) return toast("Here the camera opens. Demo: choose a person below.");
    core.scan("Scan their code", "The code on their Receive screen.", (code) => {
      if (code.what !== "pay") {
        toast(code.what === "demo" ? "That code comes from the demo. It is not on this network." : "That is not a payment code. Ask for the code on their Receive screen.");
        return go("send", true);
      }
      if (code.account === D.current().account) { toast("That is your own code."); return go("send", true); }
      sendTo = { name: L.cleanName(code.name) || "Someone", account: code.account };
      asked = code.cents;
      go("amount", true);
    }, "send");
  });
  $("#keys").addEventListener("click", (e) => {
    const b = e.target.closest("button");
    if (!b) return;
    const k = b.textContent;
    if (k === "⌫") entry = entry.slice(0, -1);
    else if (k === ".") { if (!entry.includes(".")) entry = (entry || "0") + "."; }
    else if (/^\d$/.test(k)) {
      const [, dec] = entry.split(".");
      if (dec !== undefined && dec.length >= 2) return;
      if (entry === "0") entry = "";
      if (entry.replace(".", "").length >= 7) return;
      entry += k;
    }
    showEntry();
  });
  function showEntry() {
    $("#amount-show").textContent = entry || "0";
    const cents = L.parseAmount(entry || "0") ?? 0;
    const can = face().spendable;
    paintLocal(cents);
    const ok = cents > 0 && cents <= can;
    $("#send-go").disabled = !ok;
    $("#send-go").textContent = cents > 0 ? `Send ${L.formatCents(cents)} ${W.units}` : "Send";
    $("#amount-hint").textContent = face().lapsed ? LAPSED : cents > can
      ? `You have ${L.formatCents(can)} to send.`
      : `Available: ${L.formatCents(can)}`;
  }
  $("#send-go").addEventListener("click", async () => {
    const cents = L.parseAmount(entry);
    const to = sendTo;
    if (!real()) {
      try {
        state = L.send(mine(), to.name, cents, now(), to.kind);
        save();
      } catch {
        return showEntry();
      }
    } else {
      // The ledger makes the payment; this device's key signs it (a phone
      // asks for fingerprint or face, and names amount and person).
      const amount = L.formatCents(cents);
      $("#send-go").disabled = true;
      $("#send-go").textContent = "Sending …";
      try {
        if (!(await D.canReceive(to.account))) throw new Error(`${to.name} has no ${W.app} account on this network.`);
        await sync();
        const after = await D.pay(to.account, cents, `Send ${amount} ${W.units} to ${to.name}`);
        keepBook(M.remember(M.settle(theBook(), after, Date.now(), { kind: to.kind ?? "out", who: to.name }), to.name, to.account));
      } catch (e) {
        showEntry();
        const why = ui.plain(e);
        if (why) $("#amount-hint").textContent = why;
        return;
      }
    }
    $("#sent-text").textContent = `${L.formatCents(cents)} ${W.units} ${to.kind === "kudos" ? "as kudos " : ""}to ${to.name}`;
    sendTo = null;
    go("sent", true);
  });

  // ------------------------------------------------------------ demo
  $("#demo-pay").addEventListener("click", () => {
    if (real() || !mine()) return;
    const who = DEMO_PEOPLE[state.history.length % DEMO_PEOPLE.length];
    state = L.receive(state, who, 200, now());
    save();
    toast(`${who} sent you 2.00 ${W.units}`);
  });
  $("#demo-week").addEventListener("click", () => {
    if (real()) return;
    store.set("offset", String(Number(store.get("offset") || 0) + 7 * 86400000));
    go("home");
  });
  $("#demo-reset").addEventListener("click", () => {
    store.del("demo"); store.del("offset"); state = null;
    account.reset();
    go("welcome", true);
  });

  return { render };
}
