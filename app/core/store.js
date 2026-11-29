// SPDX-License-Identifier: AGPL-3.0-only
// What the app keeps on the device (ADR 0034 point 5). Every key starts with
// its owner's id: "core." for the core, "<feature>." for a feature. A
// feature only ever gets its own prefix (scoped), so features never
// overwrite each other. Browser storage can be missing or throw (private
// mode, some hosts): then memory keeps it for the session.

const mem = new Map();
function local() { return globalThis.localStorage; }

/** The device's storage without prefix – for the core only. */
export const raw = {
  get(k) { try { return local().getItem(k); } catch { return mem.get(k) ?? null; } },
  set(k, v) { try { local().setItem(k, v); } catch { mem.set(k, v); } },
  del(k) { try { local().removeItem(k); } catch { mem.delete(k); } },
};

/** A feature id, and the prefix of what it keeps: lower case, digits, "-". */
export const ID = /^[a-z][a-z0-9-]*$/;

/** The storage of one owner: `get("book")` reads "<id>.book". */
export function scoped(id, s = raw) {
  if (!ID.test(id)) throw new Error(`not an id: ${id}`);
  const key = (k) => `${id}.${k}`;
  return Object.freeze({
    get: (k) => s.get(key(k)),
    set: (k, v) => s.set(key(k), v),
    del: (k) => s.del(key(k)),
  });
}

/**
 * The keys the app used before features had their own prefixes, and where
 * they live now. The demo's state also gives the core the account's name.
 */
export const MOVES = Object.freeze([
  ["capita-device-v1", "core.device"],
  ["capita-proto-v1", "wallet.demo"],
  ["capita-money-v1", "wallet.book"],
  ["capita-proto-offset", "wallet.offset"],
]);
/** Set once the keys are moved; a later layout raises it. */
export const LAYOUT = "2";

/**
 * Moves what a device kept under the old keys to the new ones, once, so
 * that nobody testing the app loses anything. A new key that is already
 * there wins; the old key goes only once the new one holds a value.
 * Answers how many keys moved.
 */
export function migrate(s = raw) {
  if (s.get("core.layout") === LAYOUT) return 0;
  const demo = s.get("capita-proto-v1");
  if (demo !== null && s.get("core.account") === null) {
    try {
      const st = JSON.parse(demo);
      if (st && st.v === 1 && st.name) s.set("core.account", JSON.stringify({ v: 1, name: st.name }));
    } catch { /* not the demo's state: the account starts afresh */ }
  }
  let moved = 0;
  for (const [from, to] of MOVES) {
    const v = s.get(from);
    if (v === null) continue;
    if (s.get(to) === null) s.set(to, v);
    if (s.get(to) !== null) { s.del(from); moved++; }
  }
  s.set("core.layout", LAYOUT);
  return moved;
}
