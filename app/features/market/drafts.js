// SPDX-License-Identifier: AGPL-3.0-only
// What somebody got ready to sell and did not put on the shelf yet: kept on
// this phone with its photos, until it is published or thrown away. So a
// step that fails, a break, or a market that opens later loses nothing, and
// many things go on the shelf with one confirmation.
//
// A database of its own beside the market's (store.js): its name begins the
// same, so it goes with the account. Nothing in it is secret: it is written
// to be read by everybody.
const asked = (request) => new Promise((ok, no) => { request.onsuccess = () => ok(request.result); request.onerror = () => no(request.error); });

export function drafts(owner) {
  let opening = null;
  const db = () => {
    opening ??= (async () => {
      const open = indexedDB.open(`capita-market-${owner().slice(0, 32)}-drafts`, 1);
      open.onupgradeneeded = () => open.result.createObjectStore("drafts", { keyPath: "id" });
      const got = await asked(open);
      got.onversionchange = () => { got.close(); opening = null; };
      return got;
    })().catch((e) => { opening = null; throw Object.assign(new Error("market: not-kept", { cause: e }), { code: "not-kept" }); });
    return opening;
  };
  async function write(job) {
    const tx = (await db()).transaction("drafts", "readwrite");
    const kept = new Promise((ok, no) => { tx.oncomplete = () => ok(); tx.onabort = tx.onerror = () => no(Object.assign(new Error("market: not-kept"), { code: "not-kept" })); });
    job(tx.objectStore("drafts"));
    await kept;
  }
  return Object.freeze({
    /** [{ id, at, form, data: [bytes of a photo] }], the newest first. */
    list: async () => (await asked((await db()).transaction("drafts").objectStore("drafts").getAll())).sort((a, b) => b.at - a.at),
    keep: (draft) => write((s) => s.put(draft)),
    drop: (...ids) => write((s) => { for (const id of ids) s.delete(id); }),
    /** The account is another one now, or gone. */
    async close() { const was = opening; opening = null; (await was?.catch(() => null))?.close(); },
  });
}
