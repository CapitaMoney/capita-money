// SPDX-License-Identifier: AGPL-3.0-only
// The front desk of an identity service (ADR 0056), from the app's side: the
// check is made now, judged when the service's computer is on again. The
// desk – ordinary webspace – gives a signed ticket and the steps, and takes
// one packet that only the identity service can open: no picture, and the
// desk sees no name and no account. The answer comes back sealed for this
// phone alone.
//
// What must not come from the desk is the key packets are sealed to: the
// identity service signs its whole word (`GET /v1/info`), and
// core/device.js checks that against the key the ledger lists.
import { b64, unb64 } from "./phone.js";

const enc = new TextEncoder();
const dec = new TextDecoder();
const none = new Uint8Array(0);
export const hex = (b) => Array.from(b, (x) => x.toString(16).padStart(2, "0")).join("");
export const unhex = (t) => Uint8Array.from(String(t).match(/../g) ?? [], (x) => parseInt(x, 16));
const join = (...parts) => {
  const all = new Uint8Array(parts.reduce((n, p) => n + p.length, 0));
  let at = 0;
  for (const p of parts) { all.set(p, at); at += p.length; }
  return all;
};
const two = (n) => Uint8Array.of(n >> 8, n & 255);

// ---------------------------------------------------------------- HPKE (RFC 9180)
// Base mode, one message: DHKEM(P-256, HKDF-SHA256), HKDF-SHA256,
// AES-256-GCM. The curve, HMAC and AES are the browser's; only the order of
// things is written here. Checked against hpke-rs
// (services/issuer/tests/desk.rs, tests/desk-vectors.json).
const KEM = join(enc.encode("KEM"), two(0x0010));
const SUITE = join(enc.encode("HPKE"), two(0x0010), two(0x0001), two(0x0002));

async function hmac(key, data) {
  // An empty HMAC key is not allowed here; 32 zero bytes are the same key.
  const k = await crypto.subtle.importKey("raw", key.length ? key : new Uint8Array(32), { name: "HMAC", hash: "SHA-256" }, false, ["sign"]);
  return new Uint8Array(await crypto.subtle.sign("HMAC", k, data));
}
const extract = (suite, salt, label, ikm) => hmac(salt, join(enc.encode("HPKE-v1"), suite, enc.encode(label), ikm));
/** At most 32 bytes: one block of HKDF. */
const expand = async (suite, prk, label, info, n) =>
  (await hmac(prk, join(two(n), enc.encode("HPKE-v1"), suite, enc.encode(label), info, Uint8Array.of(1)))).slice(0, n);

/**
 * Seals `plain` to the P-256 key `to` (65 bytes). Answers { packet, key }:
 * the encapsulated key and the sealed text in one, and the 32 bytes exported
 * under `label`, which the receiver gets as well. `pair`: a fixed one-time
 * key, for the test vector only.
 */
export async function seal(to, info, aad, plain, label, pair) {
  const curve = { name: "ECDH", namedCurve: "P-256" };
  const once = pair ?? await crypto.subtle.generateKey(curve, true, ["deriveBits"]);
  const theirs = await crypto.subtle.importKey("raw", to, curve, false, []);
  const mine = new Uint8Array(await crypto.subtle.exportKey("raw", once.publicKey));
  const dh = new Uint8Array(await crypto.subtle.deriveBits({ name: "ECDH", public: theirs }, once.privateKey, 256));
  const shared = await expand(KEM, await extract(KEM, none, "eae_prk", dh), "shared_secret", join(mine, to), 32);
  const context = join(
    Uint8Array.of(0),
    await extract(SUITE, none, "psk_id_hash", none),
    await extract(SUITE, none, "info_hash", info),
  );
  const secret = await extract(SUITE, shared, "secret", none);
  const key = await crypto.subtle.importKey("raw", await expand(SUITE, secret, "key", context, 32), "AES-GCM", false, ["encrypt"]);
  const iv = await expand(SUITE, secret, "base_nonce", context, 12);
  const exporter = await expand(SUITE, secret, "exp", context, 32);
  const sealed = new Uint8Array(await crypto.subtle.encrypt({ name: "AES-GCM", iv, additionalData: aad }, key, plain));
  return { packet: join(mine, sealed), key: await expand(SUITE, exporter, "sec", label, 32) };
}

// ---------------------------------------------------------------- the packet and its answer

const PACKET = enc.encode("capita/desk/packet/v1");
const ANSWER = enc.encode("capita/desk/answer/v1");
/** Packets are filled up to a multiple of this: the length does not tell the document. */
const BLOCK = 4096;

/** What the ticket is for, without naming it: SHA-256 over 32 random bytes and the request. */
export const askHash = async (blind, ask) =>
  hex(new Uint8Array(await crypto.subtle.digest("SHA-256", enc.encode(`capita/desk/ask/v1\n${blind}\n${ask}`))));

/**
 * The sealed packet: { sealed (base64), key (hex, opens the answer) }. The
 * text of the ticket is bound in: under another ticket it does not open.
 */
export async function packet(to, ticket, inside, pair) {
  const text = enc.encode(JSON.stringify(inside));
  const full = new Uint8Array(Math.ceil(text.length / BLOCK) * BLOCK).fill(32);
  full.set(text);
  const { packet: sealed, key } = await seal(unhex(to), PACKET, enc.encode(ticket), full, ANSWER, pair);
  return { sealed: b64(sealed), key: hex(key) };
}

/** Opens the answer: { status, body } as the identity service would have answered at once. */
export async function openAnswer(key, session, sealed) {
  const bytes = unb64(sealed);
  const k = await crypto.subtle.importKey("raw", unhex(key), "AES-GCM", false, ["decrypt"]);
  const plain = await crypto.subtle.decrypt(
    { name: "AES-GCM", iv: bytes.slice(0, 12), additionalData: enc.encode(session) }, k, bytes.slice(12));
  return JSON.parse(dec.decode(plain));
}

// ---------------------------------------------------------------- the word of the identity service

/** Checks the word a desk hands on: signed by one of the service's `keys` on the ledger. Answers it. */
export async function readWord(info, keys) {
  const { text, signature } = info?.signed ?? {};
  for (const raw of typeof text === "string" && /^[0-9a-f]{128}$/.test(signature ?? "") ? keys : []) {
    const key = await crypto.subtle.importKey("raw", raw, { name: "Ed25519" }, false, ["verify"]);
    if (await crypto.subtle.verify({ name: "Ed25519" }, key, unhex(signature), enc.encode(`capita/desk/word/v1\n${text}`))) {
      const word = JSON.parse(text);
      if (word.queue?.until * 1000 > Date.now()) return word;
    }
  }
  return null;
}

/**
 * The outcome of the face check by the service's own rule values, so that a
 * weak try is repeated at once and not found out hours later. The identity
 * service decides again.
 */
export const faceHolds = (m, rules) =>
  !m.fault && m.likeness >= rules.samePerson && (!rules.blink || m.blinkSeen === true)
  && (rules.depthMin == null || m.depth >= rules.depthMin);
