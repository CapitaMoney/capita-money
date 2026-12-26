// SPDX-License-Identifier: AGPL-3.0-only
// This phone in the chat (ADR 0070): loads the WebAssembly module
// (crates/capita-chat-wasm, a few MB, only once somebody chats), gives it the
// chain to read and the store to write, and keeps it on the network while the
// app is in front. Nothing runs in the background: letters wait in the
// mailbox.
//
// With "direct connections" on (off until the owner wants them) the phone
// app's native network part carries the chat (native/net.js, ADR 0150); if it
// is missing or fails, everything goes on over relays.
import { proofBytes } from "../../chain/keys.js";
import { alone, module } from "../../chain/peers.js";
import * as native from "../../native/net.js";
import { DOCUMENT_LEVEL, RULES } from "./rules.js";
import { dropChats, openStore } from "./store.js";

/** While the app is in front: fetch and send again this often. */
const ROUND = 30_000;
/** Left the app: off the network after this. */
const LINGER = 20_000;
/** After a stranger was turned away, their letter is in the mailbox. */
const KNOCK = 3_000;
/** Rounds in a row that may fail before the relays take over. */
const PATIENCE = 3;

export { module };

const fail = (code) => Object.assign(new Error(`chat: ${code}`), { code });

/**
 * `D`: the device services of the core; `store`: the feature's small storage;
 * `heard(news)`: called with what came or changed; `talking()`: a video call
 * runs, then the phone stays on the network also behind another app.
 */
export function chatPhone({ D, store, heard, talking = () => false }) {
  let opening = null, phone = null, db = null, release = null, online = false, going = null, round = 0, leaving = 0, watching = false, direct = false, failed = 0;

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
    const p = phone;
    const me = JSON.parse(await p.myself());
    if (!me.account || me.untilDay < me.today) return;
    const at = await place();
    if (!at) throw fail("no-place");
    await p.goOffline();
    const line = wants() ? await native.line() : null;
    let straight = false;
    if (line && wants()) {
      try { await p.goOnline(JSON.stringify(at), line.share()); straight = true; } catch (e) { console.warn("chat: over relays", e); native.rest(); }
      // Switched off meanwhile.
      if (straight && !wants()) { await p.goOffline(); straight = false; }
    }
    if (!straight) await p.goOnline(JSON.stringify(at));
    // This phone left its account meanwhile.
    if (p !== phone) return void await p.goOffline();
    direct = straight;
    online = true;
    failed = 0;
    if (direct) knocks();
  }
  /** Off the network, whatever it was doing; not on it is fine too. */
  async function off() {
    online = direct = false;
    await phone?.goOffline().catch(() => {});
  }
  const wants = () => store.get("direct") === "1";
  /** Strangers find a phone with direct ways away and leave their letter: it is fetched soon. */
  async function knocks() {
    const p = phone;
    while (await p.knocked().catch(() => false)) {
      await new Promise((ok) => setTimeout(ok, KNOCK));
      if (p !== phone) return;
      if (online && !document.hidden) await phone.tick().then(() => heard([]), () => {});
      // Knocking on and on brings nobody more than the regular round.
      await new Promise((ok) => setTimeout(ok, ROUND));
      if (p !== phone) return;
    }
  }
  /** On the network, once; an error says why not. */
  function connect() {
    going ??= goOnline().finally(() => { going = null; });
    return going;
  }
  async function beat() {
    if (!phone || document.hidden) return;
    // The native part left the network: the app slept too long, or it broke.
    if (online && !phone.isUp()) await off();
    try {
      await connect();
      if (online) await phone.tick();
      failed = 0;
    } catch {
      // the next round; without the native part when it keeps failing
      if (direct && ++failed >= PATIENCE) { native.rest(); await off(); }
    }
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
        else {
          await going?.catch(() => {});
          if (document.hidden) await off();
        }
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
      await off();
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
    /** Whether this phone could have direct connections, and whether its owner wants them. */
    canDirect: () => native.hasNative(),
    wantsDirect: wants,
    async setDirect(on) {
      store.set("direct", on ? "1" : "0");
      const was = online || !!going;
      // Off the old way first, whatever else has to be asked.
      if (!going) await off();
      await going?.catch(() => {});
      await off();
      if (!was) return;
      await connect();
      await phone.tick().catch(() => {});
    },
    me: async () => JSON.parse(await phone.myself()),
    people: async () => JSON.parse(await phone.people()),
    rooms: async () => JSON.parse(await phone.rooms()),
    messages: (chat) => db.messages(chat),
    /**
     * Signs in: one confirmation with the money key, good for RULES.certDays.
     * `chosen`: what somebody without a checked name calls themselves.
     */
    async signIn(chosen) {
      await this.open();
      const challenge = await phone.draft(D.current().account, D.keyRaw());
      const proof = await D.prove(challenge, "Start chatting");
      await phone.signIn(proofBytes(proof), D.nameCard(), chosen || undefined);
    },
    rename: (name) => phone.rename(name),
    onlyVerified: (only) => phone.onlyVerified(only),
    ask: (code) => phone.ask(code),
    /** Rooms (ADR 0110): `kind` is "all", "verified" or "unverified"; opening and asking answer the id. */
    openRoom: (kind, title) => phone.openRoom(kind, title),
    askRoom: (code) => phone.askRoom(code),
    letIn: (room, who) => phone.letIn(room, who),
    shutOut: (room, who) => phone.shutOut(room, who),
    leaveRoom: (room) => phone.leaveRoom(room),
    accept: (chat) => phone.accept(chat),
    decline: (chat) => phone.decline(chat),
    forget: (chat) => phone.forget(chat),
    /** A step of a video call (call.js): "ring", "answer" or "end"; answers its id. */
    call: (chat, what, ring, text) => phone.call(chat, what, ring ?? undefined, text ?? undefined),
    write: (chat, parent, text) => phone.write(chat, parent ?? undefined, text),
    /** Ratings of messages (ADR 0173): what can be rated now ({ id: kind | null }), and what is due. */
    rated: async () => JSON.parse(await phone.rated()),
    rate: (message, kind) => phone.rate(message, kind ?? undefined),
    async ratingsDue() {
      const due = await phone.ratingsDue();
      return due ? JSON.parse(due) : null;
    },
    ratingsHandedIn: (month) => phone.ratingsHandedIn(month),
  };
}
