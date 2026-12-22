// SPDX-License-Identifier: AGPL-3.0-only
// The WebAssembly module that talks to other devices
// (crates/capita-chat-wasm, a few MB, not in the repository): the chat, the
// signed texts and the market use the one copy, loaded when first needed.

let loading = null;
/** The module, or an error with code "no-module" (a build without it). */
export function module() {
  loading ??= import(new URL("../features/chat/module/chat.js", import.meta.url).href)
    .then(async (m) => { await m.default(); return m; })
    .catch((e) => { loading = null; throw Object.assign(new Error("no chat module", { cause: e }), { code: "no-module" }); });
  return loading;
}

/**
 * One window only: two would write the same store. Answers what lets go
 * again, or null if another window holds it; held until then or until the
 * page closes.
 */
export function alone(name) {
  return new Promise((ok, no) => {
    navigator.locks.request(name, { ifAvailable: true }, (lock) => {
      if (!lock) return void ok(null);
      return new Promise((release) => ok(release));
    }).catch(no);
  });
}
