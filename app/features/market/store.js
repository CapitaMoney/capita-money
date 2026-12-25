// SPDX-License-Identifier: AGPL-3.0-only
// The market of this phone in IndexedDB: the lists of offers it found, the
// own ones, and what was ordered – with the address it goes to. Every value
// is sealed with a key the browser does not give out, as the chat's are.
// One database per account and chain; those of other accounts go when one
// opens.
//
// The Rust side decides what is kept (crates/capita-market, catalog.rs):
// what it hands over is written in one transaction, or not at all.
//
// The files of the upload tool (ADR 0151) wait here as they are, in a place
// of their own: they are up to 100 MB each and on their way to be sold.

const PREFIX = "capita-market-";
const enc = new TextEncoder();
const asked = (request) => new Promise((ok, no) => {
  request.onsuccess = () => ok(request.result);
  request.onerror = () => no(request.error);
});
const done = (tx) => new Promise((ok, no) => {
  tx.oncomplete = () => ok();
  tx.onabort = tx.onerror = () => no(tx.error ?? new Error("not kept"));
});

/** Forgets the market of accounts this phone no longer has; without `account` of all. */
export async function dropMarkets(account = null) {
  const mine = account && PREFIX + account.slice(0, 32);
  for (const { name } of (await indexedDB.databases?.().catch(() => [])) ?? []) {
    if (name?.startsWith(PREFIX) && !(mine && name.startsWith(mine))) indexedDB.deleteDatabase(name);
  }
}

export async function openStore(account, audience) {
  await dropMarkets(account);
  const open = indexedDB.open(`${PREFIX}${account.slice(0, 32)}-${audience.replace(/^0x/, "").slice(0, 16)}`, 2);
  open.onupgradeneeded = () => {
    for (const name of ["key", "entries", "files"]) {
      if (!open.result.objectStoreNames.contains(name)) open.result.createObjectStore(name);
    }
  };
  const db = await asked(open);
  const at = (name, mode) => db.transaction(name, mode, mode === "readwrite" ? { durability: "strict" } : undefined);
  let key = await asked(at("key", "readonly").objectStore("key").get("store"));
  if (!key) {
    key = await crypto.subtle.generateKey({ name: "AES-GCM", length: 256 }, false, ["encrypt", "decrypt"]);
    const tx = at("key", "readwrite");
    tx.objectStore("key").put(key, "store");
    await done(tx);
  }
  // The name is sealed with the value: none can take another's place.
  const how = (iv, name) => ({ name: "AES-GCM", iv, additionalData: enc.encode(name) });
  return {
    close: () => db.close(),
    /** What was kept: [[name, bytes], …]. */
    async entries() {
      const s = at("entries", "readonly").objectStore("entries");
      const [names, values] = await Promise.all([asked(s.getAllKeys()), asked(s.getAll())]);
      return Promise.all(names.map(async (n, i) => [n, new Uint8Array(await crypto.subtle.decrypt(how(values[i].iv, n), key, values[i].data))]));
    },
    async step({ put, drop }) {
      const sealed = await Promise.all(put.map(async ([n, v]) => {
        const iv = crypto.getRandomValues(new Uint8Array(12));
        return [n, { iv, data: await crypto.subtle.encrypt(how(iv, n), key, v) }];
      }));
      const tx = at("entries", "readwrite"), kept = done(tx), s = tx.objectStore("entries");
      for (const n of drop) s.delete(n);
      for (const [n, v] of sealed) s.put(v, n);
      await kept;
    },
    /** A file kept under this name, or undefined. */
    file: (name) => asked(at("files", "readonly").objectStore("files").get(name)),
    files: () => asked(at("files", "readonly").objectStore("files").getAllKeys()),
    /** Writes and deletes files, in one transaction: `put` [[name, Blob]], `drop` [name]. */
    async keepFiles({ put = [], drop = [] }) {
      const tx = at("files", "readwrite"), kept = done(tx), s = tx.objectStore("files");
      for (const n of drop) s.delete(n);
      for (const [n, v] of put) s.put(v, n);
      await kept;
    },
  };
}
