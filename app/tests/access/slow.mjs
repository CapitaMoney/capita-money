// SPDX-License-Identifier: AGPL-3.0-only
// A slow phone on a weak network (check.mjs): how long until the first
// screen, whether there is something to read until then, and what people see
// when the network goes away.

/** Every answer takes this long (a village on the edge of 3G), and the phone reckons four times slower. */
const LATENCY = 400, SLOWER = 4;
/** At most this many answers one after the other until the first screen, and some room for a busy machine. */
const MOST_MS = 9000;
const pause = (ms) => new Promise((r) => setTimeout(r, ms));
const lag = (tab, latency, offline = false) => tab.to("Network.emulateNetworkConditions", { offline, latency, downloadThroughput: -1, uploadThroughput: -1 });
const until = async (check, seconds) => { for (const end = Date.now() + seconds * 1000; Date.now() < end;) { if (await check().catch(() => false)) return true; await pause(50); } return false; };
const screen = `document.querySelector(".screen.on")?.dataset.screen`;

export async function slow(browser, net, found) {
  const tab = await browser.tab({ languages: "de-DE" });
  await tab.to("Network.setCacheDisabled", { cacheDisabled: true });
  await lag(tab, LATENCY);
  await tab.to("Emulation.setCPUThrottlingRate", { rate: SLOWER });
  const start = performance.now();
  tab.open(net.address);
  const words = await until(() => tab.js(`!!document.body?.innerText.replace(/SysTr|[^\\p{L}]/gu, "").length`), 30);
  const first = performance.now() - start;
  const there = await until(() => tab.js(`${screen} === "welcome"`), 60);
  const all = performance.now() - start;
  if (!words || first > 4500) found("slow network", [`nothing to read for ${Math.round(first)} ms`]);
  if (!there || all > MOST_MS) found("slow network", [`the first screen takes ${Math.round(all)} ms at ${LATENCY} ms an answer (at most ${MOST_MS})`]);
  await tab.to("Emulation.setCPUThrottlingRate", { rate: 1 });

  // A part that never arrives: words and a button, not an empty sheet.
  await tab.to("Network.setBlockedURLs", { urls: ["*/core/device.js"] });
  await lag(tab, 0);
  await tab.open(net.address);
  const helped = await until(() => tab.js(`!!document.querySelector("#opening button")?.checkVisibility()`), 15);
  if (!helped) found("a part of the app does not arrive", ["an empty sheet, no way to try again"]);
  await tab.to("Network.setBlockedURLs", { urls: [] });
  await tab.close();
  return `first words after ${Math.round(first)} ms, first screen after ${Math.round(all)} ms on a slow network`;
}

/** The network goes away while the app is open: every screen still says something and nothing breaks. */
export async function gone(p, names, found) {
  const { tab } = p, before = tab.errors.length;
  await lag(tab, 0, true);
  for (const name of names) {
    await tab.js(`location.hash = "home", window.dispatchEvent(new HashChangeEvent("hashchange")), true`);
    await tab.js(`location.hash = ${JSON.stringify(name)}`);
    await pause(150);
    const text = await tab.js(`document.querySelector(".screen.on")?.innerText ?? ""`);
    if (!text.trim() || /\bundefined\b|\bNaN\b|\[object |Failed to fetch/.test(text)) found(`${name} (${p.who}, no network)`, [`says nothing or nonsense without a network`]);
  }
  await lag(tab, 0);
  found(`${p.who}, no network`, tab.errors.splice(before).map((e) => `error: ${e.split("\n")[0]}`));
}
