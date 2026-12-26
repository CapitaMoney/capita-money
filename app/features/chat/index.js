// SPDX-License-Identifier: AGPL-3.0-only
// The chat (tasks 2.12, 2.72; ADR 0032, 0039, 0070, 0110): people meet by
// code, write to each other and open rooms. Who is verified carries a tick;
// everybody else is shown with a name they chose. The work is done by the Rust
// module (phone.js); here are only screens, plain ones: the interface
// concept (task 2.1) replaces them without touching the rest.
//
// No keys, ids or addresses on any screen (rule 16).
import { textPeers } from "./texts.js";
import { calls } from "./call.js";
import { KIND_NAMES, RULES } from "./rules.js";
import { chatPhone } from "./phone.js";

/** How often the module is asked whether a month's ratings are due (ADR 0173). */
const DUE_EVERY = 60_000;

export const manifest = Object.freeze({
  id: "chat",
  title: "Chat",
  room: "talk",
  screens: [{ id: "chats", front: true, account: "any" }, "chat", "chatcode", "chatroom", "roomnew", { id: "call", alone: true }],
  entries: [],
  parts: [],
  rules: ["chat", "ratings"],
  uses: [
    "go", "toast", "scan", "store", "bus", "shows", "words", "ui", "news", "device.ready", "device.current", "device.read",
    "device.keyRaw", "device.prove", "device.nameCard", "device.serviceInfo", "task.running", "account.name", "device.onForget", "device.on", "content.offerPeers",
  ],
  events: { on: ["core.look", "chat.ratings-due", "chat.ratings-handed"], emit: ["report.about", "report.hidden"] },
  styles: ["chat.css"],
});

export const html = `
  <!-- the room Talk -->
  <section class="screen" data-screen="chats">
    <h2>Chat</h2>
    <p class="sub" id="chats-state"></p>
    <div class="card" id="chats-start" hidden>
      <p class="title">Verified people carry a tick</p>
      <p id="chats-name"></p>
      <input class="field small" id="chats-own" maxlength="40" aria-label="The name others see" placeholder="The name others see" autocapitalize="words">
      <p class="fine">Your messages stay on your phones. Nobody in between can read them.</p>
      <button class="btn primary" id="chats-go">Start chatting</button>
    </div>
    <ul class="list" id="chats-asking"></ul>
    <ul class="list pick" id="chats-list"></ul>
    <div class="grow"></div>
    <button class="btn" data-go="chatcode" id="chats-add" data-lock="chat" hidden>Meet somebody</button>
    <button class="btn" data-go="roomnew" id="chats-room" data-lock="room" hidden>Open a room</button>
    <ul class="list pick" data-rows="talk" hidden></ul>
  </section>

  <section class="screen center" data-screen="chatcode">
    <button class="back" data-back aria-label="Back">‹</button>
    <h2>Meet somebody</h2>
    <p>One of you scans the other's code. They get your question and say yes or no. The code of a room is scanned here too.</p>
    <div class="qr" id="chatcode-qr" role="img" aria-label="Your chat code"></div>
    <p class="sub" id="chatcode-state"></p>
    <button class="btn primary" id="chatcode-scan">Scan their code</button>
    <label class="chat-choice"><input type="checkbox" id="chatcode-only"> Only verified people may ask me</label>
    <div id="chatcode-direct" hidden>
      <label class="chat-choice"><input type="checkbox" id="chatcode-direct-on" aria-describedby="chatcode-direct-fine"> Direct connections</label>
      <p class="fine" id="chatcode-direct-fine">Messages then go straight from phone to phone where that is possible, if the other person has this on as well. The people you chat with learn your internet addresses, and so do the computers that keep letters for you and for those you write to or ask. A VPN may not hide them.</p>
    </div>
    <form id="chatcode-rename" autocomplete="off" hidden>
      <p class="fine">The name others see. You chose it yourself, and they see that.</p>
      <input class="field small" id="chatcode-own" maxlength="40" aria-label="The name others see" autocapitalize="words">
      <button class="btn small" type="submit">Change the name</button>
    </form>
  </section>

  <section class="screen" data-screen="roomnew">
    <button class="back" data-back aria-label="Back">‹</button>
    <h2>Open a room</h2>
    <p>A room is a chat for several people. You let them in one by one, and only you can take somebody out.</p>
    <form id="room-form" autocomplete="off">
      <input class="field small" id="room-title" maxlength="40" aria-label="The name of the room" placeholder="The name of the room" required>
      <p class="label">Who may come in?</p>
      <label class="chat-choice"><input type="radio" name="room-kind" value="all" checked> Everybody</label>
      <label class="chat-choice" id="room-verified"><input type="radio" name="room-kind" value="verified"> Verified people only</label>
      <label class="chat-choice" id="room-unverified"><input type="radio" name="room-kind" value="unverified"> Only people who are not verified</label>
      <p class="fine">Minors come only into rooms for verified people.</p>
      <button class="btn primary" type="submit">Open the room</button>
    </form>
  </section>

  <section class="screen" data-screen="chatroom">
    <button class="back" data-back aria-label="Back">‹</button>
    <h2 id="room-name"></h2>
    <p class="sub" id="room-state"></p>
    <details class="dots" id="room-menu" hidden><summary aria-label="More">…</summary><div><button class="btn small" id="room-report" data-lock="report">Report this room</button></div></details>
    <ul class="list" id="room-asking"></ul>
    <ul class="list" id="room-guests"></ul>
    <div id="room-code" hidden>
      <p>Who scans this code asks to come in. The person who opened the room says yes or no.</p>
      <div class="qr" id="room-qr" role="img" aria-label="The code of this room"></div>
    </div>
    <div class="grow"></div>
    <button class="link" id="room-leave">Leave this room</button>
  </section>

  <section class="screen" data-screen="chat">
    <button class="back" data-back aria-label="Back">‹</button>
    <h2 id="chat-who"></h2>
    <p class="sub" id="chat-state"></p>
    <details class="dots" id="chat-menu" hidden><summary aria-label="More">…</summary><div><button class="btn small" id="chat-report" data-lock="report">Report</button></div></details>
    <button class="btn small" id="chat-call" hidden>Video call</button>
    <button class="btn small" id="chat-room" data-go="chatroom" hidden>Who is here</button>
    <p class="fine" id="chat-tell" hidden>Picture and sound go straight from phone to phone. Nobody in between can see or hear you. The other phone learns your internet addresses; a VPN may not hide them.</p>
    <ul class="chat-lines" id="chat-lines" aria-live="polite"></ul>
    <div class="grow"></div>
    <form id="chat-form" autocomplete="off">
      <p class="fine" id="chat-reply" hidden></p>
      <textarea class="field" id="chat-text" rows="2" maxlength="4000" aria-label="Your message" placeholder="Your message"></textarea>
      <button class="btn primary" type="submit" id="chat-send">Send</button>
    </form>
    <button class="link" id="chat-end">End this chat</button>
  </section>

  <section class="screen center" data-screen="call">
    <h2 id="call-who"></h2>
    <p class="sub" id="call-state" role="status"></p>
    <div class="call-view" id="call-view" hidden>
      <video id="call-theirs" autoplay playsinline></video>
      <video id="call-mine" autoplay playsinline muted></video>
    </div>
    <p class="fine" id="call-fine">Picture and sound go straight from phone to phone. Nobody in between can see or hear you. The other phone learns your internet addresses; a VPN may not hide them.</p>
    <div class="grow"></div>
    <div class="row" id="call-switches" hidden>
      <button class="btn" id="call-audio" aria-pressed="false">Mute</button>
      <button class="btn" id="call-video" aria-pressed="false">Camera off</button>
    </div>
    <button class="btn primary" id="call-take" hidden>Take the call</button>
    <button class="btn" id="call-end">End the call</button>
  </section>`;

export function install(core) {
  const { go, toast, scan, task, store, bus, ui, words: W, account, device: D, content, news } = core;
  const { button, para } = ui;
  const t = W.t;
  const $ = (sel) => document.querySelector(sel);
  const phone = chatPhone({ D, store, heard, talking: () => !!video.current() });

  // ------------------------------------------------------------ words
  const WORDS = {
    "no-module": () => t("This version of {app} has no chat."),
    "no-browser": () => t("This browser cannot keep chats. Use the app or a newer browser."),
    "no-place": () => t("This test network has no chat yet."),
    elsewhere: () => t("Your chats are open in another window."),
    "sign-in": () => t("Confirm once that it is you, then you can write."),
    "me-not-verified": () => t("This is only for verified people. Verify first."),
    "me-verified": () => t("This room is only for people who are not verified."),
    "me-minor": () => t("You can come only into rooms for verified people."),
    "me-inactive": () => t("Your account is locked at the moment."),
    "me-second": () => t("Chats belong to your first account."),
    "me-banned": () => t("You cannot write at the moment."),
    "them-not-verified": () => t("They are not verified."),
    "them-verified": () => t("This room is only for people who are not verified."),
    "them-minor": () => t("You cannot write with this person."),
    "them-inactive": () => t("Their account is locked at the moment."),
    "them-second": () => t("Chats belong to their first account."),
    "them-banned": () => t("They cannot write at the moment."),
    later: () => t("Not possible right now. Try again in a moment."),
    offline: () => t("No connection. Try again in a moment."),
    "not-found": () => t("Their phone was not found. Ask them to open {app}, then scan again."),
    myself: () => t("That is your own code."),
    known: () => t("You know each other already."),
    unknown: () => t("This chat is gone."),
    "too-old": () => t("The question is too old. Ask them to scan your code again."),
    text: () => t("The message is empty or too long."),
    full: () => t("This room is full."),
    stranger: () => t("Somebody is here who may not be here any more. Only the person who opened the room can take them out. Try again later."),
    over: () => t("This room is closed."),
    "not-kept": () => t("This phone could not keep it. Is there space left?"),
    "not-a-code": () => t("That is not a chat code."),
  };
  /** Words for what went wrong; null when nothing needs saying. */
  const why = (e) => (Object.hasOwn(WORDS, e?.code ?? "") ? WORDS[e.code]() : e?.code === "other" ? t("Something went wrong.") : ui.plain(e));
  const say = (e) => { const w = why(e); if (w) toast(w); };
  // A name may come from a code somebody made: no signs that turn the writing round.
  const nameOf = (p) => (p.name ?? "").replace(/[\p{Cc}\u061c\u200e\u200f\u202a-\u202e\u2066-\u2069]/gu, "") || t("Somebody without a name");
  /** The name with what it is worth: the tick, or in words that they chose it. */
  const worth = (p) => (p.verified ? (p.name && !p.named ? t("self-chosen name") : "") : p.named ? t("not verified at the moment") : p.name ? t("not verified, self-chosen name") : t("Not verified"));
  /** The same in full, where one says yes or no. */
  const standing = (p) => (p.verified ? [t("Verified"), worth(p)].filter(Boolean).join(", ") : t("Not verified. They chose this name themselves."));
  function named(p, into = document.createElement("span")) {
    into.textContent = nameOf(p);
    if (p.verified) {
      const tick = Object.assign(document.createElement("span"), { className: "chat-tick", textContent: "✓" });
      tick.setAttribute("role", "img");
      tick.setAttribute("aria-label", t("verified"));
      into.append(tick);
    }
    return into;
  }
  D.onForget(() => phone.leave());
  // Texts come over the same network when no web space answers (ADR 0055).
  content.offerPeers((rules) => textPeers({ place: phone.place, rules }));

  // ------------------------------------------------------------ what was reported (features/report)
  // Hidden on this phone at once; without that feature nobody answers, and no
  // „…" offers a report.
  let gone = new Set(), canReport = false;
  const personGone = (p) => gone.has(`person:${p?.phone ?? p?.chat}`) || gone.has(`person:${p?.account}`);
  const roomGone = (r) => gone.has(`room:${r.chat}`);
  const chatGone = (chat) => gone.has(`room:${chat}`) || personGone(people.find((p) => p.chat === chat) ?? { chat });
  const messageGone = (m) => gone.has(`message:${m.id}`) || (!m.mine && !!m.from && personGone(m.from));
  const report = (subject) => bus.emit("report.about", subject).catch(() => {});
  /** A „…" of the screen itself: what a report from it says, or none. */
  function screenMenu(id, subject) {
    const box = $(`#${id}-menu`);
    box.hidden = !canReport || !subject;
    $(`#${id}-report`).onclick = subject && (() => { box.open = false; report(subject()); });
  }
  /** A „…" beside a line: [[words, what it does, pressed]]; a tap in it is not a tap on the line. */
  function dots(items) {
    const box = Object.assign(document.createElement("details"), { className: "dots" });
    const sum = Object.assign(document.createElement("summary"), { textContent: "…" });
    sum.setAttribute("aria-label", t("More"));
    const inside = document.createElement("div");
    inside.append(...items.map(([label, run, pressed, lock]) => {
      const b = button(label, false, () => { box.open = false; run(); });
      b.classList.add("small");
      if (pressed !== undefined) b.setAttribute("aria-pressed", String(pressed));
      if (lock) ui.lock(b, lock);
      return b;
    }));
    box.append(sum, inside);
    box.addEventListener("click", (e) => e.stopPropagation());
    return box;
  }

  // ------------------------------------------------------------ ratings (ADR 0173), off with `ratings.on`
  let askedDue = 0;
  async function ratingsDue() {
    if (!RULES.ratings.on || Date.now() - askedDue < DUE_EVERY || !document.querySelector('.screen[data-screen="ratings"]')) return;
    askedDue = Date.now();
    const due = await phone.ratingsDue().catch(() => null);
    news("ratings", due && {
      kind: "step", tag: String(due.month), title: t("Your ratings of this month"),
      text: t("Only numbers go out, without your name."), do: [{ label: t("Look at it"), go: "ratings" }],
    });
  }
  bus.on("chat.ratings-due", async () => {
    if (!RULES.ratings.on) return null; // nothing to load for
    await phone.open();
    return phone.ratingsDue();
  });
  bus.on("chat.ratings-handed", async (month) => {
    await phone.ratingsHandedIn(month);
    news("ratings", null);
  });

  // ------------------------------------------------------------ what the module says
  const screen = () => document.querySelector(".screen.on")?.dataset.screen;
  let people = [], rooms = [], me = {}, open = null, reply = null;
  /** Whom the phone knows, its rooms and itself, as they are now. */
  async function look() {
    let reported;
    [people, rooms, me, reported] = await Promise.all([phone.people(), phone.rooms(), phone.me(), bus.emit("report.hidden").catch(() => [])]);
    canReport = !!reported[0];
    gone = reported[0] ?? new Set();
  }
  /** What was typed and not sent, per chat: it never goes to somebody else. */
  const drafts = new Map();
  function turnTo(chat) {
    if (chat === open) return;
    drafts.set(open, $("#chat-text").value);
    open = chat;
    reply = null;
    $("#chat-text").value = drafts.get(chat) ?? "";
    $("#chat-tell").hidden = true;
    $("#chat-menu").open = $("#room-menu").open = false;
  }
  /** Which lines of a list have their „…" open, by `data-key`: a round paints the list again. */
  const opened = (list) => new Set([...list.querySelectorAll("li")].filter((li) => li.querySelector(".dots[open]")).map((li) => li.dataset.key));
  /** Called after every step that changed something, and every round. */
  async function heard(said) {
    if (!phone.isOpen()) return;
    await look();
    for (const n of said) if (n.call && !chatGone(n.chat)) video.heard(n);
    const now = screen();
    // A call counts as unread only when it was missed.
    const fresh = said.filter((n) => n.message && !n.message.mine && !n.message.call).map((n) => n.message)
      .filter((m) => !chatGone(m.chat) && !messageGone(m));
    for (const chat of new Set(fresh.map((m) => m.chat))) {
      if (now === "chat" && open === chat) continue;
      unread(chat, (unread(chat) ?? 0) + fresh.filter((m) => m.chat === chat).length);
      const who = people.find((p) => p.chat === chat), room = rooms.find((r) => r.chat === chat);
      if (core.shows("chats")) continue;
      if (who) toast(t("Message from {name}", { name: nameOf(who) }));
      if (room) toast(t("Message in {name}", { name: room.title }));
    }
    if (said.some((n) => n.gone)) for (const n of said) if (n.gone) unread(n.gone, 0);
    await ratingsDue();
    if (core.shows("chats")) await list();
    if (now === "chatcode") await code();
    if (now === "chat") await lines();
    if (now === "chatroom") await about();
  }
  /** How many messages of a chat were not looked at. */
  function unread(chat, set) {
    let all = {};
    try { all = JSON.parse(store.get("unread") ?? "{}"); } catch { /* starts afresh */ }
    if (set === undefined) return all[chat] ?? 0;
    if (set) all[chat] = set; else delete all[chat];
    store.set("unread", JSON.stringify(all));
    return set;
  }

  // Signed in before: the chat goes on the network with the app, so that
  // letters come. Who never chatted loads nothing.
  let started = false;
  function follow() {
    if (started || store.get("on") !== "1" || !D.ready()) return;
    started = true;
    phone.start().catch(() => { started = false; });
  }
  bus.on("core.look", follow);

  // ------------------------------------------------------------ the list
  async function chats() {
    $("#chats-state").textContent = "";
    if (!D.ready()) {
      $("#chats-start").hidden = $("#chats-add").hidden = $("#chats-room").hidden = true;
      $("#chats-state").textContent = t("The chat needs the test network and an open account.");
      return;
    }
    if (!phone.isOpen()) $("#chats-state").textContent = t("One moment …");
    try {
      await phone.open();
      await look();
      await list();
      if (video.current()?.state === "ringing") return go("call");
      if (store.get("on") === "1") { started = true; await phone.start(); await list(); }
    } catch (e) { $("#chats-state").textContent = why(e) ?? ""; }
  }
  const KIND = {
    all: () => t("Room for everybody"),
    verified: () => t("Room for verified people only"),
    unverified: () => t("Room for people who are not verified"),
  };
  const STANDS = { open: () => "", asked: () => t("Asked. Waiting for their yes."), over: () => t("closed") };
  async function list() {
    me = await phone.me();
    // What was reported since the last look is gone from it.
    const reported = (await bus.emit("report.hidden").catch(() => []))[0];
    canReport = !!reported;
    gone = reported ?? new Set();
    const signed = !!me.account && me.untilDay >= me.today;
    // Its last days: the confirmation is asked for again before it ends.
    $("#chats-start").hidden = signed && me.untilDay - me.today > 3;
    const checked = !!(D.nameCard() || me.name);
    $("#chats-name").textContent = checked
      ? t("They see your first name and family name, as on your document.")
      : t("Choose the name others see. It says that you chose it yourself. Once you are verified, your checked name takes its place.");
    const own = $("#chats-own");
    own.hidden = checked;
    if (!own.value && document.activeElement !== own) own.value = me.chosen ?? account.name() ?? "";
    $("#chats-add").hidden = $("#chats-room").hidden = !signed;
    $("#chats-state").textContent = !signed ? "" : phone.isOnline() ? (people.length || rooms.length ? "" : t("Nobody here yet.")) : t("Not connected. Messages wait.");
    $("#chats-asking").replaceChildren(...people.filter((p) => (p.stands === "asking" || p.again) && !chatGone(p.chat)).map((p) => {
      const li = document.createElement("li");
      const row = document.createElement("div");
      row.className = "row";
      row.append(
        button(t("Yes"), true, () => answer(p, phone.accept)),
        button(t("No"), false, () => answer(p, phone.decline)),
      );
      for (const b of row.children) b.classList.add("small");
      li.append(para(p.again ? t("{name} has a new phone and asks to go on.", { name: nameOf(p) }) : t("{name} wants to chat with you.", { name: nameOf(p) })), para(standing(p), "fine"), row);
      return li;
    }));
    const unreadWords = (n) => (n === 1 ? t("1 new message") : n ? t("{n} new messages", { n }) : "");
    $("#chats-list").replaceChildren(...people.filter((p) => p.stands !== "asking" && !chatGone(p.chat)).map((p) => {
      const left = named(p);
      const more = document.createElement("span");
      more.className = "when";
      more.textContent = [worth(p), p.stands === "asked" ? t("Asked. Waiting for their yes.") : unreadWords(unread(p.chat))].filter(Boolean).join(" · ");
      left.append(more);
      return ui.row(() => { turnTo(p.chat); go("chat"); }, left);
    }), ...rooms.filter((r) => !roomGone(r)).map((r) => {
      const left = Object.assign(document.createElement("span"), { textContent: r.title });
      const asks = r.asking.length;
      left.append(Object.assign(document.createElement("span"), { className: "when", textContent: [
        KIND[r.kind](), STANDS[r.stands](), asks === 1 ? t("1 person asks to come in") : asks ? t("{n} people ask to come in", { n: asks }) : "", unreadWords(unread(r.chat)),
      ].filter(Boolean).join(" · ") }));
      return ui.row(() => { turnTo(r.chat); go("chat"); }, left);
    }));
  }
  async function answer(p, how) {
    try { await how(p.chat); } catch (e) { say(e); }
    await look();
    list();
  }
  $("#chats-go").addEventListener("click", async () => {
    const b = $("#chats-go");
    b.disabled = true;
    try {
      await phone.signIn($("#chats-own").hidden ? null : $("#chats-own").value.trim());
      store.set("on", "1");
      started = true;
      await phone.start();
    } catch (e) { if (e?.code === "text") toast(NAME()); else say(e); }
    b.disabled = false;
    if (phone.isOpen()) await list();
  });

  // ------------------------------------------------------------ meeting somebody
  const NAME = () => t("Please enter a name of up to 40 letters.");
  let drawn = null;
  async function code() {
    if (!phone.isOpen()) return go("chats", true);
    me = await phone.me();
    $("#chatcode-only").checked = me.onlyVerified;
    $("#chatcode-direct").hidden = !(await phone.canDirect());
    $("#chatcode-direct-on").checked = phone.wantsDirect();
    $("#chatcode-rename").hidden = !!me.name;
    if (document.activeElement !== $("#chatcode-own")) $("#chatcode-own").value = me.chosen ?? "";
    $("#chatcode-state").textContent = me.code ? "" : t("Not connected yet. Your code comes as soon as you are.");
    $("#chatcode-qr").hidden = !me.code;
    if (me.code && me.code !== drawn) { ui.drawQr($("#chatcode-qr"), me.code); drawn = me.code; }
  }
  $("#chatcode-only").addEventListener("change", async (e) => {
    try { await phone.onlyVerified(e.target.checked); } catch (err) { say(err); code(); }
  });
  $("#chatcode-direct-on").addEventListener("change", async (e) => {
    try { await phone.setDirect(e.target.checked); } catch (err) { say(err); }
    code();
  });
  $("#chatcode-rename").addEventListener("submit", async (e) => {
    e.preventDefault();
    try { await phone.rename($("#chatcode-own").value.trim()); toast(t("Name changed")); } catch (err) { if (err?.code === "text") toast(NAME()); else say(err); }
    code();
  });
  /** Asks the person, or the opener of the room, of a code. */
  async function ask({ what, text }) {
    go("chats", true);
    try {
      await phone.open();
      await (what === "room" ? phone.askRoom(text) : phone.ask(text));
      toast(t("Asked. They say yes or no."));
    } catch (e) { say(e); }
    if (phone.isOpen()) await look();
    if (phone.isOpen() && core.shows("chats")) list();
  }
  $("#chatcode-scan").addEventListener("click", () => scan(t("Scan their chat code"), t("On their phone: Chat → “Meet somebody”."), (c) => {
    if (c.what !== "chat" && c.what !== "room") { toast(t("That is not a chat code.")); return go("chatcode", true); }
    ask(c);
  }, "chatcode"));

  // ------------------------------------------------------------ rooms
  async function newRoom() {
    if (!phone.isOpen()) return go("chats", true);
    me = await phone.me();
    // A room is opened by somebody who may be in it.
    $("#room-verified").hidden = !me.verified;
    $("#room-unverified").hidden = me.verified;
    $("#room-form input[value=all]").checked = true;
  }
  $("#room-form").addEventListener("submit", async (e) => {
    e.preventDefault();
    const title = $("#room-title").value.trim();
    try {
      const id = await phone.openRoom($("#room-form input[name=room-kind]:checked").value, title);
      $("#room-title").value = "";
      await look();
      turnTo(id);
      go("chatroom", true);
    } catch (err) { if (err?.code === "text") toast(NAME()); else say(err); }
  });
  const here = () => rooms.find((r) => r.chat === open);
  let shownCode = null;
  /** Who is in the room, who asks, its code. */
  async function about() {
    if (!phone.isOpen()) return go("chats", true);
    await look();
    const r = here();
    if (!r || roomGone(r)) return go("chats", true);
    $("#room-name").textContent = r.title;
    screenMenu("room", r.mine ? null : () => ({ kind: "room", room: r.chat, title: r.title, then: "chats" }));
    $("#room-state").textContent = [KIND[r.kind](), STANDS[r.stands]()].filter(Boolean).join(" · ");
    const line = (p, ...buttons) => {
      const li = document.createElement("li"), left = named(p);
      left.append(Object.assign(document.createElement("span"), { className: "when", textContent: worth(p) }));
      li.append(left, ...buttons);
      return li;
    };
    const small = (b) => { b.classList.add("small"); return b; };
    const then = (how, p) => async () => {
      try { await how(r.chat, p.phone); } catch (e) { say(e); }
      await look();
      about();
    };
    $("#room-asking").replaceChildren(...r.asking.map((p) => {
      const li = document.createElement("li"), row = document.createElement("div");
      row.className = "row";
      row.append(small(button(t("Yes"), true, then(phone.letIn, p))), small(button(t("No"), false, then(phone.shutOut, p))));
      li.append(para(t("{name} asks to come in.", { name: nameOf(p) })), para(standing(p), "fine"), row);
      return li;
    }));
    const self = { name: me.name ?? me.chosen, named: !!me.name, verified: me.verified };
    const mine = line(self);
    mine.append(Object.assign(document.createElement("span"), { className: "tag", textContent: t("That is you") }));
    // Two taps, no window in between.
    const out = (p) => {
      const b = small(button(t("Take out"), false, () => {
        if (!b.dataset.sure) { b.dataset.sure = "1"; b.textContent = t("Tap again"); return; }
        then(phone.shutOut, p)();
      }));
      return b;
    };
    const openGuests = opened($("#room-guests"));
    $("#room-guests").replaceChildren(...(r.stands === "open" ? [mine] : []), ...r.guests.map((p) => {
      const li = line(p, ...(r.mine ? [out(p)] : []));
      // Whoever opened the room still sees them here, to take them out.
      if (personGone(p)) li.firstChild.append(Object.assign(document.createElement("span"), { className: "when", textContent: t("You reported this person.") }));
      else if (canReport) {
        li.dataset.key = p.phone;
        const d = dots([[t("Report"), () => report({ kind: "person", account: p.account, phone: p.phone, title: nameOf(p), then: "chatroom" }), undefined, "report"]]);
        d.open = openGuests.has(p.phone);
        li.append(d);
      }
      return li;
    }));
    $("#room-code").hidden = !r.code;
    if (r.code && r.code !== shownCode) { ui.drawQr($("#room-qr"), r.code); shownCode = r.code; }
    $("#room-leave").textContent = r.stands === "open" ? (r.mine ? t("Close this room for everybody") : t("Leave this room")) : t("Remove this room");
    delete $("#room-leave").dataset.sure;
  }
  $("#room-leave").addEventListener("click", async () => {
    const b = $("#room-leave");
    if (!b.dataset.sure) { b.dataset.sure = "1"; b.textContent = t("Tap again: the messages on this phone go too."); return; }
    try { await phone.leaveRoom(open); } catch (e) { say(e); }
    await look();
    go("chats", true);
  });

  // ------------------------------------------------------------ one chat
  const STATUS = {
    waiting: () => t("waits for a connection"),
    quota: () => t("waits for tomorrow: enough written today"),
    left: () => t("sent"),
    delivered: () => t("arrived"),
    refused: () => t("not taken"),
    received: () => "",
    unreadable: () => "",
  };
  const time = (secs) => new Date(secs * 1000).toLocaleString(W.locale, { day: "numeric", month: "short", hour: "2-digit", minute: "2-digit" });
  async function lines() {
    if (!phone.isOpen()) return go("chats", true);
    await look();
    const p = people.find((x) => x.chat === open), room = here();
    if (!(p ?? room) || chatGone(open)) return go("chats", true);
    unread(open, 0);
    const canWrite = (p ?? room).stands === "open";
    $("#chat-room").hidden = !room;
    $("#chat-end").hidden = !!room;
    if (room) {
      $("#chat-who").textContent = room.title;
      $("#chat-state").textContent = [KIND[room.kind](), room.stands === "asked" ? t("Asked. You can write once they said yes.") : STANDS[room.stands]()].filter(Boolean).join(" · ");
    } else {
      named(p, $("#chat-who"));
      $("#chat-state").textContent = !canWrite ? t("Asked. You can write once they said yes.") : [p.verified ? t("Verified") : "", worth(p)].filter(Boolean).join(", ");
    }
    $("#chat-text").disabled = $("#chat-send").disabled = !canWrite;
    // Calls are for two verified people (ADR 0110).
    $("#chat-call").hidden = !canWrite || !p?.verified || !me.verified || !globalThis.RTCPeerConnection || !navigator.mediaDevices;
    $("#chat-end").textContent = canWrite ? t("End this chat") : t("Take the question back");
    delete $("#chat-end").dataset.sure;
    screenMenu("chat", room
      ? (room.mine ? null : () => ({ kind: "room", room: room.chat, title: room.title, then: "chats" }))
      : () => ({ kind: "person", account: p.account, phone: p.chat, title: nameOf(p), then: "chats" }));
    const all = (await phone.messages(open)).filter((m) => !messageGone(m));
    const rated = RULES.ratings.on ? await phone.rated() : {};
    /** What the „…" of somebody else's message offers. */
    const more = (m) => {
      const items = [];
      const phoneOf = m.from?.phone ?? open;
      const account = m.from ? room?.guests.find((g) => g.phone === phoneOf)?.account : p?.account;
      if (canReport) {
        items.push([t("Report"), () => report({
          kind: "message", phone: phoneOf, account, id: m.id, text: m.text,
          title: t("A message from {name}", { name: nameOf(m.from ?? p ?? {}) }), then: "chat",
        }), undefined, "report"]);
      }
      if (rated[m.id] !== undefined) {
        items.push(...RULES.ratings.kinds.map((_, k) => [t(KIND_NAMES[k]), async () => {
          try { await phone.rate(m.id, rated[m.id] === k ? null : k); } catch (e) { say(e); }
          lines();
        }, rated[m.id] === k]));
      }
      return items;
    };
    const known = new Map(all.map((m) => [m.id, m]));
    const box = $("#chat-lines");
    const last = box.lastElementChild?.dataset.n, openLines = opened(box);
    box.replaceChildren(...all.map((m) => {
      const li = document.createElement("li");
      li.className = m.mine ? "mine" : "";
      li.dataset.n = m.n;
      if (m.from) {
        const from = named(m.from);
        from.className = "chat-by";
        const said = worth(m.from);
        if (said) from.append(` · ${said}`);
        li.append(from);
      }
      const first = known.get(m.parent);
      if (first) li.append(Object.assign(document.createElement("span"), { className: "chat-quote", textContent: first.text.slice(0, 80) }));
      li.append(m.status === "unreadable" ? t("A message that could not be read.") : m.call ? t("Video call") : m.text);
      li.append(Object.assign(document.createElement("span"), { className: "when", textContent: [time(m.at), m.mine ? STATUS[m.status]?.() : ""].filter(Boolean).join(" · ") }));
      if (canWrite && m.text) {
        const answer = () => { reply = m; replying(); $("#chat-text").focus(); };
        li.addEventListener("click", answer);
        // The same for the keyboard and a screen reader: a button that shows once it is reached.
        const b = button(t("Answer this"), false, (e) => { e.stopPropagation(); answer(); });
        b.classList.add("small", "ears");
        li.append(b);
      }
      const items = !m.mine && !m.call && m.text && m.status !== "unreadable" ? more(m) : [];
      if (items.length) {
        li.dataset.key = m.id;
        const d = dots(items);
        d.open = openLines.has(m.id);
        li.append(d);
      }
      return li;
    }));
    if (box.lastElementChild && box.lastElementChild.dataset.n !== last) box.lastElementChild.scrollIntoView({ block: "nearest" });
    replying();
  }
  function replying() {
    $("#chat-reply").hidden = !reply;
    $("#chat-reply").textContent = reply ? t("Answer to: {text}", { text: reply.text.slice(0, 80) }) : "";
  }
  $("#chat-reply").addEventListener("click", () => { reply = null; replying(); });
  $("#chat-form").addEventListener("submit", async (e) => {
    e.preventDefault();
    const field = $("#chat-text"), text = field.value.trim();
    if (!text) return field.focus();
    const to = open, parent = reply?.id;
    field.value = "";
    reply = null;
    try { await phone.write(to, parent, text); } catch (err) {
      if (open === to && !field.value) field.value = text; // nothing typed is lost
      say(err);
    }
    if (screen() === "chat") lines();
  });
  // ------------------------------------------------------------ a video call
  const video = calls({
    send: phone.call,
    changed: callChanged,
    ringSecs: RULES.callRingSecs,
    quietSecs: RULES.callQuietSecs,
    // A check or the camera runs behind the screen (core, task).
    elsewhere: () => !!task.running(),
    stun: async () => (await phone.place())?.stun ?? [],
  });
  const ENDED = {
    over: () => t("The call has ended."),
    "no-answer": () => t("Nobody answered."),
    refused: () => t("They cannot take the call now."),
    "no-way": () => t("The two phones found no way to each other. In the same Wi-Fi it mostly works."),
    "no-camera": () => t("Without microphone and camera there is no call. Allow them for {app}."),
    "not-sent": () => t("Not possible right now. Try again in a moment."),
  };
  const STATES = {
    calling: () => t("Calling …"),
    ringing: () => t("calls you"),
    joining: () => t("Connecting …"),
    talking: () => "",
  };
  const callee = (chat) => { const p = people.find((x) => x.chat === chat); return p ? nameOf(p) : ""; };
  /** Screens a call may come in front of; on others a word at the bottom tells of it. */
  const CALM = ["home", "news", "you", "market", "polls", "chats", "chat", "chatcode", "chatroom", "roomnew"];
  function callChanged(c, why) {
    if (c.state === "ended") {
      if (!why) return; // the next one is there already
      if (!video.current()) for (const id of ["#call-theirs", "#call-mine"]) $(id).srcObject = null;
      if (why === "missed") {
        unread(c.chat, (unread(c.chat) ?? 0) + 1);
        toast(t("Missed video call from {name}", { name: callee(c.chat) }));
      } else toast(ENDED[why]());
      if (!video.current() && screen() === "call") { shown = false; turnTo(c.chat); go("chat", true); }
      if (core.shows("chats")) list();
      return;
    }
    if (screen() !== "call") {
      if (c.state === "ringing") {
        navigator.vibrate?.([400, 200, 400]);
        if (!CALM.includes(screen())) return toast(t("{name} calls you: open the chat", { name: callee(c.chat) }));
      }
      return go("call");
    }
    paintCall();
  }
  let shown = false, waking = 0;
  function paintCall() {
    const c = video.current();
    if (!c) return go("chats", true);
    shown = true;
    const p = people.find((x) => x.chat === c.chat);
    $("#call-who").textContent = callee(c.chat);
    $("#call-state").textContent = [STATES[c.state](), p ? worth(p) : ""].filter(Boolean).join(" · ");
    const b = $("#call-take");
    if (b.hidden && c.state === "ringing") {
      // A tap meant for the screen before is no yes.
      b.disabled = true;
      clearTimeout(waking);
      waking = setTimeout(() => { b.disabled = false; }, 800);
    }
    b.hidden = c.state !== "ringing";
    $("#call-end").textContent = c.state === "ringing" ? t("Not now") : t("End the call");
    $("#call-view").hidden = $("#call-switches").hidden = !c.mine;
    $("#call-video").hidden = !c.mine?.getVideoTracks().length;
    $("#call-fine").hidden = c.state === "talking";
    for (const [id, stream] of [["#call-theirs", c.theirs], ["#call-mine", c.mine]]) {
      if ($(id).srcObject !== (stream ?? null)) $(id).srcObject = stream ?? null;
    }
    for (const kind of ["audio", "video"]) $(`#call-${kind}`).setAttribute("aria-pressed", String(c.off[kind]));
  }
  // Whatever leads away from the screen ends the call: none runs unseen.
  window.addEventListener("hashchange", () => {
    if (location.hash === "#call" || !shown) return;
    shown = false;
    $("#call-take").hidden = true;
    video.end();
  });
  document.addEventListener("visibilitychange", () => video.hidden(document.hidden));
  // What the other phone learns is said before the first call goes out.
  $("#chat-call").addEventListener("click", () => {
    if (store.get("calls") !== "1" && $("#chat-tell").hidden) { $("#chat-tell").hidden = false; return; }
    store.set("calls", "1");
    $("#chat-tell").hidden = true;
    video.start(open);
  });
  $("#call-take").addEventListener("click", () => video.take());
  $("#call-end").addEventListener("click", () => video.end());
  for (const kind of ["audio", "video"]) $(`#call-${kind}`).addEventListener("click", () => { video.toggle(kind); paintCall(); });

  // Two taps, no window in between.
  $("#chat-end").addEventListener("click", async () => {
    const b = $("#chat-end");
    if (!b.dataset.sure) { b.dataset.sure = "1"; b.textContent = t("Tap again: the messages on this phone go too."); return; }
    try { await phone.forget(open); } catch (e) { say(e); }
    await look();
    go("chats", true);
  });

  return {
    render: { chats, chatcode: code, chatroom: about, roomnew: newRoom, call: paintCall, chat: () => { $("#chat-lines").replaceChildren(); lines(); } },
    filled: { talk: () => D.ready() },
  };
}
