// SPDX-License-Identifier: AGPL-3.0-only
// The market (check.mjs; task 2.56, ADR 0182), clicked through in Chrome.
// First as it is delivered: closed, everything there to be looked at, what
// one could buy says „opens later". Then on a page of its own whose demo
// lets people play (MARKET=play, tests/play-network.mjs): looking for
// something, buying it, saying it is there, complaining; and a thing, a gift
// and files put on the shelf. The real purchase with the real module and
// ledger: runtime/src/tests/market.rs and crates/capita-market/tests.
//
// `look(person, name, blank)`: how check.mjs looks at a screen; here at those
// that are empty when somebody only opens them.
import { playNetwork } from "../phones/phone.mjs";
import { BEFORE, tools } from "./look.mjs";

const pause = (ms) => new Promise((r) => setTimeout(r, ms));
const J = JSON.stringify;

export async function market(browser, port, found, look) {
  const net = await playNetwork(port, {}, "www"), open = await playNetwork(port + 1, { MARKET: "play" }, "www");
  try {
    await closed(browser, net, found);
    const n = await through(browser, open, found, look, "en-GB") + await through(browser, open, found, look, "de-DE");
    return `the market: ${n} filled screens`;
  } finally { net.stop(); open.stop(); }
}

export async function person(browser, net, found, languages) {
  const tab = await browser.tab({ before: BEFORE, languages }), where = `the market, ${languages}`;
  const js = (source) => tab.js(source);
  const wrong = (...text) => found(where, text);
  const until = async (source, what, seconds = 15) => {
    for (const end = Date.now() + seconds * 1000; Date.now() < end; await pause(50)) if (await js(source).catch(() => false)) return true;
    throw new Error(`${where}, ${what}: not within ${seconds} s (on "${await js(`document.querySelector(".screen.on")?.dataset.screen`)}", ${J(await js(`document.querySelector(".screen.on")?.innerText.slice(0, 400)`))}, ${J(await js(`[...document.querySelectorAll('.screen.on [role="status"]')].map((e) => e.innerText).join("|")`))}, ${J(tab.errors)})`);
  };
  const at = (name) => until(`document.querySelector(".screen.on")?.dataset.screen === ${J(name)}`, `screen "${name}"`);
  const p = {
    tab, js, wrong, until, at, who: where,
    tap: (sel) => js(`document.querySelector(${J(sel)}).click()`),
    see: (sel) => js(`!!document.querySelector(${J(sel)})?.checkVisibility({ visibilityProperty: true })`),
    text: (sel) => js(`document.querySelector(${J(sel)})?.innerText ?? ""`),
    type: (sel, s) => js(`(() => { const e = document.querySelector(${J(sel)}); e.value = ${J(s)}; e.dispatchEvent(new Event("input", { bubbles: true })); e.dispatchEvent(new Event("change", { bubbles: true })); })()`),
    tick: (sel) => js(`document.querySelector(${J(sel)}).checked || document.querySelector(${J(sel)}).click()`),
    go: async (name) => { await js(`location.hash = ${J(name)}, true`); await at(name); },
    /** The offer with these words in its title, pressed in the list `sel`. */
    press: (sel, words) => js(`[...document.querySelectorAll(${J(`${sel} li button`)})].find((b) => b.innerText.includes(${J(words)})).click()`),
  };
  await tab.resize([360, 740]);
  await tab.open(net.address);
  await at("welcome");
  await p.tap('.screen.on [data-go="look"]');
  await at("age");
  await p.tap("#age-skip");
  await at("home");
  return p;
}
export async function joined(p) {
  await p.js(`location.hash = "email", true`);
  await p.at("email");
  await p.js(`document.querySelector("#email-to").value = "ada@example.org", document.querySelector("#email-send").click()`);
  await p.at("emailcode");
  await p.js(`document.querySelector("#emailcode-in").value = JSON.parse(localStorage.getItem("join.waiting")).code, document.querySelector("#emailcode-go").click()`);
  await p.at("name");
  await p.js(`document.querySelector("#name-input").value = "Ada", document.querySelector('.screen.on button[type="submit"]').click()`);
  await p.at("gift");
}
export async function verified(p) {
  await p.go("verify");
  await p.tap("#verify-ways button");
  await p.at("verified");
}

/** As it is delivered. */
async function closed(browser, net, found) {
  const p = await person(browser, net, found, "en-GB"), { tap, at, wrong, text, see, until } = p;
  await p.go("market");
  await until(`document.querySelectorAll("#market-new li").length > 3`, "the examples");
  if (!(await see("#market-closed"))) wrong("the closed market does not say that it opens later");
  if (!(await see("#market-demo"))) wrong("the examples are not called examples");
  await p.press("#market-new", "Raspberry");
  await at("offer");
  await until(`document.querySelector("#offer-buy").getAttribute("aria-disabled") === "true" || document.querySelector("#offer-buy").classList.contains("locked")`, "the grey button");
  await tap("#offer-buy");
  await at("locked");
  if (!/later/i.test(await text(".screen.on"))) wrong("a purchase in the closed market does not say that it opens later");
  // Selling: got ready before the market opens, and kept.
  await p.go("home");
  await joined(p);
  await p.go("sell");
  await tap('#sell-kinds [data-kind="thing"]');
  await until(`!document.querySelector("#sell-form").hidden`, "the form");
  await p.type("#sell-name", "Kettle, blue");
  await p.type("#sell-price", "3");
  await p.type("#sell-place", "79098 Freiburg");
  await p.tick("#sell-true");
  await tap("#sell-go");
  await at("shelf");
  await until(`document.querySelector("#shelf-drafts-list").innerText.includes("Kettle, blue")`, "the draft");
  if (await see("#shelf-publish")) wrong("something can be put on the shelf of the closed market");
  await p.js(`location.reload(), true`).catch(() => {});
  await pause(300);
  await until(`!!document.querySelector(".screen.on")`, "the app again");
  await p.go("shelf");
  await until(`document.querySelector("#shelf-drafts-list").innerText.includes("Kettle, blue")`, "the draft after a new start");
  found("the market", p.tab.errors.map((e) => `error: ${e.slice(0, 300)}`));
  await p.tab.close();
}

async function through(browser, net, found, look, languages) {
  const p = await person(browser, net, found, languages), { tap, at, wrong, text, see, until, js } = p;
  const blank = await browser.tab(), de = languages.startsWith("de");
  let seen = 0;
  const looked = async (name) => {
    seen++;
    if (!look) return;
    await js(`window.__look ??= (${tools})(), true`);
    await pause(150);
    await look(p, `${name}, filled`, blank);
  };
  await joined(p);
  await verified(p);

  // Found by words, narrowed down, opened, bought, received.
  await p.go("market");
  await until(`document.querySelectorAll("#market-new li").length > 3`, "the offers");
  await looked("market");
  await p.type("#market-words", de ? "akustische" : "raspberry");
  await tap('#market-find button[type="submit"]');
  await at("search");
  await until(`document.querySelector("#search-count").innerText !== ""`, "the answer");
  if (de && !(await text("#search-count")).includes("Nichts")) wrong("found something that is not there");
  await p.type("#search-words", "raspberry");
  await tap('#search-find button[type="submit"]');
  await until(`document.querySelectorAll("#search-list li").length === 1`, "one offer found");
  await js(`document.querySelector("#search-more").open = true`);
  await p.type("#search-words", "");
  await p.type("#search-kind", "gifts");
  await until(`document.querySelectorAll("#search-list li").length === 1 && !document.querySelector("#search-list").innerText.includes("Raspberry")`, "what is given away");
  await looked("search");
  await p.type("#search-kind", "");
  await until(`document.querySelectorAll("#search-list li").length > 5`, "everything again");
  await p.press("#search-list", "Raspberry");
  await at("offer");
  await until(`document.querySelector("#offer-title").innerText.includes("Raspberry")`, "the offer");
  await looked("offer");
  await tap("#offer-buy");
  await at("buy");
  await p.type("#buy-way", "shipping");
  await until(`!document.querySelector("#buy-post").hidden`, "the address");
  await p.type("#buy-country", "DE");
  await p.type("#buy-address", "Ada Example\nExample Street 1\n79098 Freiburg");
  await p.type("#buy-word", "Hello!");
  await until(`!document.querySelector("#buy-go").disabled`, "the button");
  if (!/12[.,]00/.test(await text("#buy-go"))) wrong(`the price with packing is not 12.00: ${await text("#buy-go")}`);
  await looked("buy");
  await tap("#buy-go");
  await at("order");
  await until(`document.querySelector("#order-title").innerText.includes("Raspberry")`, "the purchase");
  // The seller of the demo sends it.
  await js(`localStorage.setItem("market.play.sales", localStorage.getItem("market.play.sales").replace('"stage":"waiting"', '"stage":"sent"')), true`);
  await p.go("orders");
  await until(`document.querySelectorAll("#orders-list li").length === 1`, "the list of purchases");
  await looked("orders");
  await tap("#orders-list li button");
  await at("order");
  await until(`!document.querySelector("#order-main").hidden && document.querySelectorAll("#order-answers li").length === 1`, "what the buyer can do");
  await looked("order");
  await tap("#order-other");
  await at("complaint");
  await looked("complaint");
  await tap("#complaint-go");
  await pause(200);
  if (await js(`document.querySelector(".screen.on").dataset.screen`) !== "complaint") wrong("a complaint without words was taken");
  await p.type("#complaint-text", "It does not start.");
  await tap("#complaint-go");
  await at("order");
  await until(`JSON.parse(localStorage.getItem("market.play.sales"))[0].stage === "complained"`, "the complaint");

  // Given away: thanked, not bought.
  await p.go("market");
  await until(`document.querySelectorAll("#market-new li").length > 3`, "the offers again");
  await p.press("#market-new", de ? "Gläser" : "jars");
  await at("offer");
  await until(`document.querySelector("#offer-note").innerText !== ""`, "what a gift is");
  await looked("offer given away");
  await tap("#offer-buy");
  await at("amount");
  if (!/1[.,]00/.test(await text(".screen.on"))) wrong("the thanks do not begin with what would be nice");

  // A thing with a photo, on the shelf in one go; given away in one tap.
  await p.go("sell");
  await looked("sell");
  await tap('#sell-kinds [data-kind="thing"]');
  await until(`!document.querySelector("#sell-form").hidden`, "the form");
  await tap("#sell-go");
  await pause(150);
  if (!(await text("#sell-note"))) wrong("an empty form says nothing");
  await js(`(async () => {
    const c = Object.assign(document.createElement("canvas"), { width: 600, height: 400 }), x = c.getContext("2d");
    x.fillStyle = "#4a7"; x.fillRect(0, 0, 600, 400);
    const blob = await new Promise((r) => c.toBlob(r, "image/png")), d = new DataTransfer();
    d.items.add(new File([blob], "kettle.png", { type: "image/png" }));
    const i = document.querySelector("#sell-photo"); i.files = d.files; i.dispatchEvent(new Event("change", { bubbles: true }));
  })()`);
  await until(`document.querySelectorAll("#sell-photos .one").length === 1`, "the photo");
  await p.type("#sell-name", "Kettle, blue");
  await p.type("#sell-price", "3");
  await p.type("#sell-country", "DE");
  await p.type("#sell-way", "both");
  await p.type("#sell-place", "79098 Freiburg");
  await p.type("#sell-cash", "5");
  await p.tick("#sell-true");
  await looked("sell a thing");
  await tap("#sell-go");
  await at("shelf");
  await until(`document.querySelectorAll("#shelf-list li").length === 1`, "the kettle on the shelf");
  await looked("shelf");
  // Files: picked, one cent more for each, on sale.
  await p.go("upload");
  await js(`(() => { const d = new DataTransfer(); for (const n of ["one.mp3", "two.mp3", "three.mp3"]) d.items.add(new File(["x"], n, { type: "audio/mpeg" }));
    const i = document.querySelector("#upload-files"); i.files = d.files; i.dispatchEvent(new Event("change", { bubbles: true })); })()`);
  await until(`!document.querySelector("#upload-all").hidden`, "what is asked for all");
  await p.type("#upload-price", "2");
  await p.type("#upload-category", "1");
  await p.tick("#upload-step");
  await p.tick("#upload-true");
  await looked("upload");
  await tap("#upload-add");
  await until(`document.querySelectorAll("#upload-list li").length === 3`, "the files on their way");
  await looked("upload on the way");
  await tap("#upload-run");
  await until(`JSON.parse(localStorage.getItem("market.play.own")).filter((o) => o.offer.kind === "work").map((o) => o.offer.price).join() === "200,201,202"`, "the files on sale");
  await p.go("packages");
  await until(`!document.querySelector("#packages-form").hidden`, "the packages");
  await looked("packages");
  // Somebody bought the kettle.
  await js(`(() => { const own = JSON.parse(localStorage.getItem("market.play.own")).find((o) => o.offer.kind === "thing"), was = JSON.parse(localStorage.getItem("market.play.sales"));
    localStorage.setItem("market.play.sales", JSON.stringify([{ ...was[0], number: 9, order: "ab".repeat(32), item: own.offer.id, mine: "sold", stage: "waiting", offer: own.offer, amount: 600 }, ...was])); return true; })()`);
  await p.go("sales");
  await until(`document.querySelectorAll("#sales-list li").length === 1`, "the sale");
  await looked("sales");
  await tap("#sales-list li button");
  await at("order");
  await until(`!document.querySelector("#order-address-card").hidden && !document.querySelector("#order-main").hidden`, "where it goes");
  await looked("order, sold");
  // Giving the money back is asked for twice: once does nothing.
  await tap("#order-other");
  await pause(150);
  if (!(await text("#order-note")) || await js(`JSON.parse(localStorage.getItem("market.play.sales"))[0].stage`) !== "waiting") wrong("one tap gives the money back");
  await p.type("#order-text", "RR 1");
  await tap("#order-main");
  await until(`JSON.parse(localStorage.getItem("market.play.sales"))[0].stage === "sent"`, "sent");
  await p.go("shelf");
  await until(`document.querySelectorAll("#shelf-list li").length === 4`, "the whole shelf");
  await js(`[...document.querySelectorAll("#shelf-list li")].find((l) => l.innerText.includes("Kettle")).querySelectorAll(".row button")[1].click()`);
  await until(`document.querySelectorAll("#shelf-list li").length === 3`, "given away");
  if (await see("#shelf-waiting")) wrong("earnings wait that are not there");

  // What was got ready before the account comes along into it, and goes with it.
  const moved = await js(`(async () => {
    const { drafts, dropDrafts } = await import("/features/market/drafts.js");
    let who = "visitor";
    const mine = drafts(() => who);
    await mine.keep({ id: "1", at: 1, form: {}, data: [] });
    await mine.close();
    who = "ab".repeat(32);
    const before = (await mine.list()).length;
    await mine.close();
    await dropDrafts();
    return JSON.stringify([before, (await mine.list()).length]);
  })()`);
  if (moved !== "[1,0]") wrong(`drafts do not follow the account: ${moved}`);

  found(p.who, p.tab.errors.map((e) => `error: ${e.slice(0, 300)}`));
  await p.tab.close();
  await blank.close();
  return seen;
}
