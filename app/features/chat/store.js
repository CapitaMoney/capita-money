// SPDX-License-Identifier: AGPL-3.0-only
// The chats of this phone (rule 24: they stay with the member): IndexedDB,
// every value sealed with a key the browser does not give out. One database
// per account and chain; those of other accounts go when one opens.
//
// The Rust side decides what is kept (crates/capita-chat-app): each step it
// hands over is written in ONE transaction, or not at all. A message is told
// to the sender as taken only after that.

const PREFIX = "capita-chat-";
const enc = new TextEncoder(), dec = new TextDecoder();

const asked = (request) => new Promise((ok, no) => {
  request.onsuccess = () => ok(request.result);
  request.onerror = () => no(request.error);
});
const done = (tx) => new Promise((ok, no) => {
  tx.oncomplete = () => ok();
  tx.onabort = tx.onerror = () => no(tx.error ?? new Error("not kept"));
});

/** Forgets the chats of accounts this phone no longer has; without `account` all of them. */
export async function dropChats(account = null) {
  const mine = account && PREFIX + account.slice(0, 32);
  for (const { name } of (await indexedDB.databases?.().catch(() => [])) ?? []) {
    if (name?.startsWith(PREFIX) && !(mine && name.startsWith(mine))) indexedDB.deleteDatabase(name);
  }
}

export async function openStore(account, audience) {
  await dropChats(account);
  const open = indexedDB.open(`${PREFIX}${account.slice(0, 32)}-${audience.replace(/^0x/, "").slice(0, 16)}`, 1);
  open.onupgradeneeded = () => {
    const db = open.result;
    db.createObjectStore("key");
    db.createObjectStore("entries");
    // `n` counts what came: the order on the screen, whatever a clock says.
    const m = db.createObjectStore("messages", { keyPath: "n", autoIncrement: true });
    m.createIndex("chat", ["chat", "n"]);
    m.createIndex("id", "id");
  };
  const db = await asked(open);
  const at = (names, mode = "readonly") => db.transaction(names, mode, mode === "readwrite" ? { durability: "strict" } : undefined);

  let key = await asked(at("key").objectStore("key").get("store"));
  if (!key) {
    key = await crypto.subtle.generateKey({ name: "AES-GCM", length: 256 }, false, ["encrypt", "decrypt"]);
    const tx = at("key", "readwrite");
    tx.objectStore("key").put(key, "store");
    await done(tx);
  }
  // What a value belongs to is sealed with it: none can take another's place.
  async function seal(bytes, where) {
    const iv = crypto.getRandomValues(new Uint8Array(12));
    return { iv, data: await crypto.subtle.encrypt({ name: "AES-GCM", iv, additionalData: enc.encode(where) }, key, bytes) };
  }
  const unseal = async ({ iv, data }, where) =>
    new Uint8Array(await crypto.subtle.decrypt({ name: "AES-GCM", iv, additionalData: enc.encode(where) }, key, data));
  const shown = async (row) => row && {
    ...JSON.parse(dec.decode(await unseal(row.sealed, `m/${row.id}`))),
    n: row.n, id: row.id, chat: row.chat, status: row.status,
  };
  const ofChat = (chat) => IDBKeyRange.bound([chat, 0], [chat, Infinity]);

  return {
    close: () => db.close(),
    /** What the Rust side had kept: [[key hex, bytes], …]. */
    async entries() {
      const s = at("entries").objectStore("entries");
      const [keys, values] = await Promise.all([asked(s.getAllKeys()), asked(s.getAll())]);
      return Promise.all(keys.map(async (k, i) => [k, await unseal(values[i], `e/${k}`)]));
    },
    /** One step of the Rust side, whole or not at all. */
    async step({ put, drop, news }) {
      const sealed = await Promise.all(put.map(async ([k, v]) => [k, await seal(v, `e/${k}`)]));
      const rows = new Map();
      for (const { message: m } of news) if (m) rows.set(m.id, await seal(enc.encode(JSON.stringify({ from: m.from, mine: m.mine, at: m.at, parent: m.parent, text: m.text, call: m.call })), `m/${m.id}`));
      const tx = at(["entries", "messages"], "readwrite");
      const kept = done(tx);
      const e = tx.objectStore("entries"), m = tx.objectStore("messages");
      for (const k of drop) e.delete(k);
      for (const [k, v] of sealed) e.put(v, k);
      for (const one of news) {
        if (one.message) m.add({ id: one.message.id, chat: one.message.chat, status: one.message.status, sealed: rows.get(one.message.id) });
        else if (one.mark) {
          m.index("id").openCursor(one.mark).onsuccess = ({ target: { result: c } }) => { if (c) c.update({ ...c.value, status: one.status }); };
        } else if (one.gone) {
          m.index("chat").openCursor(ofChat(one.gone)).onsuccess = ({ target: { result: c } }) => { if (c) { c.delete(); c.continue(); } };
        }
      }
      await kept;
    },
    /** The last `count` messages of a chat, oldest first. */
    async messages(chat, count = 200) {
      const rows = [];
      await new Promise((ok, no) => {
        const r = at("messages").objectStore("messages").index("chat").openCursor(ofChat(chat), "prev");
        r.onerror = () => no(r.error);
        r.onsuccess = () => {
          const c = r.result;
          if (!c || rows.length >= count) return ok();
          rows.push(c.value);
          c.continue();
        };
      });
      return Promise.all(rows.reverse().map(shown));
    },
  };
}

