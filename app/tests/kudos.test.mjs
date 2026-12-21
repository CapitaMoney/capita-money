// SPDX-License-Identifier: AGPL-3.0-only
// Kudos (rule 38, task 2.38): a kudos button's link carries the payment code
// and reads back as whom to give to; a kudos payment is written as kudos,
// never as a sale.
import { test } from "node:test";
import assert from "node:assert/strict";
import * as D from "../core/device.js";
import * as L from "../features/wallet/logic.js";
import { WORDS } from "../core/words.js";
import { kudosLink, named } from "../features/kudos/index.js";

const mine = "cd".repeat(32);
function onNetwork(service) {
  const kept = { node: "http://node:9944", service, account: mine, key: { kind: "ed25519" } };
  Object.defineProperty(globalThis, "localStorage", { configurable: true, value: { getItem: () => JSON.stringify(kept), setItem() {}, removeItem() {} } });
  D.load();
}

test("a kudos link leads to the web app and names the account and the name", () => {
  onNetwork("http://service:8787/");
  const link = kudosLink(WORDS.web, D.payCode("Ewa's Blog & Co"));
  assert.ok(link.startsWith(`${WORDS.web}?give=`));
  const u = new URL(link);
  assert.deepEqual(named(u.search, D.readCode), { name: "Ewa's Blog & Co", account: mine, sameService: true });
});

test("no kudos link, a wrong code or an amount-less blank name: nothing or 'Someone'", () => {
  onNetwork("http://service:8787/");
  assert.equal(named("", D.readCode), null);
  assert.equal(named("?node=x", D.readCode), null);
  assert.equal(named(`?give=${encodeURIComponent("capita:link?b=" + "0".repeat(32))}`, D.readCode), null);
  assert.equal(named("?give=https%3A%2F%2Fexample.org", D.readCode), null);
  assert.equal(named(new URL(kudosLink(WORDS.web, D.payCode(""))).search, D.readCode).name, "Someone");
  assert.equal(named(new URL(kudosLink(WORDS.web, D.payCode("x".repeat(200)))).search, D.readCode).name.length, 60);
});

test("a kudos button of another network is told apart", () => {
  onNetwork("http://service:8787/");
  const link = kudosLink(WORDS.web, D.payCode("Ben"));
  onNetwork("http://other:1/");
  assert.equal(named(new URL(link).search, D.readCode).sameService, false);
});

test("kudos in the history say kudos, a plain payment stays a payment", () => {
  let s = L.receive(L.newAccount("Dana", 1), "Anna", 500, 1);
  s = L.send(s, "Ewa", 100, 2, "kudos");
  s = L.send(s, "Ben", 100, 3);
  s = L.send(s, "Cem", 100, 4, "anything else");
  assert.deepEqual(s.history.slice(-3).map((h) => h.kind), ["kudos", "out", "out"]);
  assert.equal(L.describe(s.history.at(-3)), "Kudos to Ewa");
  assert.equal(L.describe({ kind: "kudos" }), "Kudos to someone");
});

// ---------------------------------------------------------------- reserved kudos (task 2.64, ADR 0048)
import { readFileSync } from "node:fs";
import { at, reserve, claim, claimMessage, decodeOpen, decodeGiver, PALLET } from "../features/kudos/chain.js";
import { RULES } from "../features/kudos/rules.js";
import {
  oneTime, claimLink, readClaimLink, addressOf, mailsIn, contactPages, findContact,
  parseCents, formatCents, mailText, mailtoUrl,
} from "../features/kudos/reserve.js";
import { standing, manifest } from "../features/kudos/index.js";
import { hex, fromHex } from "../chain/keys.js";

const here = (p) => new URL(p, import.meta.url);
const vectors = JSON.parse(readFileSync(here("../features/kudos/vectors.json"), "utf8"));
const raw = (h) => fromHex(h.slice(2));

test("the rule the app reads is that of rules/alpha.toml and of the runtime", () => {
  const toml = readFileSync(here("../../rules/alpha.toml"), "utf8");
  const days = Number(toml.match(/\[kudos\.reserve_for\]\nvalue = "(\d+) days"/)[1]);
  assert.equal(RULES.reserveForDays, days);
  assert.equal(vectors.reserveForSecs, days * 86400);
  assert.equal(vectors.pallet, PALLET);
  assert.deepEqual(manifest.rules, ["kudos"]);
});

test("a giver's list and the giver under a key are found and read as the runtime wrote them", () => {
  assert.equal("0x" + hex(at.open(raw(vectors.giver))), vectors.open.key);
  const view = vectors.open.view.map((v) => ({ key: v.key.slice(2), cents: v.cents, until: v.until }));
  assert.deepEqual(decodeOpen(raw(vectors.open.bytes)), view);
  assert.deepEqual(decodeOpen(null), []);
  assert.equal("0x" + hex(at.giverOf(raw(vectors.open.view[0].key))), vectors.giverOf.key);
  assert.equal(decodeGiver(raw(vectors.giverOf.bytes)), vectors.giver.slice(2));
  assert.equal(decodeGiver(null), null);
  assert.throws(() => decodeOpen(raw(vectors.open.bytes).slice(0, -1)), /not the bytes/);
});

test("the one-time key of a seed is the runtime's, and its claim signature is the one the chain checks", async () => {
  const v = vectors.open.view[0];
  const one = await oneTime(raw(v.seed));
  assert.equal(hex(one.key), v.key.slice(2));
  const message = claimMessage(one.key, raw(vectors.receiver));
  assert.equal("0x" + hex(message), vectors.claim.message);
  // Ed25519 signs deterministically: the same bytes as the runtime's.
  assert.equal("0x" + hex(await one.sign(message)), vectors.claim.signature);
});

test("the calls are laid out as the runtime decodes them", () => {
  const key = new Uint8Array(32).fill(1);
  assert.deepEqual([...reserve(key, 1250).slice(0, 2)], [28, 0]);
  assert.equal(reserve(key, 1250).length, 2 + 32 + 8);
  assert.equal(claim(key, new Uint8Array(64)).length, 2 + 32 + 64);
  assert.throws(() => reserve(key, 0), /amount/);
  assert.throws(() => claim(key, new Uint8Array(63)), /signature/);
});

test("the link carries the secret after # and reads back; anything else is no link", () => {
  const seed = new Uint8Array(32).fill(0xab);
  const link = claimLink("https://systr.app/", seed, "https://service.example/");
  const u = new URL(link);
  assert.equal(u.search, "");
  assert.deepEqual(readClaimLink(u.hash), { seed: "ab".repeat(32), service: "https://service.example/" });
  assert.equal(readClaimLink("#home"), null);
  assert.equal(readClaimLink("#kudos=abc"), null);
  assert.equal(readClaimLink(""), null);
});

test("what the giver types: a site or a mail address", () => {
  assert.deepEqual(addressOf("taler.net"), { site: "https://taler.net/" });
  assert.deepEqual(addressOf("https://www.example.org/blog"), { site: "https://www.example.org/blog" });
  assert.deepEqual(addressOf("mailto:info@example.org"), { mail: "info@example.org" });
  assert.equal(addressOf("not a site"), null);
  assert.equal(addressOf("localhost"), null);
  assert.equal(addressOf(""), null);
});

test("the contact address: links before text, the site's own domain, people before machines", () => {
  const page = `
    <p>Webmaster: webmaster@ewa.blog · support at other.net</p>
    <a href="mailto:privacy@ewa.blog">Privacy</a>
    <p>Kontakt: info [at] ewa [dot] blog</p>
    <img src="logo@2x.png"> <a href="mailto:hello@ewa.blog?subject=Hi">Write us</a>`;
  assert.deepEqual(mailsIn(page, "www.ewa.blog").slice(0, 2), ["hello@ewa.blog", "info@ewa.blog"]);
  assert.ok(!mailsIn(page, "ewa.blog").includes("logo@2x.png"));
  assert.deepEqual(mailsIn("an&#64;ewa&#46;blog", "ewa.blog"), ["an@ewa.blog"]);
  assert.deepEqual(contactPages(`<a href="/impressum">Impressum</a><a href="https://x.org/contact">C</a><a href="/blog">Kontakt</a>`, "https://ewa.blog/"),
    ["https://ewa.blog/impressum", "https://ewa.blog/blog"]);
});

test("the contact address is looked for on the start page, then on imprint and contact pages", async () => {
  const pages = {
    "https://ewa.blog/": `<a href="/impressum">Impressum</a>`,
    "https://ewa.blog/impressum": `<p>E-Mail: kontakt@ewa.blog</p>`,
  };
  const asked = [];
  const get = async (url) => { asked.push(url); return pages[url] ?? null; };
  assert.equal(await findContact("https://ewa.blog/", get), "kontakt@ewa.blog");
  assert.deepEqual(asked, ["https://ewa.blog/", "https://ewa.blog/impressum"]);
  assert.equal(await findContact("https://nothing.org/", async () => null), null);
});

test("amounts typed and written", () => {
  assert.equal(parseCents("12"), 1200);
  assert.equal(parseCents("12,5"), 1250);
  assert.equal(parseCents("0.05"), 5);
  assert.equal(parseCents("0"), null);
  assert.equal(parseCents("1.234"), null);
  assert.equal(formatCents(123456, ","), "1 234,56");
});

test("the mail says only what is true and opens in the giver's own mail program", () => {
  const t = (text, vars) => WORDS && text.replace(/\{(\w+)\}/g, (all, k) => (vars && k in vars ? vars[k] : all));
  const { subject, body } = mailText(t, { name: "Ewa", amount: "5.00", until: "1 April 2027", link: "https://systr.app/#kudos=ab", from: "Dana" });
  assert.equal(subject, "Kudos for you");
  assert.match(body, /^Hi Ewa,/);
  assert.match(body, /https:\/\/systr\.app\/#kudos=ab/);
  assert.match(body, /1 April 2027/);
  assert.doesNotMatch(body, /free|every month|minutes/i);
  assert.match(mailText(t, { amount: "1.00", until: "x", link: "l" }).body, /^Hello,/);
  const url = mailtoUrl("info@ewa.blog", { subject, body: "a b\nc&d" });
  assert.equal(url, "mailto:info@ewa.blog?subject=Kudos%20for%20you&body=a%20b%0Ac%26d");
});

test("where a reservation stands: waiting, taken, or back with the giver", () => {
  const open = [{ key: "aa", cents: 100, until: 1000 }];
  assert.equal(standing({ key: "aa", until: 1000 }, open, 999), "waiting");
  assert.equal(standing({ key: "aa", until: 1000 }, open, 1000), "ended");
  assert.equal(standing({ key: "bb", until: 1000 }, open, 500), "claimed");
  assert.equal(standing({ key: "bb", until: 1000 }, [], 2000), "ended");
  assert.equal(standing({ key: "bb", until: 1000, state: "claimed" }, [], 2000), "claimed");
});
