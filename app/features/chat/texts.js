// SPDX-License-Identifier: AGPL-3.0-only
// Signed texts from other devices (rule 43, ADR 0055): when no web space
// answers, the shelf (core/content.js) asks the hosts the chat knows. Under
// a network key made for this one use and never kept: nothing a host sees
// names the member or their chat. (Who runs the relay as well sees the same
// internet address in both.) What comes is checked by
// the shelf like the answer of any mirror.
import { module } from "./phone.js";

/** Off the network after this long without a question. */
const IDLE = 60_000;

/** `place()`: the chat's `{ mailbox: { key, relays } }` or null; `rules`: the shelf's. */
export function textPeers({ place, rules, load = module }) {
  let opening = null, timer = 0;
  async function reader() {
    clearTimeout(timer);
    timer = setTimeout(async () => { const r = opening; opening = null; (await r?.catch(() => null))?.close(); }, IDLE);
    opening ??= (async () => {
      const at = await place();
      if (!at?.mailbox) throw new Error("no peers known");
      return (await load()).TextReader.open(JSON.stringify(rules), JSON.stringify(at.mailbox));
    })().catch((e) => { opening = null; throw e; });
    return opening;
  }
  const online = () => globalThis.navigator?.onLine !== false;
  return Object.freeze({
    book: async (book, lang) => (online() ? (await (await reader()).book(book, lang)) ?? null : null),
    page: async (sha256, bytes) => (online() ? (await (await reader()).page(sha256, bytes)) ?? null : null),
  });
}
