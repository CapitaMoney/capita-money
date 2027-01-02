// SPDX-License-Identifier: AGPL-3.0-only
// The shell itself (check.mjs; task 2.90, ADR 0180), clicked through in
// Chrome: the bar leads to every room, a tap on something grey says why and
// brings the person back afterwards, the card and the bell show the news,
// a door changes the first sentence and the first screen, and a wide screen
// shows the list beside the open item.
const pause = (ms) => new Promise((r) => setTimeout(r, ms));
const J = JSON.stringify;

export async function rooms(browser, net, found) {
  const tab = await browser.tab({ languages: "en-GB" }), where = "the rooms";
  const js = (source) => tab.js(source);
  const wrong = (...text) => found(where, text);
  const until = async (source, what, seconds = 15) => {
    for (const end = Date.now() + seconds * 1000; Date.now() < end; await pause(50)) if (await js(source).catch(() => false)) return true;
    wrong(`${what}: not within ${seconds} s (on "${await js(`document.querySelector(".screen.on")?.dataset.screen`)}")`);
    return false;
  };
  const at = (name) => until(`document.querySelector(".screen.on")?.dataset.screen === ${J(name)}`, `screen "${name}"`);
  const visible = (sel) => `!!document.querySelector(${J(sel)})?.checkVisibility({ visibilityProperty: true })`;
  const see = (sel) => js(visible(sel));
  /** What comes a moment later on a busy computer: a fault only if it never does. */
  const comes = (sel, what) => until(visible(sel), what);
  const tap = async (sel) => { if (await until(`!!document.querySelector(${J(sel)})`, `"${sel}"`)) await js(`document.querySelector(${J(sel)}).click()`); };
  const text = (sel) => js(`document.querySelector(${J(sel)})?.innerText ?? ""`);

  // A link of a website: its door stands on the first screen, and the address is clean again.
  await tab.resize([375, 812]);
  await tab.open(`${net.address}/?door=research`);
  await at("welcome");
  if (!(await text("#welcome-lead")).includes("Read the numbers yourself")) wrong("the door of the link does not say its sentence");
  if ((await js("location.search")) !== "") wrong("the door stays in the address");
  if (await see("#rooms")) wrong("the bar is there before there is an account");
  await tap('.screen.on [data-go="look"]');
  await at("age");
  if (await see("#rooms")) wrong("the bar is there before the first room");
  await tap("#age-skip");
  await at("home");
  // Joining is joining.mjs; here it is only the way to an account.
  await tap("#join-line");
  await at("email");
  await js(`document.querySelector("#email-to").value = "ada@example.org", document.querySelector("#email-send").click()`);
  await at("emailcode");
  await js(`document.querySelector("#emailcode-in").value = JSON.parse(localStorage.getItem("join.waiting")).code, document.querySelector("#emailcode-go").click()`);
  await at("name");
  await js(`document.querySelector("#name-input").value = "Ada", document.querySelector('.screen.on button[type="submit"]').click()`);
  await at("gift");
  if (await see("#rooms")) wrong("the bar is there while the gift arrives");
  // The demo has nothing to count and nobody to talk to: a new person lands on Money.
  await tap(".screen.on .btn.primary");
  await at("home");

  // Every place of the bar leads to its room and is marked there.
  const places = await js(`[...document.querySelectorAll("#places button")].map((b) => [b.dataset.room, b.dataset.go])`);
  if (places.length !== 5) wrong(`${places.length} rooms instead of 5`);
  for (const [id, front] of places) {
    await tap(`#rooms [data-room="${id}"]`);
    await at(front);
    const marked = await js(`[...document.querySelectorAll("#rooms [aria-current]")].map((b) => b.dataset.room).join()`);
    if (marked !== id) wrong(`in "${id}" the bar marks "${marked}"`);
    if (await see("#bar-back")) wrong(`the front of "${id}" has an arrow back`);
  }

  // One card, and the bell shows the same news.
  await tap('#rooms [data-room="money"]');
  await at("home");
  await until(`document.querySelector("#card")?.dataset.note === "wallet.step"`, "the card with the next step");
  if ((await js(`document.querySelectorAll('.screen.on .note:not([hidden])').length`)) !== 1) wrong("more than one card on Money");
  await tap("#bar-news");
  await at("news");
  if (!(await see('#news-list [data-note="wallet.step"]'))) wrong("the news do not show what the card shows");

  // Somebody waits: that goes before the next step, and "Not now" gives the card back.
  await js(`localStorage.setItem("kudos.waiting", JSON.stringify({ name: "Ben <b>", account: "42".repeat(32) })), location.hash = "home", location.reload(), true`).catch(() => {});
  await pause(300);
  await until(`document.querySelector("#card")?.dataset.note === "kudos.button"`, "the card with the kudos button somebody followed");
  if (!(await text("#card")).includes("Ben <b>")) wrong("a name on the card is not shown as it is written");
  if (await see("#news-count")) wrong("the bell counts what stands on the card before the person's eyes");
  await js(`document.querySelectorAll("#card button")[1].click()`);
  await until(`document.querySelector("#card")?.dataset.note === "wallet.step"`, "the card after Not now");

  // Grey: a tap says why, the step is done, and the person is back where they were.
  await tap('#rooms [data-room="money"]');
  await at("home");
  if (!(await js(`document.querySelector('.screen.on [data-go="send"]').classList.contains("locked")`))) wrong("Send is not grey before the verification");
  await tap('.screen.on [data-go="send"]');
  await at("locked");
  await tap("#locked-go");
  await at("verify");
  await tap("#verify-ways button"); // the demo verifies at a tap
  await at("verified");
  await tap(".screen.on .btn.primary");
  await at("home");
  if (await see(".screen.on .locked")) wrong("something on Money is still grey after the verification");
  // Nothing left to do: the tour has the card now (ADR 0184), and goes for good with one tap.
  await until(`document.querySelector("#card")?.dataset.note === "tour.next"`, "the card of the tour after the verification");
  await js(`document.querySelectorAll("#card button")[2].click()`);
  await until(`document.querySelector("#card").hidden`, "the card of the tour gone for good");
  await tap('.screen.on [data-go="send"]');
  await at("send");

  // Another way in: everything stays, the first screen changes.
  await js(`location.hash = "door"`);
  await until(`document.querySelectorAll("#door-list button").length === 3`, "the doors that are open");
  await tap("#door-list button");
  await at("home");

  // Wide: the list stays beside the open item; the front screen alone has nothing beside it.
  await tab.resize([1280, 800]);
  await js(`location.hash = "history"`);
  await at("history");
  const box = (sel) => js(`(({ left, right, top, width }) => ({ left, right, top, width }))(document.querySelector(${J(sel)}).getBoundingClientRect())`);
  if (await comes('.screen.beside[data-screen="home"]', "the list beside the open item on a wide screen")) {
    const [bar, list, item] = [await box("#rooms"), await box(".screen.beside"), await box(".screen.on")];
    if (!(bar.right <= list.left && list.right <= item.left)) wrong("bar, list and open item do not stand side by side");
  }
  await tap('.screen.beside [data-go="receive"]');
  await at("receive");
  await tap('#rooms [data-room="you"]');
  await at("you");
  if (await see(".screen.beside")) wrong("a front screen has something beside it");
  await tap('.screen.on [data-go="settings"]');
  await at("settings");
  await comes('.screen.beside[data-screen="you"]', "You beside the settings");
  await tab.resize([375, 812]);
  if (await see(".screen.beside")) wrong("two screens on a phone");

  // A door that is closed, or that nobody knows, is the standard one.
  await tab.open(`${net.address}/?door=revolution`);
  await at("home");
  if ((await js("location.search")) !== "") wrong("a closed door stays in the address");
  found(where, tab.errors.map((e) => `error: ${e.split("\n")[0]}`));
  await tab.close();
  return "the rooms clicked through";
}
