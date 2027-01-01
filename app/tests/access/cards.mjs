// SPDX-License-Identifier: AGPL-3.0-only
// Cards with a PIN and people without a document (check.mjs; task 2.9, ADR
// 0195), clicked through in Chrome: a helper's phone, to whose back a card
// made of software is laid (tests/soft-card.mjs), on a page of its own whose
// rules have both open (CARDS=open, tests/play-network.mjs). The real cards'
// commands: tests/card.test.mjs; the ledger: runtime/src/tests/cards.rs.
import { playNetwork } from "../phones/phone.mjs";
import { joined, person } from "./market.mjs";
import { tools } from "./look.mjs";

const J = JSON.stringify, PIN = "271828";
/** What a phone's shell brings, and a camera that sees the code `__code`. */
const SHELL = `(async () => {
  const { softCard, softReader } = await import("/tests/soft-card.mjs");
  window.__cards = [softCard(), softCard()];
  window.__lie = null;
  window.Capacitor = { getPlatform: () => "android", Plugins: {
    CapitaCard: softReader(async () => { await new Promise((r) => setTimeout(r, 150)); return window.__lie; }),
    CapitaPhone: {}, CapitaChip: { status: async () => ({ nfc: true, enabled: true }), cancel: async () => {} },
  } };
  const canvas = Object.assign(document.createElement("canvas"), { width: 64, height: 64 });
  const g = canvas.getContext("2d");
  let n = 0;
  setInterval(() => { g.fillStyle = n++ % 2 ? "#111" : "#222"; g.fillRect(0, 0, 64, 64); }, 100); // a picture that never changes never arrives
  Object.defineProperty(navigator, "mediaDevices", { configurable: true, value: { getUserMedia: async () => canvas.captureStream(5) } });
  window.BarcodeDetector = class { static async getSupportedFormats() { return ["qr_code"]; } async detect() { return window.__code ? [{ rawValue: window.__code }] : []; } };
  return true;
})()`;

export async function cardsAndWords(browser, port, found, look) {
  const net = await playNetwork(port, { CARDS: "open" }, "www");
  try {
    const n = await through(browser, net, found, look, "en-GB") + await through(browser, net, found, look, "de-DE");
    return `cards: ${n} screens`;
  } finally { net.stop(); }
}

async function through(browser, net, found, look, languages) {
  const p = await person(browser, net, found, languages), { tab, tap, at, wrong, text, see, type, until, js } = p;
  p.who = `a card, ${languages}`;
  const blank = look && (await browser.tab());
  let seen = 0;
  const looked = async (name) => { if (look) { await js(`window.__look = (${tools})()`); await look(p, name, blank); await at(name.split(" ")[0]); } seen++; };
  await joined(p);
  await p.go("network");
  await js(`document.querySelector("#net-node").value = location.origin + "/rpc", document.querySelector("#net-service").value = location.origin + "/svc", document.querySelector('#net-form button[type="submit"]').click()`);
  await until(`!!JSON.parse(localStorage.getItem("core.device") ?? "{}").opened`, "the account on the play network", 40);
  // Only now: the key of this phone is the browser's own.
  await js(SHELL);
  const lay = (n) => js(`window.__lie = ${n === null ? null : `__cards[${n}]`}, true`);
  const pin = async (one, two) => { await type("#pin-one", one); if (two) await type("#pin-two", two); await tap('#pin-form button[type="submit"]'); };
  const says = (sel, want, what) => until(`document.querySelector(${J(sel)}).innerText.includes(${J(want)})`, what);
  const en = languages.startsWith("en");

  // ---- a new card
  await p.go("helper");
  await until(`!document.querySelector("#card-new").disabled`, "a helper may set up cards");
  await looked("helper with cards");
  await lay(0);
  await tap("#card-read");
  await says("#helper-card-note", en ? "new" : "neu", "the card is new");
  await tap("#card-new");
  await at("card-pin");
  await looked("card-pin for a new card");
  await pin(PIN, "271829");
  await says("#pin-say", en ? "not the same" : "verschieden", "two different PINs");
  if (await js(`document.querySelector("#pin-one").value + document.querySelector("#pin-two").value`)) wrong("a PIN stays in its field");
  await pin("123456", "123456");
  await says("#pin-say", en ? "easy to guess" : "leicht zu erraten", "a weak PIN");
  await pin(PIN, PIN);
  await until(`!document.querySelector("#pin-hold").hidden`, "hold the card");
  await at("card");
  await looked("card not verified");
  const who = await js(`(async () => { const { accountOf, hex } = await import("/chain/keys.js"); const { withCard } = await import("/native/card.js"); return hex(accountOf(await withCard("openpgp", (c) => c.key()))); })()`);

  // ---- verified and paid: what it holds, and a payment
  await net.play("verify?born=1950-05-17", who);
  await net.play("pay?cents=4200", who);
  const again = async () => { await p.go("helper"); await until(`!document.querySelector("#card-read").disabled`, "the button"); await tap("#card-read"); await at("card"); };
  await again();
  if (!/\d/.test(await text("#card-cents"))) wrong("the card does not say what it holds");
  const before = await text("#card-cents");
  await looked("card verified");
  await tap("#card-ways button");
  await at("card-pay");
  await looked("card-pay with nobody yet");
  await tap('#card-pay-form button[type="submit"]');
  await at("card-pay"); // nobody and nothing yet
  await js(`fetch("/play/code").then((r) => r.text()).then((c) => { window.__code = c.trim(); return true; })`);
  await tap("#card-pay-scan");
  await until(`document.querySelector(".screen.on").dataset.screen === "card-pay" && document.querySelector("#card-pay-who").innerText === "Ben"`, "the receiver");
  await type("#card-pay-amount", "7.50");
  await tap('#card-pay-form button[type="submit"]');
  await at("card-pin");
  if (!/7[.,]50/.test(await text("#pin-amount")) || !(await text("#pin-what")).includes("Ben")) wrong("amount and receiver do not stand above the PIN");
  await looked("card-pin for a payment");
  await pin("000000");
  await says("#pin-say", en ? "not the PIN" : "nicht die PIN", "a wrong PIN");
  await lay(1);
  await pin(PIN);
  await until(`document.querySelector("#pin-hold").hidden`, "another card is refused");
  await lay(0);
  await pin(PIN);
  await at("card");
  await until(`document.querySelector("#card-cents").innerText !== ${J(before)}`, "the payment went out");
  const empty = async (when) => { if (await js(`document.querySelector("#pin-one").value + document.querySelector("#pin-two").value`)) wrong(`a PIN stays in its field ${when}`); };
  await empty("after a payment");

  // ---- the ledger counted something since the card was read: nothing twice
  await net.play("turn", who);
  await js(`document.querySelectorAll("#card-ways button")[1].click()`);
  await at("card-pin");
  await pin(PIN);
  await says("#toast", en ? "dealt with this already" : "schon erledigt", "the network is past it");
  await at("card");
  await empty("after a fault");

  // ---- somebody without a document
  await lay(1);
  await p.go("helper");
  await until(`!document.querySelector("#card-new").disabled`, "the button");
  await tap("#card-new");
  await at("card-pin");
  await pin(PIN, PIN);
  await at("card");
  await js(`[...document.querySelectorAll("#card-ways button")].at(-1).click()`);
  await at("vouched");
  await until(`document.querySelector("#vouched-qr svg")`, "the code for the others");
  await until(`/0/.test(document.querySelector("#vouched-words").innerText)`, "no word yet");
  if (!(await js(`document.querySelector("#vouched-film").disabled`))) wrong("films without anybody's word");
  await looked("vouched without words");
  const other = await js(`(async () => { const { accountOf, hex } = await import("/chain/keys.js"); const { withCard } = await import("/native/card.js"); return hex(accountOf(await withCard("openpgp", (c) => c.key()))); })()`);
  await net.play("words", other);
  await until(`!document.querySelector("#vouched-film").disabled`, "enough words", 20);
  await type("#vouched-born", "1950-01-02");
  await p.tick("#vouched-yes");
  await tap("#vouched-film");
  await at("check");
  await until(`!document.querySelector("#check-again").hidden`, "this service films nobody");
  await tap("#check-again");
  await at("vouched");

  // ---- who knows the person scans the code
  await js(`window.__code = "capita:vouch?a=" + "9".repeat(64) + "&s=" + encodeURIComponent(location.origin + "/svc/"), true`);
  await p.go("helper");
  await tap("#helper-scan");
  await at("vouch");
  await looked("vouch for somebody");
  await tap("#vouch-yes");
  await at("home");
  if (!(await see(".screen.on"))) wrong("nothing is open");
  found(p.who, tab.errors.map((e) => `error: ${e.split("\n").slice(0, 2).join(" ")}`));
  await tab.close();
  await blank?.close();
  return seen;
}
