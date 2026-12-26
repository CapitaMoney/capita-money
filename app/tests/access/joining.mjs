// SPDX-License-Identifier: AGPL-3.0-only
// From looking around to an account (check.mjs; task 2.14, ADR 0181),
// clicked through in Chrome on a play network of its own: nothing is stored
// outside the phone while somebody looks around, everything is grey until
// there is an account, a tap on something locked leads through the e-mail
// step and back, and the years arrive one after the other.
import { playNetwork, WHO } from "../phones/phone.mjs";

const pause = (ms) => new Promise((r) => setTimeout(r, ms));
const J = JSON.stringify;

export async function joining(browser, port, found) {
  const net = await playNetwork(port, {}, "www");
  try { return await through(browser, net, found); } finally { net.stop(); }
}

async function through(browser, net, found) {
  const tab = await browser.tab({ languages: "en-GB" }), where = "joining";
  const js = (source) => tab.js(source);
  const wrong = (...text) => found(where, text);
  const until = async (source, what, seconds = 20) => {
    for (const end = Date.now() + seconds * 1000; Date.now() < end; await pause(50)) if (await js(source).catch(() => false)) return true;
    throw new Error(`joining, ${what}: not within ${seconds} s (on "${await js(`document.querySelector(".screen.on")?.dataset.screen`)}", ${J(await js(`document.querySelector(".screen.on")?.innerText.slice(0, 300)`))})`);
  };
  const at = (name) => until(`document.querySelector(".screen.on")?.dataset.screen === ${J(name)}`, `screen "${name}"`);
  const tap = (sel) => js(`document.querySelector(${J(sel)}).click()`);
  const see = (sel) => js(`!!document.querySelector(${J(sel)})?.checkVisibility({ visibilityProperty: true })`);
  const text = (sel) => js(`document.querySelector(${J(sel)})?.innerText ?? ""`);
  const grey = () => js(`getComputedStyle(document.documentElement).filter`);
  const kept = async (name) => JSON.parse((await js(`localStorage.getItem(${J(name)})`)) ?? "null");

  await net.play("mail");
  await net.play("years");
  await tab.resize([375, 812]);
  await tab.open(`${net.address}/?node=${encodeURIComponent(`${net.address}/rpc`)}&service=${encodeURIComponent(`${net.address}/svc`)}`);
  await at("network");
  await tap('#net-form button[type="submit"]');
  await until(`!!JSON.parse(localStorage.getItem("core.device") ?? "{}").audience`, "the play network");
  // Known, but nobody has an account: the first minute as everybody sees it.
  await js(`location.hash = "", location.reload(), true`).catch(() => {});
  await pause(300);
  await at("welcome");
  if (/sign-up|e-mail/i.test(await text(".screen.on"))) wrong("the first screen still speaks of sign-up or e-mail");
  await tap('.screen.on [data-go="look"]');
  await at("age");

  // The wheel: with the keyboard, and what it says follows.
  await js(`document.querySelector("#age-wheel").focus()`);
  await tab.key("PageUp");
  await until(`document.querySelector("#age-wheel").getAttribute("aria-valuenow") === "40"`, "ten years on with a key");
  await until(`document.querySelector("#age-past").innerText.includes("1 + 2 + … + 40")`, "the years behind a person of 40");
  // Tapped while the rows change their height, as when a font arrives: the
  // tapped age counts, and it is the one in the middle.
  const middle = `(() => { const w = document.querySelector("#age-wheel"), at = w.getBoundingClientRect(), on = w.querySelector(".on").getBoundingClientRect(); return Math.abs(on.top + on.height / 2 - at.top - at.height / 2) < on.height / 2; })()`;
  for (const [height, age] of [["57px", "41"], ["", "40"]]) {
    const next = age === "41" ? ".on + span" : "span:has(+ .on)";
    await js(`document.querySelector("#age-wheel ${next}").click(); for (const x of document.querySelector("#age-wheel").children) x.style.height = "${height}"; true`);
    await pause(400);
    if (await js(`document.querySelector("#age-wheel").getAttribute("aria-valuenow")`) !== age || !(await js(middle))) wrong(`the wheel lost the tapped age ${age}`);
  }
  await tap("#age-go");
  await until(`!["age", "welcome"].includes(document.querySelector(".screen.on")?.dataset.screen)`, "the first room");

  // Looking around: grey, a calm line above the rooms, nobody's key.
  await until(`getComputedStyle(document.documentElement).filter === "grayscale(1)"`, "everything grey for who looks around");
  if (!(await see("#join-line"))) wrong("no line says how to take part");
  if (await see("#bar-news")) wrong("a bell for somebody who has no news");
  if ((await kept("core.device"))?.account) wrong("an account although somebody only looks around");
  await js(`location.reload(), true`).catch(() => {});
  await pause(300);
  await until(`!!document.querySelector(".screen.on")`, "the app again");
  if ((await js(`document.querySelector(".screen.on").dataset.screen`)) === "welcome") wrong("who has looked around begins again at the first screen");
  await tap('#rooms [data-room="vote"]');
  await at("polls");
  if (!(await js(`document.querySelector("#polls-join-btn").classList.contains("locked")`))) wrong("the way into voting is not grey for who has no account");

  // Something locked: why, the address, the code, the name – and back to it.
  await tap('#rooms [data-room="money"]');
  await at("home");
  await tap('.screen.on [data-go="receive"]');
  await at("locked");
  await tap("#locked-go");
  await at("email");
  await js(`document.querySelector("#email-to").value = "ada@", document.querySelector("#email-form").noValidate = true, document.querySelector("#email-send").click()`);
  await until(`document.querySelector("#email-state").innerText.includes("not an e-mail address")`, "a word about an address that is none");
  await js(`document.querySelector("#email-to").value = "ada@example.org", document.querySelector("#email-send").click()`);
  await at("emailcode");
  // To the mail and back: the app was closed meanwhile.
  await js(`location.reload(), true`).catch(() => {});
  await pause(300);
  await until(`!!document.querySelector(".screen.on")`, "the app after the mail");
  await tap("#join-line");
  await at("emailcode");
  const code = (await kept("join.waiting")).code, other = code === "000000" ? "000001" : "000000";
  await js(`document.querySelector("#emailcode-in").value = ${J(other)}, document.querySelector("#emailcode-go").click()`);
  await until(`document.querySelector("#emailcode-state").innerText.includes("not the code")`, "a word about a wrong code");
  if ((await kept("core.device"))?.account) wrong("an account before the address was confirmed");
  await js(`document.querySelector("#emailcode-in").value = ${J(` ${code.slice(0, 3)} ${code.slice(3)} `)}, document.querySelector("#emailcode-go").click()`);
  await at("name");
  if ((await js(`JSON.stringify(localStorage)`)).includes("ada@example.org")) wrong("the address is still on the phone after it was confirmed");
  await js(`document.querySelector("#name-input").value = "Ada", document.querySelector('.screen.on button[type="submit"]').click()`);
  // Every year pays by itself here: no gift, straight on. (A reload forgets where the person wanted to go.)
  await until(`!["name", "gift"].includes(document.querySelector(".screen.on")?.dataset.screen)`, "a room after joining");
  await pause(1400);
  if ((await grey()) === "grayscale(1)") wrong("still grey with an account");
  if (await see("#join-line")) wrong("the line to take part is still there with an account");
  await until(`!!JSON.parse(localStorage.getItem("core.device") ?? "{}").opened`, "the account on the play network", 60);

  // The years: three have come due since the verification, one screen for each.
  await net.play("verify?born=1990-05-17&ago=22", await js(WHO));
  await js(`location.hash = "home", location.reload(), true`).catch(() => {});
  await pause(300);
  await until(`!!document.querySelector(".screen.on")`, "the app after the verification");
  for (const [n, cents] of [[1, "1"], [2, "2"], [3, "3"]]) {
    await until(`document.querySelector('.screen.on[data-screen="year"] #year-title')?.innerText.includes(${J(`${n}`)})`, `the screen of year ${n}`);
    if (!(await text("#year-cents")).startsWith(cents)) wrong(`year ${n} brings ${await text("#year-cents")}`);
    await tap("#year-go");
  }
  await at("home");
  found(where, tab.errors.map((e) => `error: ${e.split("\n")[0]}`));
  await tab.close();
  return "joined on a network with e-mail and years";
}
