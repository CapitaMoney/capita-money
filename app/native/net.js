// SPDX-License-Identifier: AGPL-3.0-only
// The network part inside the phone app (ADR 0150). A web view reaches other
// phones only through relays; the plugin CapitaNet (Rust, the same network
// code as here: crates/capita-phone-net) also finds direct ways. Between the
// two go batches of bytes that only the two Rust sides understand; nothing
// here looks into them. In a browser, or when the plugin is missing or
// broken, `line()` answers null and everything goes on over relays.
import { module } from "../chain/peers.js";

/** After a failure the relays do for this long. */
const REST = 10 * 60_000;

const plugin = () => globalThis.Capacitor?.Plugins?.CapitaNet;
const NONE = Object.freeze({ wifi: false, power: false, passing: false });

function b64(bytes) {
  let text = "";
  for (let i = 0; i < bytes.length; i += 0x8000) text += String.fromCharCode.apply(null, bytes.subarray(i, i + 0x8000));
  return btoa(text);
}
const unb64 = (text) => Uint8Array.from(atob(text), (c) => c.charCodeAt(0));

let there = null, now = null, opening = null, rested = 0, wanted = null;

/** Whether this app has the native network part. */
export async function hasNative() {
  const p = plugin();
  if (!p) return false;
  there ??= Promise.resolve().then(() => p.status()).then((s) => s?.there === true, () => false);
  return there;
}

async function open(wasm) {
  const p = plugin();
  const { NativeLine } = await wasm();
  let number = null, line = null;
  const early = [];
  const take = ({ line: from, data }) => {
    // What an older line still had to say.
    if (from !== number) return;
    if (typeof data !== "string") return line.giveUp();
    try { line.heard(unb64(data)); } catch { line.giveUp(); }
  };
  const listener = await p.addListener("data", (e) => (line ? take(e) : early.push(e)));
  try {
    number = (await p.start()).line;
    line = new NativeLine((bytes) => p.send({ line: number, data: b64(bytes) }));
  } catch (e) {
    listener.remove();
    throw e;
  }
  early.forEach(take);
  if (wanted) line.passOn(...wanted);
  return { line, close() { listener.remove(); p.stop({ line: number }).catch(() => {}); } };
}

/** The line to the native part (crates/capita-chat-wasm `NativeLine`), or null: then the relays do. (`wasm`: another module, for tests.) */
export async function line(wasm = module) {
  if (now && !now.line.isBroken()) return now.line;
  if (now) { now.close(); now = null; rest(); }
  if (Date.now() < rested || !(await hasNative())) return null;
  opening ??= open(wasm).then((l) => { now = l; }, (e) => { console.warn("no native network", e); rest(); }).finally(() => { opening = null; });
  await opening;
  return now?.line ?? null;
}

/** The native part does not do: relays for a while. */
export function rest() { rested = Date.now() + REST; }

/** How the phone is connected: { wifi (that costs nothing), power, passing (files, at this moment) }. */
export const state = () => (now && !now.line.isBroken() ? JSON.parse(now.line.state()) : NONE);

/**
 * Passes files on that lie in this phone's store for that – only while it is
 * on Wi-Fi and power, only while the app is open, and only after somebody
 * wanted it (ADR 0130). `hosts`: [{ key, relays }] that are told.
 */
export async function passOn(on, hosts) {
  wanted = on ? [true, JSON.stringify(hosts)] : null;
  const l = on ? await line() : now?.line;
  // A new line was told already; twice does no harm.
  l?.passOn(!!on, JSON.stringify(hosts ?? []));
}

/** Loads a file into that store; answers whether all of it is there. */
export async function load(file, bytes, hosts) {
  const l = await line();
  return l ? l.load(file, bytes, JSON.stringify(hosts)) : false;
}
