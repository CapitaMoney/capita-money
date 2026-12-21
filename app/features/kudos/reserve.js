// SPDX-License-Identifier: AGPL-3.0-only
// Kudos reserved for somebody without an account (rule 38, task 2.64, ADR
// 0048): what the giver's app needs besides the chain.
// - The one-time key: 32 random bytes (the seed) make an Ed25519 key; its
//   public half names the reservation on the chain, the seed travels only in
//   the giver's own mail, after "#" in the link (the part of an address no
//   web server is sent).
// - The contact address: the app reads the site's start page and its
//   contact or imprint pages and picks the address most likely meant for
//   people. A browser may not read other sites (CORS); the phone app can.
//   Nothing found: the giver types it.
// - The mail: true words only (C109: Capita come with the verification and
//   on birthdays – no "free", no "every month", no time it takes), opened in
//   the giver's own mail program, to change and send there. The project
//   sends nothing.
import { hex, fromHex } from "../../chain/keys.js";

// ---------------------------------------------------------------- the key

/** 32 random bytes: the secret of a new reservation. */
export const newSeed = () => crypto.getRandomValues(new Uint8Array(32));

// PKCS #8 of an Ed25519 private key: this header, then the 32 bytes.
const PKCS8 = fromHex("302e020100300506032b657004220420");
const fromB64url = (s) => Uint8Array.from(atob(s.replace(/-/g, "+").replace(/_/g, "/")), (c) => c.charCodeAt(0));

/** The one-time key of `seed`: { key (32 bytes), sign(message) → 64 bytes }. */
export async function oneTime(seed) {
  if (!(seed instanceof Uint8Array) || seed.length !== 32) throw new TypeError("seed: 32 bytes");
  const der = new Uint8Array(PKCS8.length + 32);
  der.set(PKCS8);
  der.set(seed, PKCS8.length);
  const priv = await crypto.subtle.importKey("pkcs8", der, { name: "Ed25519" }, true, ["sign"]);
  const { x } = await crypto.subtle.exportKey("jwk", priv);
  return {
    key: fromB64url(x),
    sign: async (message) => new Uint8Array(await crypto.subtle.sign({ name: "Ed25519" }, priv, message)),
  };
}

// ---------------------------------------------------------------- the link

/** The link in the mail: the web app, then after "#" the seed and the network. */
export const claimLink = (web, seed, service) =>
  `${web}#kudos=${hex(seed)}&s=${encodeURIComponent(service ?? "")}`;

/** What a followed link carries: { seed (hex), service } or null. */
export function readClaimLink(hash) {
  const m = /^#kudos=([0-9a-f]{64})(?:&s=([^&]*))?$/.exec(String(hash ?? ""));
  if (!m) return null;
  let service = "";
  try { service = decodeURIComponent(m[2] ?? ""); } catch { return null; }
  return { seed: m[1], service };
}

// ---------------------------------------------------------------- whom

const MAIL = /^[^\s@<>()"]+@[^\s@<>()"]+\.[A-Za-z]{2,}$/;

/** What the giver typed: { mail } or { site } (an https address), or null. */
export function addressOf(input) {
  const text = String(input ?? "").trim().replace(/^mailto:/i, "");
  if (!text) return null;
  if (MAIL.test(text)) return { mail: text };
  if (/\s|@/.test(text)) return null;
  try {
    const u = new URL(/^https?:\/\//i.test(text) ? text : `https://${text}`);
    if (!/^https?:$/.test(u.protocol) || !u.hostname.includes(".")) return null;
    return { site: u.origin + (u.pathname === "/" ? "/" : u.pathname) };
  } catch {
    return null;
  }
}

// ---------------------------------------------------------------- the contact address

const ENTITIES = [[/&#0*64;|&#x0*40;|&commat;/gi, "@"], [/&#0*46;|&#x0*2e;|&period;/gi, "."], [/&amp;/gi, "&"]];
const NOT_PEOPLE = /(^|[._-])(no-?reply|donotreply|mailer-daemon|postmaster|abuse|privacy|datenschutz|dsb|webmaster)([._-]|@)/i;
const PREFERRED = /^(info|kontakt|contact|hello|hallo|hi|mail|office|team|post|redaktion|support)@/i;
const JUNK = /\.(png|jpe?g|gif|svg|webp|avif|css|js)$|@(\dx\.|example\.com$|domain\.com$|email\.com$|sentry|.*wixpress)/i;

/**
 * The mail addresses a page offers, the likeliest first: written as links
 * (mailto:) before plain text, addresses at the site's own domain, then
 * those for people (info@, contact@ …) before those for machines and
 * lawyers. `host` is the site's host name.
 */
export function mailsIn(html, host = "") {
  let text = String(html ?? "");
  for (const [re, to] of ENTITIES) text = text.replace(re, to);
  // Written so robots miss them: "name [at] site [dot] org".
  const plain = text
    .replace(/\s*[[({]\s*(?:at|ät)\s*[\])}]\s*/gi, "@")
    .replace(/\s*[[({]\s*(?:dot|punkt)\s*[\])}]\s*/gi, ".");
  const found = new Map();
  const add = (raw, linked) => {
    const mail = decodeURIComponent(raw.split("?")[0]).trim().toLowerCase();
    if (!MAIL.test(mail) || JUNK.test(mail)) return;
    found.set(mail, (found.get(mail) ?? 0) | (linked ? 1 : 0));
  };
  for (const m of text.matchAll(/mailto:([^"'\s>]+)/gi)) {
    try { add(m[1], true); } catch { /* not an address */ }
  }
  for (const m of plain.matchAll(/[A-Za-z0-9._%+-]+@[A-Za-z0-9.-]+\.[A-Za-z]{2,}/g)) add(m[0], false);
  const domain = String(host).toLowerCase().replace(/^www\./, "");
  const score = (mail, linked) => {
    const at = mail.split("@")[1];
    return (linked ? 8 : 0) + (domain && (at === domain || at.endsWith(`.${domain}`) || domain.endsWith(`.${at}`)) ? 4 : 0)
      + (PREFERRED.test(mail) ? 2 : 0) - (NOT_PEOPLE.test(mail) ? 16 : 0);
  };
  return [...found].sort((a, b) => score(b[0], b[1]) - score(a[0], a[1])).map(([mail]) => mail);
}

const CONTACT = /impressum|imprint|kontakt|contact|about|legal|ueber-uns|uber-uns|about-us/i;

/** Pages of the same site a page links to that may name the address: imprint, contact, about. At most 4. */
export function contactPages(html, base) {
  const pages = [];
  const origin = new URL(base).origin;
  for (const m of String(html ?? "").matchAll(/<a\b[^>]*href\s*=\s*["']([^"'#]+)["'][^>]*>([\s\S]*?)<\/a>/gi)) {
    if (!CONTACT.test(m[1]) && !CONTACT.test(m[2].replace(/<[^>]*>/g, ""))) continue;
    try {
      const u = new URL(m[1], base);
      if (u.origin === origin && !pages.includes(u.href)) pages.push(u.href);
    } catch { /* not an address */ }
    if (pages.length === 4) break;
  }
  return pages;
}

/**
 * Looks for the contact address of `site`: its start page, then the pages
 * it links to as imprint or contact, then the usual places. `get(url)`
 * answers a page's HTML or null. The likeliest address, or null.
 */
export async function findContact(site, get) {
  const base = new URL(site);
  const start = await get(base.href);
  let mails = mailsIn(start, base.hostname);
  if (mails.length && !NOT_PEOPLE.test(mails[0])) return mails[0];
  const usual = ["impressum", "imprint", "kontakt", "contact"].map((p) => new URL(`/${p}`, base).href);
  const pages = [...new Set([...contactPages(start, base.href), ...usual])].slice(0, 6);
  for (const page of pages) {
    mails = [...mails, ...mailsIn(await get(page), base.hostname)];
    const best = mailsIn(mails.map((m) => `<a href="mailto:${m}">`).join(""), base.hostname)[0];
    if (best && !NOT_PEOPLE.test(best)) return best;
  }
  return mails[0] ?? null;
}

/**
 * Reads a page of another site: in the phone app through the shell (no
 * CORS there), in a browser only if the site allows it. HTML or null.
 */
export async function getPage(url, { timeoutMs = 8000 } = {}) {
  const shell = globalThis.Capacitor?.Plugins?.CapacitorHttp;
  try {
    if (shell && globalThis.Capacitor?.getPlatform?.() !== "web") {
      const r = await shell.get({ url, connectTimeout: timeoutMs, readTimeout: timeoutMs });
      return r.status >= 200 && r.status < 300 && typeof r.data === "string" ? r.data.slice(0, 2_000_000) : null;
    }
    const r = await fetch(url, { signal: AbortSignal.timeout(timeoutMs), credentials: "omit", referrerPolicy: "no-referrer" });
    return r.ok ? (await r.text()).slice(0, 2_000_000) : null;
  } catch {
    return null;
  }
}

// ---------------------------------------------------------------- the mail

/** Cents as the screen writes them, with `decimal` between units and cents. */
export function formatCents(cents, decimal = ".") {
  const whole = String(Math.floor(cents / 100)).replace(/\B(?=(\d{3})+(?!\d))/g, " ");
  return `${whole}${decimal}${String(cents % 100).padStart(2, "0")}`;
}

/** An amount typed in units ("12", "12.5", "12,50") as cents, or null. */
export function parseCents(text) {
  const m = /^\s*(\d{1,9})(?:[.,](\d{1,2}))?\s*$/.exec(String(text ?? ""));
  if (!m) return null;
  const cents = Number(m[1]) * 100 + Number((m[2] ?? "0").padEnd(2, "0"));
  return cents > 0 ? cents : null;
}

/**
 * The mail as the app proposes it: { subject, body }. `t` translates
 * (core.words.t); `amount` and `until` are written for the screen already.
 */
export function mailText(t, { name, amount, until, link, from }) {
  const hello = name ? t("Hi {name},", { name }) : t("Hello,");
  const body = [
    hello,
    "",
    t("I like what you do, so I have set aside {amount} {units} for you as kudos.", { amount }),
    t("{app} is a research project on a basic income: every verified person gets {units}, no euros involved."),
    "",
    t("Your kudos are reserved for you until {date}. To take them, open this link and join:", { date: until }),
    link,
    "",
    from || "",
  ].join("\n").trimEnd();
  return { subject: t("Kudos for you"), body };
}

/** The address that opens the giver's own mail program with the mail. */
export const mailtoUrl = (to, { subject, body }) =>
  `mailto:${encodeURIComponent(to ?? "").replace(/%40/g, "@")}?subject=${encodeURIComponent(subject)}&body=${encodeURIComponent(body)}`;
