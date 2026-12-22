// SPDX-License-Identifier: AGPL-3.0-only
// The market (task 2.56, ADR 0090): the engine without a screen. The
// interface concept (task 2.1) decides what the screens look like; they then
// stand here and call `engine` (market.js). Until then the feature is not on
// features/list.js, and `market.open` of the rules is off: the app neither
// loads nor shows any of this.
import { market } from "./market.js";

export const manifest = Object.freeze({
  id: "market",
  title: "Market",
  screens: [],
  entries: [],
  settings: [],
  parts: [],
  rules: ["market"],
  uses: [
    "store", "device.current", "device.keyRaw", "device.read", "device.under", "device.prove", "device.act",
    "device.waitFor", "device.serviceInfo", "device.onForget",
  ],
  styles: [],
});

export const html = "";

/** For the screens to come. */
export let engine = null;

export function install(core) {
  const { store, device: D } = core;
  engine = market({ D, store });
  D.onForget(() => engine.leave());
  return { render: {} };
}
