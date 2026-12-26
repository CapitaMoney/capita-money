// SPDX-License-Identifier: AGPL-3.0-only
// What somebody got ready to sell and did not put on the shelf yet: kept on
// this phone with its photos, until it is published or thrown away. So a
// step that fails, a break, or a market that opens later loses nothing, and
// many things go on the shelf with one confirmation.
//
// A database of its own, not one of the market's (store.js): what somebody
// got ready before they had an account, or in the demo, moves into the
// account's when that begins. It goes with the account. Nothing in it is
// secret: it is written to be read by everybody.
const PREFIX = "capita-drafts-";
/** Whose drafts move into the account that comes after them. */
const BEFORE = Object.freeze(["visitor", "demo"]);
const asked = (request) => new Promise((ok, no) => { request.onsuccess = () => ok(request.result); request.onerror = () => no(request.error); });
const kept = (tx) => new Promise((ok, no) => { tx.oncomplete = () => ok(); tx.onabort = tx.onerror = () => no(Object.assign(new Error("market: not-kept"), { code: "not-kept" })); });
async function openOf(name) {
  const open = indexedDB.open(PREFIX + name, 1);
  open.onupgradeneeded = () => open.result.createObjectStore("drafts", { keyPath: "id" });
  return asked(open);
}
const names = async () => ((await indexedDB.databases?.().catch(() => [])) ?? []).map((d) => d.name).filter((n) => n?.startsWith(PREFIX));

/** Deletes every draft on this phone: the account is gone. */
export async function dropDrafts() {
  for (const n of new Set([...await names(), ...BEFORE.map((b) => PREFIX + b)])) indexedDB.deleteDatabase(n);
}

export function drafts(owner) {
  let opening = null;
  const db = () => {
    opening ??= (async () => {
      const name = owner().slice(0, 32), got = await openOf(name);
      // What another account left goes; what was got ready before this one began comes along.
      for (const other of await names()) if (other !== PREFIX + name && !BEFORE.includes(other.slice(PREFIX.length))) indexedDB.deleteDatabase(other);
      if (!BEFORE.includes(name)) for (const before of BEFORE) {
        const old = await openOf(before), some = await asked(old.transaction("drafts").objectStore("drafts").getAll());
        if (some.length) {
          const tx = got.transaction("drafts", "readwrite"), there = kept(tx);
          for (const d of some) tx.objectStore("drafts").put(d);
          await there;
        }
        old.close();
        indexedDB.deleteDatabase(PREFIX + before);
      }
      got.onversionchange = () => { got.close(); opening = null; };
      return got;
    })().catch((e) => { opening = null; throw Object.assign(new Error("market: not-kept", { cause: e }), { code: "not-kept" }); });
    return opening;
  };
  async function write(job) {
    const tx = (await db()).transaction("drafts", "readwrite");
    const there = kept(tx);
    job(tx.objectStore("drafts"));
    await there;
  }
  return Object.freeze({
    /** [{ id, at, form, data: [bytes of a photo], more (quick.js) }], the newest first. */
    list: async () => (await asked((await db()).transaction("drafts").objectStore("drafts").getAll())).sort((a, b) => b.at - a.at),
    keep: (draft) => write((s) => s.put(draft)),
    /** Reads one, lets `fn` say what becomes of it, and keeps that, without anything in between; nothing when it is gone. */
    change: (id, fn) => write((s) => { const asks = s.get(id); asks.onsuccess = () => { if (asks.result) s.put(fn(asks.result)); }; }),
    drop: (...ids) => write((s) => { for (const id of ids) s.delete(id); }),
    /** The account is another one now, or gone. */
    async close() { const was = opening; opening = null; (await was?.catch(() => null))?.close(); },
  });
}
