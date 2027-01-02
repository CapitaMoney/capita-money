// SPDX-License-Identifier: AGPL-3.0-only
// Cases (check.mjs; task 2.97, ADR 0196), clicked through in Chrome on a page
// of its own whose rules let others decide (CASES=open, MARKET=play,
// tests/play-network.mjs): the made-up cases of the demo, and a complaint
// that becomes one. The ledger and the sealed words: tests/cases.test.mjs,
// runtime/src/tests/deciders.rs, crates/capita-market/tests/hearing.rs.
import { playNetwork } from "../phones/phone.mjs";
import { joined, person } from "./market.mjs";
import { tools } from "./look.mjs";

const J = JSON.stringify;

export async function cases(browser, port, found, look) {
  const net = await playNetwork(port, { CASES: "open", MARKET: "play" }, "www");
  try {
    const n = await through(browser, net, found, look, "en-GB") + await through(browser, net, found, look, "de-DE");
    return `cases: ${n} screens`;
  } finally { net.stop(); }
}

async function through(browser, net, found, look, languages) {
  const p = await person(browser, net, found, languages), { tab, tap, at, wrong, text, see, type, until, js } = p;
  p.who = `cases, ${languages}`;
  const blank = look && (await browser.tab()), en = languages.startsWith("en");
  let seen = 0;
  const looked = async (name) => { if (look) { await js(`window.__look = (${tools})()`); await look(p, name, blank); await at(name.split(" ")[0]); } seen++; };
  await joined(p);

  // ---- drawn: News says so, both sides are read, and an answer is given
  await p.go("news");
  await until(`document.querySelector('.screen.on').innerText.includes(${J(en ? "You were drawn" : "Sie wurden ausgelost")})`, "the news");
  await p.go("you");
  await until(`[...document.querySelectorAll('.screen.on li')].some((l) => l.innerText.includes(${J(en ? "Cases" : "Streitfälle")}))`, "the row in You");
  await p.go("cases");
  await until(`document.querySelectorAll("#cases-duty li").length === 1 && document.querySelectorAll("#cases-own li").length === 1`, "both lists");
  await looked("cases");
  await tap("#cases-duty button");
  await at("case");
  await until(`!document.querySelector("#case-ready").hidden`, "the key that is missing");
  if (await see("#case-answer")) wrong("who has not read anything can answer");
  await looked("case without the key");
  await tap("#case-ready-go");
  await until(`document.querySelectorAll("#case-words h3").length === 2 && !document.querySelector("#case-answer").hidden`, "both sides");
  if (await see("#case-say")) wrong("who decides is asked for a side");
  if (/Ada/.test(await text("#case-words"))) wrong("somebody is named");
  await looked("case to decide");
  await tap("#case-answer-go");
  await at("case"); // no answer chosen
  await tap('input[name="case-answer"][value="1"]');
  await tap("#case-answer-go");
  await at("cases");
  await until(`document.querySelector("#cases-duty-box").hidden && document.querySelectorAll("#cases-past li").length === 1`, "it is decided");
  await looked("cases decided");

  // ---- one's own
  await tap("#cases-own button");
  await at("case");
  await until(`!document.querySelector("#case-say").hidden`, "the own side");
  if (await see("#case-answer")) wrong("who quarrels can decide");
  await looked("case with the own side missing");
  await type("#case-text", "I packed it well.");
  await tap("#case-say-go");
  await until(`document.querySelector("#case-say").hidden && document.querySelector("#case-words").innerText.includes("I packed it well.")`, "the own words");
  if (await js(`document.querySelector("#case-text").value`)) wrong("the words stay in their field");
  await looked("case with both sides");

  // ---- a complaint becomes a case
  const sale = { order: "ab".repeat(32), number: 77, item: "cd".repeat(32), seller: "ef".repeat(32), amount: 600, delivery: "shipping", mine: "bought", stage: "complained", bought: 1_800_000_000, due: 1_900_000_000, offer: null };
  await js(`localStorage.setItem("market.play.sales", ${J(J([sale]))}), true`);
  await p.go("orders");
  await until(`document.querySelectorAll("#orders-list li").length === 1`, "the purchase");
  await tap("#orders-list button");
  await at("order");
  await until(`!document.querySelector("#order-case").hidden`, "the button that lets others decide");
  await looked("order with a complaint");
  await tap("#order-case");
  await at("case");
  await until(`!document.querySelector("#case-say").hidden`, "what is wrong");
  await looked("case not opened yet");
  await type("#case-text", "It never came.");
  await tap("#case-say-go");
  await until(`document.querySelector("#case-say").hidden`, "it is open");
  await p.go("cases");
  await until(`document.querySelectorAll("#cases-own li").length === 2`, "the new case");
  // ---- on the board: what was reported, and the way to a decision
  await js(`localStorage.setItem("cases.demo", JSON.stringify({ ...JSON.parse(localStorage.getItem("cases.demo")), board: true })), true`);
  await p.go("news");
  await until(`document.querySelector('.screen.on').innerText.includes(${J(en ? "2 things were reported to the board" : "Dem Vorstand wurden 2 Dinge gemeldet")})`, "the news for the board");
  await p.go("cases");
  await until(`document.querySelectorAll("#cases-reported li").length === 2`, "the reports");
  await looked("cases with reports");
  await tap("#cases-reported li:nth-child(2) button");
  await at("reported");
  if (await see("#reported-case")) wrong("a room can be put to the vote");
  await looked("reported room");
  await tap("#reported-done");
  await at("cases");
  await until(`document.querySelectorAll("#cases-reported li").length === 1`, "one report less");
  await tap("#cases-reported button");
  await at("reported");
  await looked("reported offer");
  await tap("#reported-case");
  await at("case");
  await until(`!document.querySelector("#case-say").hidden && !!document.querySelector("#case-text").value`, "the words of the report are there to go on with");
  await looked("case about a reported offer");
  found(p.who, tab.errors.map((e) => `error: ${e.split("\n").slice(0, 2).join(" ")}`));
  await tab.close();
  await blank?.close();
  return seen;
}
