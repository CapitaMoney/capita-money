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
import { arrivedCard, pastCard, stepCard } from "./years.js";
import * as P from "../../chain/price.js";
import * as R from "../../native/reminder.js";

export const manifest = Object.freeze({
  id: "wallet",
  title: "Wallet",
  room: "money",
  screens: [{ id: "gift", room: null }, "verified", "year", "receive", "send", "amount", "sent", "history"],
  start: "gift",
  entries: [],
  parts: ["home.top", "home.bottom", "you.top", "settings.about", "settings.more"],
  rules: ["issuance", "verification"],
  uses: [
    "go", "toast", "words", "store", "bus", "news", "shows", "scan", "task.run", "account.name", "account.exists", "account.reset", "ui.plain", "ui.row", "ui.drawQr",
    "device.on", "device.hasKey", "device.current", "device.money", "device.claimDue", "device.waitFor",
    "device.canReceive", "device.pay", "device.payCode", "device.wantDays", "device.stopMove", "device.general",
  ],
  events: {
    on: ["core.account.gone", "core.account.created", "core.account.renamed", "core.key.ready", "core.look", "core.screen.home", "core.screen.you", "core.screen.settings", "verify.done", "wallet.give", "wallet.country", "wallet.promise"],
    emit: ["wallet.order"],
  },
});

export const html = `
  <!-- 25–40 s: the moment -->
  <section class="screen center" data-screen="gift">
    <h2 class="kicker" id="gift-hello">Welcome</h2>
    <!-- issuance.welcome.seed of rules/alpha.toml -->
    <div class="amount huge" id="gift-amount"><span id="gift-cents">1.00</span><small>{units}</small></div>
    <p class="lead">Your welcome gift – everyone gets one, once verified.</p>
    <p>Verify once, free. Then every birthday brings {units} by your age – as many as sales between members cover.</p>
    <div class="grow"></div>
    <button class="btn primary" data-go="onward">Open {app}</button>
  </section>

  <!-- a year of the past has arrived (ADR 0120, 0181): the same small screen each time -->
  <section class="screen center" data-screen="year">
    <h2 class="kicker" id="year-title"></h2>
    <div class="amount huge" id="year-amount"><span id="year-cents">0.00</span><small>{units}</small></div>
    <p class="lead" id="year-lead"></p>
    <p id="year-next"></p>
    <div class="grow"></div>
    <button class="btn primary" id="year-go">Go on</button>
    <button class="link" id="year-all" hidden>All at once</button>
  </section>

  <!-- the moment after a verification: the welcome gift, at once (ADR 0036) -->
  <section class="screen center" data-screen="verified">
    <div class="tick" aria-hidden="true">✓</div>
    <h2 class="kicker">Verified</h2>
    <div class="amount huge" id="verified-amount"><span id="verified-cents">0.00</span><small>{units}</small></div>
    <p class="lead" id="verified-lead"></p>
    <p id="verified-next"></p>
    <div class="grow"></div>
    <button class="btn" id="verified-notify" hidden>Allow notifications</button>
    <p class="sub" id="verified-notify-note" hidden>So {app} can tell you when your birthday {units} arrive.</p>
    <button class="btn primary" data-go="onward">Done</button>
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
      <input id="price-local" class="field small" inputmode="decimal">
      <p class="sub" id="price-hint" role="status"></p>
      <button class="btn small" id="price-use" hidden></button>
      <p class="fine">A recommendation only – you set the price. Price levels: World Bank (CC BY 4.0).</p>
    </details>
    <label class="label" for="receive-amount">Ask for an amount (optional)</label>
    <input id="receive-amount" class="field small" inputmode="decimal">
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
      <button id="key-decimal" data-key=".">.</button><button>0</button><button aria-label="Delete">⌫</button>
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
    <div id="overview"></div>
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
    <div class="row">
      <button class="btn" data-go="receive">Receive</button>
      <button class="btn" data-go="send" data-lock="pay">Send</button>
    </div>
    <!-- the next {units}: what is coming, nothing to do -->
    <div id="next" hidden>
      <h3 class="section" id="next-title"></h3>
      <p class="sub" id="next-text"></p>
    </div>`,
  "home.bottom": `
    <h3 class="section">Recent</h3>
    <ul class="list" id="recent"></ul>
    <button class="link" data-go="history">See all</button>`,
  "you.top": `
    <p class="sub" id="verified-until"></p>
    <p class="sub" id="closes-on" hidden></p>
    <button class="btn primary" id="you-verify" data-go="verify" hidden>Verify</button>`,
  "settings.about": `
      <label class="label" for="home-country">Where you live</label>
      <select id="home-country" class="field small price-country"></select>
      <p class="fine">Shows prices in your own currency too. Until you choose, the country
        comes from your phone's language. The app reads a public table of exchange rates from
        cdn.jsdelivr.net, at most once a day; the request says nothing about you.</p>`,
  "settings.more": `
    <div class="card demo" id="settings-demo">
      <p class="label">Demo</p>
      <div class="row">
        <button class="btn small" id="demo-pay">A friend pays you 2 {units}</button>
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
  const t = W.t;
  /** Cents as the language writes them: 12.50 or 12,50. */
  const money = (cents) => L.formatCents(cents, W.decimal);
  $("#gift-cents").textContent = money(100);
  $("#gift-amount").setAttribute("aria-label", `${money(100)} ${W.units}`);
  for (const id of ["#price-local", "#receive-amount"]) $(id).placeholder = money(0);
  $("#key-decimal").textContent = W.decimal;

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
      $("#gift-hello").textContent = t("Welcome, {name}", { name: account.name() });
      if (!D.on()) return;
      // Where every year of life pays once there is no gift: the years come
      // instead, each with its screen. Nothing is promised before that is known.
      const sheet = $('[data-screen="gift"]');
      sheet.style.visibility = "hidden";
      // Who does not get an answer in time gets the words of the gift.
      const late = new Promise((_, no) => setTimeout(no, 3000));
      Promise.race([general(), late]).then((g) => { if (M.yearsOn(g, Date.now()) && location.hash === "#gift") go("onward", true); }, () => {})
        .finally(() => { sheet.style.visibility = ""; });
    },
    // One year after the other, those that came last (kept in the history).
    year() {
      const years = real() ? arrivedYears() : [], it = years[yearAt];
      if (!it) return go("home", true);
      const f = face(), last = yearAt === years.length - 1;
      const words = arrivedCard(it, last ? f.past : years[yearAt + 1], f.left, { t, day: birthdayText });
      $("#year-title").textContent = words.title;
      $("#year-cents").textContent = money(it.cents);
      $("#year-lead").textContent = words.text;
      $("#year-next").textContent = words.next;
      $("#year-go").textContent = last ? t("Done") : t("Go on");
      $("#year-all").hidden = last;
    },
    // The moment after a verification: the welcome gift, what birthdays bring
    // at today's numbers, and the ask to allow notifications (ADR 0036).
    verified() {
      if (!mine()) return go("home", true);
      const f = face();
      if (!f.verified) return go("home", true);
      const first = firstCents > 0 || (!!f.held && f.gift > 0);
      $("#verified-amount").hidden = !first;
      $("#verified-cents").textContent = money(firstCents || f.gift);
      $("#verified-lead").textContent = f.held ? heldText(f)
        : first ? t("Your welcome gift. It is yours now.") : t("You are verified for a year.");
      const next = f.next;
      $("#verified-next").textContent = !next ? ""
        : next.cents > 0
          ? t("From now on every birthday brings {units} by your age, all at once – at today's numbers {amount} {units} on {day}.", { amount: money(next.cents), day: birthdayText(next.t) })
          : t("From now on your birthdays bring {units} by your age, as soon as sales between members cover them. Next birthday: {day}.", { day: birthdayText(next.t) });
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
        li.textContent = t("People you pay appear here.");
        return ul.replaceChildren(li);
      }
      ul.replaceChildren(...people.map((p) => ui.row(() => pickPerson(p), p.name)));
    },
    amount() {
      if (!sendTo) return go("send", true);
      $("#amount-to").textContent = sendTo.kind === "kudos" ? t("Kudos for {name}", { name: sendTo.name }) : t("To {name}", { name: sendTo.name });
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
  // Who has no account yet: what a birthday would bring at an age, by the
  // rules and numbers of today (features/join asks).
  let numbers = null; // the ledger's, read once a day for each network
  function general() {
    const of = `${D.current().audience} ${new Date().toDateString()}`;
    if (numbers?.of !== of) numbers = { of, all: D.general().catch((e) => { numbers = null; throw e; }) };
    return numbers.all;
  }
  bus.on("wallet.promise", async ({ age }) => {
    if (!D.on()) return { amount: `${money(L.birthdayCents(age))} ${W.units}`, years: false };
    const g = await general(), at = Date.now();
    const cents = g.rules.length ? M.birthdayPayout(M.rulesAt(g.rules, Math.floor(at / 1000)).issuance, age, null, M.paidOf(g.today) ?? 0) : 0;
    return { amount: cents > 0 ? `${money(cents)} ${W.units}` : null, years: M.yearsOn(g, at) };
  });
  let yearAt = 0; // which of the years that arrived is on the screen
  const arrivedYears = () => [...theBook().history].reverse().find((h) => h.kind === "year")?.years ?? [];
  $("#year-go").addEventListener("click", () => {
    if (yearAt < arrivedYears().length - 1) { yearAt++; return render.year(); }
    go("home", true);
  });
  $("#year-all").addEventListener("click", () => go("home", true));
  bus.on("core.account.gone", () => { store.del("demo"); store.del("offset"); state = null; });
  /** Money as somebody sees it who only looks around: empty, and nothing asked of the network. */
  function paintEmpty() {
    $("#balance").textContent = money(0);
    $("#balance-sub").textContent = t("Your {units} would arrive here.");
    $("#value-today").hidden = $("#next").hidden = true;
    list($("#recent"), []);
  }
  bus.on("core.screen.home", () => {
    if (!mine()) return paintEmpty();
    paintHome();
    paintValue();
  });
  // Time to look what is new (core/index.js): the money is read, and what
  // there is to say goes to the news – the core picks the card.
  bus.on("core.look", () => {
    if (!mine()) return;
    if (real()) refreshHome(); else collectNow();
    paintHome();
  });
  bus.on("core.screen.settings", () => { $("#settings-demo").hidden = !mine() || real(); });
  bus.on("core.screen.you", () => {
    if (!mine()) {
      $("#you-verify").hidden = $("#closes-on").hidden = true;
      $("#verified-until").textContent = t("You are looking around. What needs an account is grey.");
      return;
    }
    const f = face();
    $("#you-verify").hidden = f.verified || !!f.held;
    const d = real() ? M.daysLeft(view(), now()) : L.daysLeft(state, now());
    $("#verified-until").textContent = d === null && !(real() && M.isLapsed(view(), now())) ? t("Not verified yet.") : d > 0 ? t("Verified – {days} days left.", { days: d }) : t("Verification has run out.");
    const closes = real() ? M.closesOn(view(), now()) : null;
    $("#closes-on").hidden = closes === null;
    if (closes !== null) $("#closes-on").textContent = t("Closes by itself on {day}. Verify again any time before, and everything stays as it is.", { day: closingText(closes) });
  });

  function list(ul, items) {
    if (!items.length) {
      const li = document.createElement("li");
      li.className = "empty";
      li.textContent = t("Nothing yet");
      return ul.replaceChildren(li);
    }
    ul.replaceChildren(...items.map((h) => {
      const li = document.createElement("li");
      const left = document.createElement("span");
      left.textContent = L.describe(h, t);
      const when = document.createElement("span");
      when.className = "when";
      when.textContent = day(h.t);
      left.append(when);
      const c = document.createElement("span");
      c.className = "c" + (h.cents > 0 ? " plus" : "");
      c.textContent = (h.cents > 0 ? "+" : "") + money(h.cents);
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
      li.append(el("span", "", label), el("span", "c", `${money(cents)} ${W.units}`));
      return li;
    };
    const parts = [];
    if (o.lastBirthday) {
      parts.push(el("p", "sub", t("Last birthday: +{amount} {units} – {day}", { amount: money(o.lastBirthday.cents), day: day(o.lastBirthday.t) })));
    }
    const side = (title, lines, total) => {
      if (!lines.length) return;
      parts.push(el("h3", "section", title));
      const ul = el("ul", "list sums");
      for (const l of lines) {
        ul.append(row(t(l.line), l.cents));
        for (const p of l.projects) ul.append(row(p.name, p.cents, "sub"));
      }
      if (lines.length > 1) ul.append(row(t("Together"), total, "total"));
      parts.push(ul);
    };
    side(t("Received in {year}", { year: o.year }), o.in, o.inCents);
    side(t("Spent in {year}", { year: o.year }), o.out, o.outCents);
    if (!o.in.length && !o.out.length) parts.push(el("p", "sub", t("Nothing came in or went out in {year} yet.", { year: o.year })));
    $("#overview").replaceChildren(...parts);
  }
  function day(when) {
    const n = now();
    if (L.sameDay(when, n)) return t("Today");
    if (L.sameDay(when, n - 86400000)) return t("Yesterday");
    return new Date(when).toLocaleDateString(W.locale, { day: "numeric", month: "short" });
  }

  /** A birthday as a day: it begins at 00:00 UTC, so the day is read in UTC. */
  /** A move's moment (seconds), as day and time where the person is. */
  function moveText(secs) {
    return new Date(secs * 1000).toLocaleString(W.locale, { day: "numeric", month: "long", hour: "2-digit", minute: "2-digit" });
  }
  // Text M7 (owner draft, verification §9.4c H7).
  function heldText(f) {
    if (f.years) {
      return t("They are created on {day} – we use the week to make sure every account is one real person.", { day: moveText(f.held) });
    }
    return t("Your {amount} {units} are created on {day} – we use the week to make sure every account is one real person.", { amount: money(f.gift), day: moveText(f.held) });
  }
  /** The day an account closes by itself: years away, so the year belongs to it. */
  function closingText(when) {
    return new Date(when).toLocaleDateString(W.locale, { day: "numeric", month: "long", year: "numeric", timeZone: "UTC" });
  }
  function birthdayText(when) {
    return new Date(when).toLocaleDateString(W.locale, { day: "numeric", month: "long", timeZone: "UTC" });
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
      R.setReminder(f.held * 1000, t("Open {app} to receive your welcome gift."));
      return;
    }
    const at = f.next?.t;
    const holds = at !== undefined && (real() ? M.isVerified(view(), at) : L.isVerified(state, at));
    // The demo's clock may run ahead of the phone's.
    R.setReminder(holds ? R.remindAt(at, CLOCK_SLACK) - (now() - Date.now()) : null, t("Open {app} to see your birthday {units}."));
  }
  // Started afresh: nothing of the old account is left to remind of.
  if (!account.exists()) R.setReminder(null);

  // ------------------------------------------------------------ what the screens show
  const LAPSED = t("Your verification has run out. Your {units} stay – verify again to send them.");
  // The verification steps this app has a screen for, of those the identity
  // service offers (ADR 0120). The others come with their services.
  const HAS_SCREEN = ["document"];
  const offered = () => (D.current().checks ?? []).filter((kind) => HAS_SCREEN.includes(kind));
  // One face for both kinds of money: the ledger's on a test network, else the demo's.
  function face() {
    const at = now();
    if (!real()) {
      return {
        cents: state.balanceCents, spendable: L.isLapsed(state, at) ? 0 : L.spendableCents(state), lapsed: L.isLapsed(state, at),
        verified: L.isVerified(state, at), renew: state.verifiedAt !== null, next: L.nextBirthday(state, at),
        history: state.history, due: 0, note: L.isLapsed(state, at) ? LAPSED : "",
        missed: L.missedCents(state, at), waits: state.firstPaid ? 0 : L.RULES.seedCents,
      };
    }
    const v = view();
    return {
      cents: v?.cents ?? 0, spendable: M.isLapsed(v, at) ? 0 : M.spendableCents(v), lapsed: M.isLapsed(v, at),
      verified: M.isVerified(v, at), renew: M.wasVerified(v), next: M.nextBirthday(v, at),
      missed: M.missed(v, at).cents, waits: M.missed(v, at).gift,
      history: theBook().history,
      // On Money they are claimed by themselves (birthdays); elsewhere the news says that they are here.
      due: waiting || !onHome() ? M.claimableCents(v, at - CLOCK_SLACK) : 0,
      // a key move (ADR 0028): this account leaves for a new key, or one comes to it
      leaving: v?.account?.status === "moving" ? v.account.moveUntil : null, arriving: v?.incoming ?? null,
      // the new-member hold (ADR 0044): the welcome gift waits until then
      held: M.isHeld(v, at) ? M.heldUntil(v) : null, gift: v?.account?.carriedCents ?? 0, release: M.releases(v, at),
      // every year of life pays once (ADR 0120), while the rules have it on
      years: M.yearsOn(v, at), step: M.nextStep(v, at, offered()), past: M.nextPast(v, at), left: M.yearsLeft(v), locked: M.lockedCents(v),
      closed: v?.account?.status === "closed" && !v.rested, closes: M.closesSoon(v, at),
      note: note || M.statusNote(v, t) || (M.isLapsed(v, at) ? (M.closesSoon(v, at) ? t("Your verification has run out. Verify again to send your {units}.") : LAPSED) : "") || (v && !v.account ? t("{app} opens your account when you verify.") : ""),
    };
  }

  /** What the next {units} are and when they come; nothing to do for it. */
  function comes(f) {
    // The new-member hold (text M7, verification §9.4c): nothing created yet.
    if (f.held) return { title: f.years ? t("Your first {units} are on their way") : t("Your welcome gift is on its way"), text: heldText(f) };
    if (f.past) return pastCard(f.past, f.left, { t, money, day: birthdayText });
    if (!f.next) return { title: t("You are verified"), text: t("{units} arrive on your birthdays once your date of birth is known: verify with your passport.") };
    // No promise: sales between members decide what the day pays (ADR 0036).
    return f.next.cents > 0 ? {
      title: t("{amount} {units} on your birthday", { amount: money(f.next.cents) }),
      text: t("By your age, at today's numbers, all at once, on {day}. Sales between members decide the day's amount. They stay yours until you receive them.", { day: birthdayText(f.next.t) }),
    } : {
      title: t("{units} on your birthdays"),
      text: t("By your age, as soon as sales between members cover them. Next birthday: {day}.", { day: birthdayText(f.next.t) }),
    };
  }
  /** The account moves to another phone, or one comes to this phone (texts M17, M16; owner O53). */
  function moving(f) {
    if (f.leaving) {
      return {
        kind: "safety", tag: f.leaving,
        title: t("Your account is moving to a new phone"),
        text: t("It moves on {day}. Your money is locked until then. Not you? Tap “This was not me” – then a person of the association checks who it belongs to.", { day: moveText(f.leaving) }),
        do: [{ label: t("This was not me"), run: async () => {
          try { await D.stopMove(); toast(t("The move is stopped. A person of the association will check.")); } catch (e) { toast(ui.plain(e) || t("Not stopped.")); }
          await refreshHome();
        } }],
      };
    }
    return f.arriving ? {
      kind: "safety", tag: f.arriving,
      title: t("Welcome back!"),
      text: t("Your account is moving to this phone. For your safety your money is held for 7 days and arrives on {day}. Nothing is lost: birthdays keep counting.", { day: moveText(f.arriving) }),
    } : null;
  }
  /** Birthday {units} wait for a confirmation with this device's key. */
  function arrived(f) {
    if (!(f.due > 0) || !f.verified || (f.step && !f.renew)) return null;
    return {
      kind: "arrived",
      ...(f.years ? { title: t("{amount} {units} for the years of your life", { amount: money(f.due) }), text: t("Confirm on this device to receive them.") }
        : f.release ? { title: t("Your welcome gift is here"), text: t("Confirm on this device to receive it.") }
          : { title: t("{amount} {units} for your birthday", { amount: money(f.due) }), text: t("Happy birthday! Confirm on this device to receive them.") }),
      do: [{ label: t("Receive"), run: async () => { await birthdays(true); paintHome(); } }],
    };
  }
  /** The next step: to verify, to verify again, the next year of life. */
  function stepNews(f) {
    const verify = (label) => [{ label, go: "verify" }];
    if (f.step && !f.renew) {
      // One card at a time: the next step and the year of life it claims.
      return {
        kind: "step", tag: f.step.kind, ...stepCard(f.step, { t, money, day: birthdayText }, now()),
        more: f.locked > 0 ? [t("{amount} {units} stay in your account until you verify with your passport.", { amount: money(f.locked) })] : [],
        do: verify(t("Verify")),
      };
    }
    if (!f.verified) {
      // The counter of the missed (rule 5): said once, calmly, no deadline (owner O142).
      if (f.closed) return null; // by its holder or the authority: nothing to verify for
      if (f.closes) {
        return {
          kind: "step", tag: "closes", title: t("Your account closes by itself on {day}", { day: closingText(f.closes) }),
          text: t("It has been without a verification for a long time. On that day it closes, together with the {units} in it. Verify again any time before, and everything stays as it is."),
          do: verify(t("Verify again")),
        };
      }
      // Before the first verification no date of birth is known: only the gift counts.
      const counted = f.missed > 0 ? t("By now your birthdays could have brought {amount} {units}.", { amount: money(f.missed) })
        : f.waits > 0 ? t("{amount} {units} are waiting for you.", { amount: money(f.waits) }) : "";
      return {
        kind: "step", tag: f.renew ? "again" : "first",
        title: f.renew ? t("Verify again") : t("Receive your welcome gift"),
        text: f.renew
          ? t("Your year is over. Verify again to receive {units} on your next birthday.")
          : t("Verify once – about two minutes, free. Then every birthday brings {units} by your age."),
        more: [counted], do: verify(t("Verify")),
      };
    }
    // The month before its end: the next verification (ADR 0051).
    const left = real() ? M.daysLeft(view(), now()) : null;
    return left !== null && left * 86400 <= (D.current().renewSeconds ?? 0) ? {
      kind: "step", tag: "renew", title: t("Verify again"),
      text: t("Your verification ends in {days} days. Verify again so that your birthdays keep counting.", { days: left }),
      do: verify(t("Verify again")),
    } : null;
  }
  /** The balance, what comes next, and the news: words only, never read as markup. */
  function paintHome() {
    const f = face();
    remind(f);
    $("#balance").textContent = money(f.cents);
    $("#balance-sub").textContent = f.note;
    const next = f.leaving || f.arriving || (!f.verified && !f.held) ? null : comes(f);
    $("#next").hidden = !next;
    if (next) { $("#next-title").textContent = next.title; $("#next-text").textContent = next.text; }
    core.news("account", moving(f));
    core.news("due", f.leaving || f.arriving || f.held ? null : arrived(f));
    core.news("step", f.leaving || f.arriving || f.held ? null : stepNews(f));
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
  D.wantDays((seen) => [...M.birthdayDays(seen, Date.now()), ...M.missedDays(seen, Date.now())]);

  /** Reads the ledger and writes down what changed; `as` names what this device just did. */
  async function sync(as = null) {
    const seen = await D.money();
    keepBook(M.settle(theBook(), seen, Date.now(), as));
    return seen;
  }

  /** Money is the open screen: only then the key may ask for a finger or a face by itself. */
  const onHome = () => core.shows("home") === "on";
  let again = false; // asked for while a look was still running
  async function refreshHome() {
    if (busy) { again = true; return; }
    busy = true;
    try {
      await sync();
      note = "";
      paintHome();
      if (onHome()) await birthdays(false);
    } catch (e) {
      note = ui.plain(e) ? t("No connection – this is what {app} saw last.") : "";
    } finally {
      busy = false;
      paintHome();
      // What that look read may be older than what the last one asked for.
      if (again) { again = false; refreshHome(); }
    }
  }
  // The core made this device's key after a new account (first minute).
  bus.on("core.key.ready", () => { if (mine()) refreshHome(); });

  /**
   * Claims the birthdays that fell due – by itself when the app comes to the
   * screen. The device's key signs: a phone asks for fingerprint or face. If
   * that is not given (or the browser wants a tap first), the home screen
   * offers it.
   */
  async function birthdays(byTap) {
    const at = Date.now() - CLOCK_SLACK;
    // The first claim after the new-member hold releases the welcome gift
    // and makes the person a member, even if nothing is due (ADR 0044).
    const release = M.releases(view(), at);
    const due = M.claimableCents(view(), at);
    if (due <= 0 && !release) { waiting = false; return; }
    if (!byTap && (waiting || Date.now() < quietUntil)) return;
    try {
      const before = theBook().cents ?? 0, old = view();
      const years = M.yearsOn(old, at);
      const after = await D.claimDue(years ? t("Receive {units} for the years of your life")
        : release ? t("Receive your welcome gift") : t("Receive your birthday {units}"));
      waiting = false;
      if (!after) { quietUntil = Date.now() + 3600000; return; }
      const came = M.yearsArrived(old, after, Date.now());
      keepBook(M.settleClaim(theBook(), after, Date.now(), came, release ? "welcome" : "birthday"));
      if (came.length && after.cents > before) {
        yearAt = 0;
        // Only from the screen where it was asked for: nobody is taken away from something else.
        if (byTap || onHome()) return go("year");
      }
      const got = `+${money(after.cents - before)} ${W.units}`;
      toast(years ? t("For the years of your life: {got}", { got }) : release ? t("Your welcome gift has arrived! {got}", { got }) : t("Happy birthday! {got}", { got }));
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
    if (r.collected > 0) toast(t("Happy birthday! {got}", { got: `+${money(r.collected)} ${W.units}` }));
  }
  document.addEventListener("visibilitychange", () => {
    if (document.visibilityState === "visible" && onHome() && mine()) {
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
      if (got) $("#receive-state").textContent = t("✓ {amount} {units} received", { amount: money(got) });
    } catch { /* left the screen, or no connection: the home screen reads again */ }
  }

  // ------------------------------------------------------------ prices (rule 2)
  let table = null; // chain/prices.json, read when first needed
  async function levels() {
    try {
      table ??= await P.levels();
    } catch { /* not there now: no recommendation */ }
    return table;
  }
  /** Where the person lives: as said, else as the phone's language tells ("" = unknown). */
  const country = () => store.get("country") || P.guessCountry(table, navigator.languages ?? [navigator.language]);
  bus.on("wallet.country", country);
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
    if (l) el.textContent = t("1 {unit} ≈ {price} today where you live", { price: P.money(P.toLocal(l, 100), l.currency, W.locale) });
  }
  async function fillCountries() {
    if (!(await levels())) return;
    const names = new Intl.DisplayNames([W.lang], { type: "region" });
    const list = Object.keys(table.countries).map((cc) => [cc, names.of(cc)]).sort((a, b) => a[1].localeCompare(b[1], W.lang));
    for (const select of document.querySelectorAll(".price-country")) {
      if (!select.options.length) {
        select.replaceChildren(new Option(t("Choose a country"), ""), ...list.map(([cc, name]) => new Option(name, cc)));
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
    $("#price-local-label").textContent = currency ? t("Your price in {currency}", { currency }) : t("Your price");
    recommended = l && price ? P.toCapita(l, price) : 0;
    // The largest amount a code can ask for.
    if (recommended > 999999999) recommended = 0;
    $("#price-use").hidden = !recommended;
    $("#price-use").textContent = t("Ask for {amount} {units}", { amount: money(recommended) });
    $("#price-hint").textContent = !where || !price ? ""
      : recommended ? t("Recommended: {amount} {units}", { amount: money(recommended) })
        : t("No recommendation right now.");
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
    $("#receive-amount").value = money(recommended).replace(/ /g, "");
    drawQr();
  });
  /** The grey figure for the buyer: about this much in their own money. */
  async function paintLocal(cents) {
    const l = cents > 0 ? await here() : null;
    if (cents !== (L.parseAmount(entry || "0") ?? 0)) return;
    $("#amount-local").textContent = l ? t("≈ {price} where you live", { price: P.money(P.toLocal(l, cents), l.currency, W.locale) }) : "";
  }

  // ------------------------------------------------------------ send
  let sendTo = null; // { name, account } – the demo's people have no account
  let asked = null; // cents a scanned code asks for
  let entry = "";
  function pickPerson(p) { sendTo = p; asked = null; go("amount"); }
  // Kudos (features/kudos): a followed kudos button names whom to give to;
  // the payment is a plain one, the history says "Kudos to …" (rule 38: never a sale).
  bus.on("wallet.give", ({ name, account: to, kind, cents }) => {
    if (!mine()) return;
    pickPerson({ name: L.cleanName(name) || t("Someone"), account: to, kind: kind === "kudos" ? "kudos" : "out" });
    if (Number.isInteger(cents) && cents > 0) asked = cents; // what the giver would like; it can be changed
  });
  // Paying: the code on the other person's Receive screen (ADR 0027).
  $("#scan").addEventListener("click", () => {
    if (!real()) return toast(t("Here the camera opens. Demo: choose a person below."));
    core.scan(t("Scan their code"), t("The code on their Receive screen."), (code) => {
      if (code.what === "order") return bus.emit("wallet.order", { text: code.text }).then((heard) => { if (!heard.length) toast(t("Orders of shops do not open here.")); });
      if (code.what !== "pay") {
        toast(code.what === "demo" ? t("That code comes from the demo. It is not on this network.") : t("That is not a payment code. Ask for the code on their Receive screen."));
        return go("send", true);
      }
      if (code.account === D.current().account) { toast(t("That is your own code.")); return go("send", true); }
      sendTo = { name: L.cleanName(code.name) || t("Someone"), account: code.account };
      asked = code.cents;
      go("amount", true);
    }, "send");
  });
  $("#keys").addEventListener("click", (e) => {
    const b = e.target.closest("button");
    if (!b) return;
    const k = b.dataset.key ?? b.textContent;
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
    const cents = L.parseAmount(entry || "0") ?? 0;
    const can = face().spendable;
    paintLocal(cents);
    const ok = cents > 0 && cents <= can;
    $("#send-go").disabled = !ok;
    $("#amount-show").textContent = (entry || "0").replace(".", W.decimal);
    $("#send-go").textContent = cents > 0 ? t("Send {amount} {units}", { amount: money(cents) }) : t("Send");
    $("#amount-hint").textContent = face().lapsed ? LAPSED : cents > can
      ? t("You have {amount} to send.", { amount: money(can) })
      : t("Available: {amount}", { amount: money(can) });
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
      const amount = money(cents);
      $("#send-go").disabled = true;
      $("#send-go").textContent = t("Sending …");
      try {
        if (!(await D.canReceive(to.account))) throw new Error(t("{name} has no {app} account on this network.", { name: to.name }));
        await sync();
        const after = await D.pay(to.account, cents, t("Send {amount} {units} to {name}", { amount, name: to.name }));
        keepBook(M.remember(M.settle(theBook(), after, Date.now(), { kind: to.kind ?? "out", who: to.name }), to.name, to.account));
      } catch (e) {
        showEntry();
        const why = ui.plain(e);
        if (why) $("#amount-hint").textContent = why;
        return;
      }
    }
    $("#sent-text").textContent = to.kind === "kudos"
      ? t("{amount} {units} as kudos to {name}", { amount: money(cents), name: to.name })
      : t("{amount} {units} to {name}", { amount: money(cents), name: to.name });
    sendTo = null;
    go("sent", true);
  });

  // ------------------------------------------------------------ demo
  $("#demo-pay").addEventListener("click", () => {
    if (real() || !mine()) return;
    const who = DEMO_PEOPLE[state.history.length % DEMO_PEOPLE.length];
    state = L.receive(state, who, 200, now());
    save();
    toast(t("{name} sent you {amount} {units}", { name: who, amount: money(200) }));
  });
  $("#demo-week").addEventListener("click", () => {
    if (real()) return;
    store.set("offset", String(Number(store.get("offset") || 0) + 7 * 86400000));
    go("home");
  });
  $("#demo-reset").addEventListener("click", () => {
    account.reset(); // what it kept goes with it (core.account.gone)
    go("welcome", true);
  });

  return { render, steps: { id: () => !!mine() && face().verified } };
}
