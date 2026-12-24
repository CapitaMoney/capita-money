#!/usr/bin/env node
// SPDX-License-Identifier: AGPL-3.0-only
// The shop button in a real WooCommerce (task 2.63, ADR 0091): a shop in
// Docker on this computer, a buyer in Chrome, a made-up node of the ledger.
// Both ways WooCommerce keeps orders (a shop each, side by side), both
// checkouts, the mails.
//
//   node integrations/wordpress/tests/woocommerce/check.mjs [tables|posts] [--keep] [--shots DIR]
//
//   --keep    leaves the shops running at http://localhost:8793 (tables) and
//             :8794 (posts), owner / only-for-this-test; `docker compose
//             -p capita-shop-test-tables down -v` ends one
//   --again   takes the shops --keep left, and leaves them
//   --shots   pictures of the pages
//   WORDPRESS=php8.1-apache WOOCOMMERCE=8.3.1 SHA256=… : other versions
//
// Needs Docker, Chrome, Node 22. Loads once: three official Docker images,
// and WooCommerce from wordpress.org (kept in ~/.cache/capita-shop-test).
import { spawn } from "node:child_process";
import { createHash } from "node:crypto";
import { existsSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { homedir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import assert from "node:assert/strict";
import { chrome } from "../../../../app/tests/access/chrome.mjs";

const here = fileURLToPath(new URL(".", import.meta.url));
const again = process.argv.includes("--again");
const keep = again || process.argv.includes("--keep");
const shots = process.argv.includes("--shots") ? process.argv[process.argv.indexOf("--shots") + 1] : null;
const version = process.env.WOOCOMMERCE ?? "11.4.1";
const SHA = process.env.SHA256 ?? (process.env.WOOCOMMERCE ? null : "6070f03b539574e8f74e1fecbe46f310f8319bdc5b75e67f2c080c1f0834b478");
const WAYS = ["tables", "posts"]; // orders in tables of their own, or as posts
const at = WAYS.find((w) => process.argv.includes(w));
const port = 8793 + WAYS.indexOf(at);
const SHOP = `http://localhost:${port}`;

// ------------------------------------------------------------ the shop
const cache = join(homedir(), ".cache", "capita-shop-test");
const zip = join(cache, `woocommerce.${version}.zip`);
if (!existsSync(zip)) {
  mkdirSync(cache, { recursive: true });
  const r = await fetch(`https://downloads.wordpress.org/plugin/woocommerce.${version}.zip`);
  assert.ok(r.ok, `WooCommerce ${version}: ${r.status}`);
  writeFileSync(zip, Buffer.from(await r.arrayBuffer()));
}
const sum = createHash("sha256").update(readFileSync(zip)).digest("hex");
if (SHA) assert.equal(sum, SHA, "WooCommerce is not the file this test knows");

if (!at) {
  const run = (w) => new Promise((done) => {
    const child = spawn(process.execPath, [fileURLToPath(import.meta.url), w, ...process.argv.slice(2)], { stdio: ["ignore", "pipe", "inherit"] });
    child.stdout.on("data", (d) => process.stdout.write(String(d).replace(/^(?=.)/gm, `${w}: `)));
    child.once("exit", done);
  });
  const ends = await Promise.all(WAYS.map(run));
  process.exit(ends.every((c) => c === 0) ? 0 : 1);
}

const env = { ...process.env, WOOCOMMERCE_ZIP: zip, PORT: String(port), COMPOSE_PROJECT_NAME: `capita-shop-test-${at}` };
const run = (program, ...a) => new Promise((done, no) => {
  const child = spawn(program, a, { cwd: here, env, stdio: ["ignore", "pipe", "pipe"] });
  let out = "", err = "";
  child.stdout.on("data", (d) => { out += d; });
  child.stderr.on("data", (d) => { err += d; });
  child.once("exit", (code) => (code === 0 ? done(out) : no(new Error(`${program} ${a.join(" ")}\n${err.slice(-2000)}${out.slice(-500)}`))));
});
const docker = (...a) => run("nice", "-n", "10", "docker", "compose", ...a);
const wp = (...a) => run("docker", "compose", "exec", "-T", "wp", "wp", ...a);
/** `wp` while the shop is set up: it may ask wordpress.org. */
const load = (...a) => run("docker", "compose", "exec", "-T", "-e", "SHOP_MAY_LOAD=1", "wp", "wp", ...a);
/** shop.php's answer: its last line. */
const shop = async (...a) => JSON.parse((await wp("eval-file", "/test/shop.php", ...a.map(String))).trim().split("\n").at(-1));

let count = 0;
const ok = (what) => { count++; console.log(`  ✔ ${what}`); };
const wait = (ms) => new Promise((r) => setTimeout(r, ms));

if (!again) await docker("down", "-v", "--remove-orphans");
console.log(`WooCommerce ${version} …`);
await docker("up", "-d", "--wait");
let browser = null;
try {
  if (!again) {
    await load("core", "install", `--url=${SHOP}`, "--title=Ewas Laden & Söhne", "--admin_user=owner", "--admin_password=only-for-this-test", "--admin_email=owner@shop.test", "--skip-email");
    await load("plugin", "install", "/test/woocommerce.zip", "--activate");
    // Twice: the first command after WooCommerce came is sent to its welcome
    // page and ends there, without a word.
    await wp("plugin", "activate", "shop-button");
    await wp("plugin", "activate", "shop-button");
    await wp("plugin", "is-active", "shop-button"); // or this fails
    await shop("set-up", at === "tables" ? "yes" : "no");
  }
  const goods = await shop("goods");
  console.log(`WordPress ${(await wp("core", "version")).trim()}, WooCommerce ${(await wp("plugin", "get", "woocommerce", "--field=version")).trim()}, products ${JSON.stringify(goods)}`);

  browser = await chrome();
  /** A buyer of their own: nothing shared with the one before. */
  const buyer = async () => {
    const tab = await browser.tab({ size: [1100, 900] });
    tab.until = async (expression, what, seconds = 30) => {
      for (const end = Date.now() + seconds * 1000; Date.now() < end; await wait(150)) {
        const got = await tab.js(expression).catch(() => null); // between two pages
        if (got) return got;
      }
      await photo(tab, `missing-${count}`);
      throw new Error(`${what}\n${await tab.js("location.href + '\\n' + document.body.innerText.slice(0, 1500)")}`);
    };
    tab.go = async (url) => {
      await tab.open(url);
      await tab.until(`location.href.startsWith(${JSON.stringify(url.split("?")[0])}) && document.readyState === "complete"`, `no page at ${url}`);
    };
    return tab;
  };
  const photo = async (tab, name) => {
    if (!shots) return;
    mkdirSync(shots, { recursive: true });
    writeFileSync(join(shots, `${name}.png`), Buffer.from(await tab.picture(true), "base64"));
  };
  /** Types as a person does: the page's own scripts hear it. */
  const type = (tab, id, value) => tab.js(`(() => {
    const el = document.getElementById(${JSON.stringify(id)});
    if (!el) return false;
    const proto = el.tagName === "SELECT" ? HTMLSelectElement : HTMLInputElement;
    Object.getOwnPropertyDescriptor(proto.prototype, "value").set.call(el, ${JSON.stringify(value)});
    el.dispatchEvent(new Event("input", { bubbles: true }));
    el.dispatchEvent(new Event("change", { bubbles: true }));
    el.dispatchEvent(new Event("focusout", { bubbles: true }));
    return true;
  })()`);
  const put = (tab, id, more = "") => tab.go(`${SHOP}/cart/?add-to-cart=${id}${more}`);
  const who = { email: "buyer@shop.test", first: "Bea", last: "Käufer", street: "Weg 1", zip: "10115", city: "Berlin" };

  /** The checkout made of blocks: from the cart to the order. Answers the order's number. */
  async function blocks(tab, name) {
    await tab.go(`${SHOP}/checkout/`);
    await tab.until(`!!document.querySelector("#email")`, "no block checkout");
    await tab.until(`!!document.querySelector('input[name="radio-control-wc-payment-method-options"][value="capita_shop"]')`, "the block checkout does not offer the app");
    await type(tab, "email", who.email);
    // Virtual goods: the billing form is what the page asks for.
    for (const [field, value] of [["first_name", who.first], ["last_name", who.last], ["address_1", who.street], ["postcode", who.zip], ["city", who.city]]) {
      await type(tab, `billing-${field}`, value);
    }
    await tab.js(`document.querySelector('input[name="radio-control-wc-payment-method-options"][value="capita_shop"]').click()`);
    await photo(tab, `${name}-checkout`);
    await wait(800); // the page tells the shop the address
    await tab.until(`!document.querySelector(".wc-block-components-checkout-place-order-button").disabled`, "the button to order stays off");
    await tab.js(`document.querySelector(".wc-block-components-checkout-place-order-button").click()`);
    return ordered(tab, name);
  }
  /** The checkout of before: a form. */
  async function classic(tab, name) {
    await tab.go(`${SHOP}/old-checkout/`);
    await tab.until(`!!document.querySelector("#payment_method_capita_shop")`, "the old checkout does not offer the app");
    for (const [field, value] of [["first_name", who.first], ["last_name", who.last], ["address_1", who.street], ["postcode", who.zip], ["city", who.city], ["phone", "030123456"], ["email", who.email]]) {
      await type(tab, `billing_${field}`, value);
    }
    await wait(500);
    await tab.until(`!document.querySelector(".blockUI")`, "the old checkout stays busy");
    await tab.js(`document.querySelector("#payment_method_capita_shop").click(); document.querySelector("#place_order").click()`);
    return ordered(tab, name);
  }
  async function ordered(tab, name) {
    await tab.until(`/order-received/.test(location.href) && !!document.querySelector(".capita-shop-qr svg")`, "no page with the code after ordering", 40);
    await photo(tab, `${name}-code`);
    return Number(/order-received\/(\d+)/.exec(await tab.js("location.href"))[1]);
  }
  /** What the code on the page asks for. */
  async function code(tab) {
    const links = await tab.js(`[...document.querySelectorAll(".capita-shop-qr")].map((e) => e.dataset.link)`);
    assert.equal(links.length, 1, "one code on the page");
    const inner = new URL(links[0]).searchParams.get("order");
    assert.ok(inner.startsWith("capita:order?"), inner);
    return Object.fromEntries(new URLSearchParams(inner.slice("capita:order?".length)));
  }
  let number = 300;
  const pay = async (q, stage = "waiting", { n = ++number, cents = q.c, days = 0 } = {}) => { await shop("pay", n, q.o, q.i, cents, q.d, stage, days); return n; };
  const fetched = async (url) => { const r = await fetch(url, { redirect: "manual" }); return { status: r.status, text: await r.text() }; };

  await shop("mails");
  // ---------------------------------------- the block checkout, a download
  let tab = await buyer();
  await put(tab, goods.song);
  let id = await blocks(tab, `${at}-blocks`);
  let s = await shop("state", id);
  assert.equal(s.tables, at === "tables");
  assert.equal(s.status, "on-hold");
  let q = await code(tab);
  assert.deepEqual([q.a, q.c, q.d, q.r, q.n, q.o], ["0b".repeat(32), "500", "digital", String(id), "Ewas Laden & Söhne", s.refs[0]]);
  ok("block checkout: ordered, the page shows the code with amount, order and shop");

  let mails = await shop("mails");
  assert.ok(mails.some((m) => m.to === who.email), "the buyer gets a mail");
  assert.ok(!mails.some((m) => /download_file=/.test(m.text)), "no download before it is paid");
  ok(`mails after ordering: ${mails.map((m) => m.subject).join(" | ")}`);

  let sale = await pay(q);
  await tab.until(`!document.querySelector(".capita-shop-state") && !!document.querySelector(".capita-shop")`, "the open page does not see the payment", 40);
  await photo(tab, `${at}-paid`);
  s = await shop("state", id);
  assert.deepEqual([s.sale, s.stage, s.may_load, s.files.length], [String(sale), "waiting", false, 0]);
  assert.ok(["processing", "completed"].includes(s.status), s.status);
  mails = await shop("mails");
  assert.ok(!mails.some((m) => /download_file=/.test(m.text)), "paid, but the buyer can still take it back: no download in the mails");
  ok(`paid on the ledger: the page sees it by itself, the order is ${s.status}, the download stays closed`);

  await pay(q, "sent", { n: sale });
  await shop("clock");
  s = await shop("state", id);
  assert.deepEqual([s.stage, s.may_load, s.files.length], ["sent", true, 1]);
  assert.ok(Math.abs(s.expires[0] - (Date.now() / 1000 + 3 * 86400)) < 90000, `the days count from now: ${s.expires[0]}`);
  mails = (await shop("mails")).filter((m) => m.to === who.email);
  const link = mails.map((m) => /href="([^"]*download_file=[^"]*)"/.exec(m.text)?.[1]).find(Boolean)?.replaceAll("&amp;", "&").replaceAll("&#038;", "&");
  assert.ok(link, `a mail with the link: ${mails.map((m) => m.subject)}`);
  const file = await fetched(link);
  assert.deepEqual([file.status, file.text], [200, "la la la"]);
  ok(`sent: the mail „${mails.map((m) => m.subject).join(" | ")}" brings the link, and the link the file`);

  // ---------------------------------------- the owner's page of the order
  const owner = await buyer();
  await owner.go(`${SHOP}/wp-login.php`);
  await owner.js(`document.querySelector("#user_login").value = "owner"; document.querySelector("#user_pass").value = "only-for-this-test"; document.querySelector("#wp-submit").click()`);
  await owner.until(`/wp-admin/.test(location.href) && document.readyState === "complete"`, "the owner cannot log in");
  await owner.go(s.edit);
  await owner.until(`!!document.querySelector("#order_data .capita-shop-qr svg")`, "the owner sees no code at the order");
  assert.equal((await code(owner)).o, q.o);
  await photo(owner, `${at}-owner`);
  ok("the owner sees the same code on the order's page");
  await pay(q, "paid", { n: sale });
  await shop("clock");
  assert.equal((await shop("state", id)).stage, "paid");
  await tab.close();

  // ---------------------------------------- the old checkout; a stranger takes the number
  tab = await buyer();
  await put(tab, goods.song);
  await put(tab, goods.talk, "&quantity=2");
  id = await classic(tab, `${at}-classic`);
  q = await code(tab);
  assert.equal(q.c, "2000");
  const strange = await pay(q, "waiting", { cents: 1 });
  await tab.until(`document.querySelector(".capita-shop-qr")?.dataset.link.includes(${JSON.stringify(q.o)}) === false`, "the page keeps a code somebody else took", 40);
  const second = await code(tab);
  s = await shop("state", id);
  assert.deepEqual([s.sale, s.status, s.refs.length, second.o], ["", "on-hold", 2, s.refs[1]]);
  ok("old checkout: ordered; a stranger's cent under its number brings the buyer a new code");
  sale = await pay(second);
  await tab.until(`!document.querySelector(".capita-shop-state")`, "the second code is not seen as paid", 40);
  s = await shop("state", id);
  assert.deepEqual([s.sale, s.stage], [String(sale), "waiting"]);
  await owner.go(s.edit);
  await owner.until(`document.querySelectorAll("#order_data .capita-shop-qr svg").length === 2`, "the owner needs two codes: the sale, and the stranger's payment");
  ok("paid under the second code; the owner sees both");
  await pay(second, "refunded", { n: sale });
  await shop("clock");
  s = await shop("state", id);
  assert.deepEqual([s.status, s.stage, s.may_load], ["refunded", "refunded", false]);
  ok("given back on the ledger: the order is refunded");
  await shop("mails");
  await tab.close();
  await owner.close();

  // ---------------------------------------- variations; a payment after cancelling; nobody has the page open
  tab = await buyer();
  await put(tab, goods.lesson, `&variation_id=${goods.long}&attribute_length=long`);
  id = await blocks(tab, `${at}-lesson`);
  q = await code(tab);
  assert.equal(q.c, "600");
  await tab.go(`${SHOP}/shop/`);
  await shop("status", id, "cancelled");
  sale = await pay(q);
  await shop("clock");
  s = await shop("state", id);
  assert.deepEqual([s.status, s.sale], ["on-hold", String(sale)]);
  ok("a product with variations; paid after the order was cancelled: it waits for a person");
  await tab.close();

  // ---------------------------------------- not offered where it cannot work
  for (const [what, thing] of [["without a price in Givens", goods.plain], ["that are sent", goods.mug]]) {
    tab = await buyer();
    await put(tab, thing);
    await tab.go(`${SHOP}/checkout/`);
    await tab.until(`!!document.querySelector("#email")`, "no block checkout");
    await wait(1500);
    assert.equal(await tab.js(`!!document.querySelector('input[value="capita_shop"]')`), false);
    await tab.go(`${SHOP}/old-checkout/`);
    assert.equal(await tab.js(`!!document.querySelector("#payment_method_capita_shop")`), false);
    ok(`goods ${what}: not offered in either checkout`);
    await tab.close();
  }

  const errors = await shop("errors");
  assert.deepEqual(errors, [], "PHP has nothing to say about the plugin");
  ok("no PHP warning or error from the plugin");
  console.log(`${count} checks passed`);
} finally {
  if (browser) await browser.stop();
  if (!keep) await docker("down", "-v");
}
