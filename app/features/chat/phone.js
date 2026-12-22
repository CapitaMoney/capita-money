// SPDX-License-Identifier: AGPL-3.0-only
// This phone in the chat (ADR 0070): loads the WebAssembly module
// (crates/capita-chat-wasm, a few MB, only once somebody chats), gives it the
// chain to read and the store to write, and keeps it on the network while the
// app is in front. Nothing runs in the background: letters wait in the
// mailbox.
import { proofBytes } from "../../chain/keys.js";
import { DOCUMENT_LEVEL, RULES } from "./rules.js";
import { dropChats, openStore } from "./store.js";

/** While the app is in front: fetch and send again this often. */
const ROUND = 30_000;
/** Left the app: off the network after this. */
const LINGER = 20_000;

let loading = null;
/** The module, or an error with code "no-module" (a build without it). */
export function module() {
  loading ??= import(new URL("module/chat.js", import.meta.url).href)
    .then(async (m) => { await m.default(); return m; })
    .catch((e) => { loading = null; throw Object.assign(new Error("no chat module", { cause: e }), { code: "no-module" }); });
  return loading;
}

/**
 * One window only: two would use the same keys twice. Answers what lets go
 * again, or null if another window holds it; held until then or until the
 * page closes.
 */
function alone(name) {
  return new Promise((ok, no) => {
    navigator.locks.request(name, { ifAvailable: true }, (lock) => {
      if (!lock) return void ok(null);
      return new Promise((release) => ok(release));
    }).catch(no);
  });
}

const fail = (code) => Object.assign(new Error(`chat: ${code}`), { code });

/**
 * `D`: the device services of the core; `store`: the feature's small storage;
 * `heard(news)`: called with what came or changed; `talking()`: a video call
 * runs, then the phone stays on the network also behind another app.
 */
export function chatPhone({ D, store, heard, talking = () => false }) {
  let opening = null, phone = null, db = null, release = null, online = false, going = null, round = 0, leaving = 0, watching = false;

  const kept = (k) => { try { return JSON.parse(store.get(k) ?? "null"); } catch { return null; } };
  /** From the network if it answers, else what it said last. */
  async function known(k, ask) {
    try {
      const v = await ask();
      store.set(k, JSON.stringify(v));
      return v;
    } catch (e) {
      const v = kept(k);
      if (v === null) throw e;
      return v;
    }
  }

  async function open() {
    if (!globalThis.isSecureContext || !globalThis.indexedDB || !navigator.locks) throw fail("no-browser");
    const { account, audience } = D.current();
    const m = await module();
    release = await alone(`capita-chat-${account}`);
    if (!release) throw fail("elsewhere");
    const read = (address) => D.read(address);
    const trusted = await known("trusted", async () => JSON.parse(await m.trusted(read)));
    db = await openStore(account, audience);
    const keep = async ({ put, drop, news }) => {
      const list = JSON.parse(news);
      try { await db.step({ put, drop, news: list }); } catch (e) { console.warn("chat: not kept", e); return false; }
      if (list.length) queueMicrotask(() => heard(list));
      return true;
    };
    phone = await m.ChatPhone.open(audience, JSON.stringify(trusted), JSON.stringify({ ...RULES, documentLevel: DOCUMENT_LEVEL }), await db.entries(), read, keep);
    return phone;
  }

  /** Lets go of store and lock; the next look opens afresh. */
  function shut() {
    db?.close();
    release?.();
    opening = phone = db = release = null;
  }

  async function goOnline() {
    if (online || !phone) return;
    const me = JSON.parse(await phone.myself());
    if (!me.account || me.untilDay < me.today) return;
    const at = await place();
    if (!at) throw fail("no-place");
    await phone.goOnline(JSON.stringify(at));
    online = true;
  }
  /** On the network, once; an error says why not. */
  function connect() {
    going ??= goOnline().finally(() => { going = null; });
    return going;
  }
  async function beat() {
    if (!phone || document.hidden) return;
    try { await connect(); if (online) await phone.tick(); } catch { /* the next round */ }
    heard([]);
  }
  function watch() {
    if (round) return;
    round = setInterval(beat, ROUND);
    if (watching) return;
    watching = true;
    document.addEventListener("visibilitychange", () => {
      clearTimeout(leaving);
      if (!phone) return;
      if (!document.hidden) return beat();
      const leave = async () => {
        if (talking()) leaving = setTimeout(leave, LINGER);
        else if (online) { online = false; await phone.goOffline(); }
      };
      leaving = setTimeout(leave, LINGER);
    });
  }

  /** Where the chat's hosts are; null if nobody says. */
  const place = () => (D.on() ? known("place", async () => (await D.serviceInfo()).chat ?? null) : Promise.resolve(null)).catch(() => null);

  return {
    place,
    /** Opens the chat of this phone (its keys and chats); again is free. */
    open() {
      opening ??= open().catch((e) => { shut(); throw e; });
      return opening;
    },
    /** This device leaves its account: off the network, and all chats deleted. */
    async leave() {
      clearInterval(round);
      round = 0;
      const p = phone;
      if (online) await p.goOffline().catch(() => {});
      online = false;
      shut();
      await dropChats();
    },
    /** Goes on the network and stays there while the app is in front. */
    async start() {
      await this.open();
      watch();
      await connect();
      if (online) await phone.tick();
    },
    isOpen: () => !!phone,
    isOnline: () => online,
    me: async () => JSON.parse(await phone.myself()),
    people: async () => JSON.parse(await phone.people()),
    messages: (chat) => db.messages(chat),
    /** Signs in: one confirmation with the money key, good for RULES.certDays. */
    async signIn() {
      await this.open();
      const challenge = await phone.draft(D.current().account, D.keyRaw());
      const proof = await D.prove(challenge, "Start chatting");
      await phone.signIn(proofBytes(proof), D.nameCard());
    },
    ask: (code) => phone.ask(code),
    accept: (chat) => phone.accept(chat),
    decline: (chat) => phone.decline(chat),
    forget: (chat) => phone.forget(chat),
    /** A step of a video call (call.js): "ring", "answer" or "end"; answers its id. */
    call: (chat, what, ring, text) => phone.call(chat, what, ring ?? undefined, text ?? undefined),
    write: (chat, parent, text) => phone.write(chat, parent ?? undefined, text),
  };
}
