// SPDX-License-Identifier: AGPL-3.0-only
// The verified chat (tasks 2.12; ADR 0032, 0039, 0070): people meet by code,
// write to each other, and both are verified. The work is done by the Rust
// module (phone.js); here are only screens, plain ones: the interface
// concept (task 2.1) replaces them without touching the rest.
//
// No keys, ids or addresses on any screen (rule 16).
import { textPeers } from "./texts.js";
import { calls } from "./call.js";
import { RULES } from "./rules.js";
import { chatPhone } from "./phone.js";

export const manifest = Object.freeze({
  id: "chat",
  title: "Chat",
  screens: ["chats", "chat", "chatcode", "call"],
  entries: [{ place: "home", label: "Chat", go: "chats" }],
  settings: [],
  parts: [],
  rules: ["chat"],
  uses: [
    "go", "toast", "scan", "store", "bus", "words", "ui", "device.ready", "device.current", "device.read",
    "device.keyRaw", "device.prove", "device.nameCard", "device.serviceInfo", "task.running", "device.onForget", "device.on", "content.offerPeers",
  ],
  events: { on: ["core.screen.home"], emit: [] },
  styles: ["chat.css"],
});

export const html = `
  <section class="screen" data-screen="chats">
    <button class="back" data-back aria-label="Back">‹</button>
    <h2>Chat</h2>
    <p class="sub" id="chats-state"></p>
    <div class="card" id="chats-start" hidden>
      <p class="title">Everyone here is verified</p>
      <p id="chats-name"></p>
      <p class="fine">Your messages stay on your phones. Nobody in between can read them.</p>
      <button class="btn primary" id="chats-go">Start chatting</button>
    </div>
    <ul class="list" id="chats-asking"></ul>
    <ul class="list pick" id="chats-list"></ul>
    <div class="grow"></div>
    <button class="btn" data-go="chatcode" id="chats-add" hidden>Meet somebody</button>
  </section>

  <section class="screen center" data-screen="chatcode">
    <button class="back" data-back aria-label="Back">‹</button>
    <h2>Meet somebody</h2>
    <p>One of you scans the other's code. They get your question and say yes or no.</p>
    <div class="qr" id="chatcode-qr" role="img" aria-label="Your chat code"></div>
    <p class="sub" id="chatcode-state"></p>
    <button class="btn primary" id="chatcode-scan">Scan their code</button>
  </section>

  <section class="screen" data-screen="chat">
    <button class="back" data-back aria-label="Back">‹</button>
    <h2 id="chat-who"></h2>
    <p class="sub" id="chat-state"></p>
    <button class="btn small" id="chat-call" hidden>Video call</button>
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
  const { go, toast, scan, task, store, bus, ui, words: W, device: D, content } = core;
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
    "me-not-verified": () => t("Verify first. Only verified people can write here."),
    "me-inactive": () => t("Your account is locked at the moment."),
    "me-second": () => t("Chats belong to your first account."),
    "me-banned": () => t("You cannot write at the moment."),
    "them-not-verified": () => t("They are not verified yet."),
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
    "not-kept": () => t("This phone could not keep it. Is there space left?"),
    "not-a-code": () => t("That is not a chat code."),
  };
  /** Words for what went wrong; null when nothing needs saying. */
  const why = (e) => (Object.hasOwn(WORDS, e?.code ?? "") ? WORDS[e.code]() : e?.code === "other" ? t("Something went wrong.") : ui.plain(e));
  const say = (e) => { const w = why(e); if (w) toast(w); };
  // A name may come from a code somebody made: no signs that turn the writing round.
  const nameOf = (p) => (p.name ?? "").replace(/[\p{Cc}\u061c\u200e\u200f\u202a-\u202e\u2066-\u2069]/gu, "") || t("Somebody without a name");
  D.onForget(() => phone.leave());
  // Texts come over the same network when no web space answers (ADR 0055).
  content.offerPeers((rules) => textPeers({ place: phone.place, rules }));

  // ------------------------------------------------------------ what the module says
  const screen = () => document.querySelector(".screen.on")?.dataset.screen;
  let people = [], open = null, reply = null;
  /** What was typed and not sent, per chat: it never goes to somebody else. */
  const drafts = new Map();
  function turnTo(chat) {
    if (chat === open) return;
    drafts.set(open, $("#chat-text").value);
    open = chat;
    reply = null;
    $("#chat-text").value = drafts.get(chat) ?? "";
    $("#chat-tell").hidden = true;
  }
  /** Called after every step that changed something, and every round. */
  async function heard(news) {
    if (!phone.isOpen()) return;
    people = await phone.people();
    for (const n of news) if (n.call) video.heard(n);
    const now = screen();
    // A call counts as unread only when it was missed.
    const fresh = news.filter((n) => n.message && !n.message.mine && !n.message.call).map((n) => n.message);
    for (const chat of new Set(fresh.map((m) => m.chat))) {
      if (now === "chat" && open === chat) continue;
      unread(chat, (unread(chat) ?? 0) + fresh.filter((m) => m.chat === chat).length);
      const who = people.find((p) => p.chat === chat);
      if (who && now !== "chats") toast(t("Message from {name}", { name: nameOf(who) }));
    }
    if (news.some((n) => n.gone)) for (const n of news) if (n.gone) unread(n.gone, 0);
    if (now === "chats") await list();
    if (now === "chatcode") await code();
    if (now === "chat") await lines();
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
  bus.on("core.screen.home", follow);

  // ------------------------------------------------------------ the list
  async function chats() {
    $("#chats-state").textContent = "";
    if (!D.ready()) {
      $("#chats-start").hidden = $("#chats-add").hidden = true;
      $("#chats-state").textContent = t("The chat needs the test network and an open account.");
      return;
    }
    if (!phone.isOpen()) $("#chats-state").textContent = t("One moment …");
    try {
      await phone.open();
      people = await phone.people();
      await list();
      if (video.current()?.state === "ringing") return go("call");
      if (store.get("on") === "1") { started = true; await phone.start(); await list(); }
    } catch (e) { $("#chats-state").textContent = why(e) ?? ""; }
  }
  async function list() {
    const me = await phone.me();
    const signed = !!me.account && me.untilDay >= me.today;
    // Its last days: the confirmation is asked for again before it ends.
    $("#chats-start").hidden = signed && me.untilDay - me.today > 3;
    $("#chats-name").textContent = D.nameCard() || me.name
      ? t("They see your first name and family name, as on your document.")
      : t("Your name comes along with your next verification. Until then they see that you are verified, not who you are.");
    $("#chats-add").hidden = !signed;
    $("#chats-state").textContent = !signed ? "" : phone.isOnline() ? (people.length ? "" : t("Nobody here yet.")) : t("Not connected. Messages wait.");
    $("#chats-asking").replaceChildren(...people.filter((p) => p.stands === "asking" || p.again).map((p) => {
      const li = document.createElement("li");
      const row = document.createElement("div");
      row.className = "row";
      row.append(
        button(t("Yes"), true, () => answer(p, phone.accept)),
        button(t("No"), false, () => answer(p, phone.decline)),
      );
      for (const b of row.children) b.classList.add("small");
      li.append(para(p.again ? t("{name} has a new phone and asks to go on.", { name: nameOf(p) }) : t("{name} wants to chat with you.", { name: nameOf(p) })), row);
      return li;
    }));
    $("#chats-list").replaceChildren(...people.filter((p) => p.stands !== "asking").map((p) => {
      const li = document.createElement("li");
      const left = document.createElement("span");
      left.textContent = nameOf(p);
      const more = document.createElement("span");
      more.className = "when";
      const n = unread(p.chat);
      more.textContent = [
        p.name && !p.named ? t("name not confirmed") : "",
        p.stands === "asked" ? t("Asked. Waiting for their yes.") : n === 1 ? t("1 new message") : n ? t("{n} new messages", { n }) : "",
      ].filter(Boolean).join(" · ");
      left.append(more);
      return ui.row(() => { turnTo(p.chat); go("chat"); }, left);
    }));
  }
  async function answer(p, how) {
    try { await how(p.chat); } catch (e) { say(e); }
    people = await phone.people();
    list();
  }
  $("#chats-go").addEventListener("click", async () => {
    const b = $("#chats-go");
    b.disabled = true;
    try {
      await phone.signIn();
      store.set("on", "1");
      started = true;
      await phone.start();
    } catch (e) { say(e); }
    b.disabled = false;
    if (phone.isOpen()) await list();
  });

  // ------------------------------------------------------------ meeting somebody
  let drawn = null;
  async function code() {
    if (!phone.isOpen()) return go("chats", true);
    const me = await phone.me();
    $("#chatcode-state").textContent = me.code ? "" : t("Not connected yet. Your code comes as soon as you are.");
    $("#chatcode-qr").hidden = !me.code;
    if (me.code && me.code !== drawn) { ui.drawQr($("#chatcode-qr"), me.code); drawn = me.code; }
  }
  /** Asks the member of a chat code. */
  async function ask(text) {
    go("chats", true);
    try { await phone.open(); await phone.ask(text); toast(t("Asked. They say yes or no.")); } catch (e) { say(e); }
    people = phone.isOpen() ? await phone.people() : [];
    if (phone.isOpen() && screen() === "chats") list();
  }
  $("#chatcode-scan").addEventListener("click", () => scan(t("Scan their chat code"), t("On their phone: Chat → “Meet somebody”."), (c) => {
    if (c.what !== "chat") { toast(t("That is not a chat code.")); return go("chatcode", true); }
    ask(c.text);
  }, "chatcode"));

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
    const p = people.find((x) => x.chat === open);
    if (!phone.isOpen() || !p) return go("chats", true);
    unread(open, 0);
    $("#chat-who").textContent = nameOf(p);
    const canWrite = p.stands === "open";
    $("#chat-state").textContent = !canWrite ? t("Asked. You can write once they said yes.") : p.named ? t("Verified") : t("Verified, name not confirmed");
    $("#chat-text").disabled = $("#chat-send").disabled = !canWrite;
    $("#chat-call").hidden = !canWrite || !globalThis.RTCPeerConnection || !navigator.mediaDevices;
    $("#chat-end").textContent = canWrite ? t("End this chat") : t("Take the question back");
    delete $("#chat-end").dataset.sure;
    const all = await phone.messages(open);
    const known = new Map(all.map((m) => [m.id, m]));
    const box = $("#chat-lines");
    const last = box.lastElementChild?.dataset.n;
    box.replaceChildren(...all.map((m) => {
      const li = document.createElement("li");
      li.className = m.mine ? "mine" : "";
      li.dataset.n = m.n;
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
  const CALM = ["home", "chats", "chat", "chatcode"];
  function callChanged(c, why) {
    if (c.state === "ended") {
      if (!why) return; // the next one is there already
      if (!video.current()) for (const id of ["#call-theirs", "#call-mine"]) $(id).srcObject = null;
      if (why === "missed") {
        unread(c.chat, (unread(c.chat) ?? 0) + 1);
        toast(t("Missed video call from {name}", { name: callee(c.chat) }));
      } else toast(ENDED[why]());
      if (!video.current() && screen() === "call") { shown = false; turnTo(c.chat); go("chat", true); }
      else if (screen() === "chats") list();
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
    $("#call-state").textContent = [STATES[c.state](), p?.name && !p.named ? t("name not confirmed") : ""].filter(Boolean).join(" · ");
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
    people = await phone.people();
    go("chats", true);
  });

  return {
    render: { chats, chatcode: code, call: paintCall, chat: () => { $("#chat-lines").replaceChildren(); lines(); } },
    entries: [{ ...manifest.entries[0], visible: () => D.ready() }],
  };
}
