// SPDX-License-Identifier: AGPL-3.0-only
// A play network for the money screens (ADR 0027): the app, a stand-in for
// the node and a stand-in for the identity service, on one address. For
// trying the screens on a computer that has no chain – NOT a chain: it
// checks no signature and keeps everything in memory. The values it serves
// are laid out as the runtime lays them out (the rules are the bytes of
// `state-vectors.json`); what the real chain does is tested in
// `chain-smoke.mjs`. Money follows the payout schedule (rule 4 v0.41, ADR
// 0036): no Capita before the verification, the welcome gift with it, and
// birthdays paid from the uncovered room – which only sales make.
//
//   node tests/play-network.mjs [port] [folder]      (from app/, default port 8000, folder: `www` = the built app)
//
// Then open the address it prints. Besides the app:
//   /play/verify?born=1990-05-17&ago=3   the newest account is verified, as if `ago` days ago
//   /play/pay?cents=250                  somebody pays the newest account (bought Capita: in circulation)
//   /play/sell?cents=66500               members sold each other this much (market revenue, no money moves)
//   …&who=<account>                      that account instead of the newest (tests/phones: several phones, one network)
//   /play/name?name=Ada+Example&who=…    a signed name card for the chat (hex; tests/phones/chat.mjs)
//   /play/petitions                      the network has the petition door open (ADR 0131), with a poll and three petitions
//   /play/mail                           the identity service confirms e-mail addresses from now on (ADR 0181); the code comes with the answer, no mail is sent
//   /play/years                          every year of life pays once (ADR 0120): before the first account
//   /play/code                           the payment code of "Ben", an account that can be paid
//   /play/turn?who=…                     that account did something elsewhere: what was signed for its next action counts no more
//   /play/words?who=…                    a helper and two others give their word for that account (ADR 0195; only with CARDS=open)

import { createServer } from "node:http";
import { createHash, generateKeyPairSync, sign } from "node:crypto";
import { readFile } from "node:fs/promises";
import { readFileSync } from "node:fs";
import { extname, join, normalize } from "node:path";
import { fileURLToPath } from "node:url";
import * as K from "../chain/keys.js";
import * as C from "../chain/calls.js";
import { twox64, twox128 } from "../chain/xxhash.js";
import * as M from "../features/wallet/money.js";
import * as S from "../features/statistics/chain.js";
import * as V from "../features/voting/chain.js";
import { ageAt } from "../features/wallet/logic.js";
import { at as familyAt } from "../features/helper/chain.js";

const port = Number(process.argv[2] ?? 8000);
const root = join(fileURLToPath(new URL(".", import.meta.url)), "..", process.argv[3] ?? ".");
const origin = `http://localhost:${port}`;
const GENESIS = "0x" + "c0".repeat(32);
const ruleVectors = JSON.parse(readFileSync(new URL("./state-vectors.json", import.meta.url), "utf8")).rules;
const versionBytes = ruleVectors.versions.map(K.fromHex);
let rules = versionBytes.map(C.decodeVersion);
/** The rules with the years of life on and the age ladder: the two bytes that say so, found by reading them. */
function yearsOn() {
  const put = (i, value, right) => {
    const bytes = versionBytes[i];
    for (let k = 0; k < bytes.length; k++) {
      const was = bytes[k];
      bytes[k] = value;
      try {
        const [now, before] = [C.decodeVersion(bytes), rules[i]].map((v) => structuredClone(v));
        if (right(now)) {
          now.issuance.years.on = before.issuance.years.on = true;
          now.issuance.policy.payout = before.issuance.policy.payout = "age-ladder";
          if (JSON.stringify(now, String) === JSON.stringify(before, String)) return;
        }
      } catch { /* not that byte */ }
      bytes[k] = was;
    }
    throw new Error("the rules have another form than this knows");
  };
  versionBytes.forEach((_, i) => { put(i, 1, (v) => v.issuance.years.on); put(i, 2, (v) => v.issuance.policy.payout === "age-ladder"); });
  rules = versionBytes.map(C.decodeVersion);
}
const yearsAre = () => rules.at(-1).issuance.years.on;
const secs = () => Math.floor(Date.now() / 1000);
const DAY = 86400;

// ---------------------------------------------------------------- the ledger, in memory
const accounts = new Map(); // account hex -> state
const storage = new Map(); // address hex -> () => bytes or null
let newest = null;

const u64 = (n) => { const b = new Uint8Array(8); new DataView(b.buffer).setBigUint64(0, BigInt(n), true); return b; };
const u32 = (n) => { const b = new Uint8Array(4); new DataView(b.buffer).setUint32(0, n, true); return b; };
const zero = (n) => new Uint8Array(n);
const some = (bytes) => (bytes ? K.concat(Uint8Array.of(1), bytes) : Uint8Array.of(0));

/** One bit for every year of life that was paid. */
const yearBits = (paid) => { const b = new Uint8Array(16); for (const y of paid) b[y >> 3] |= 1 << (y & 7); return b; };

/** `AccountState` as the runtime stores it (read by `decodeAccount`). */
function accountBytes(a) {
  const [y, m, d] = a.born ? a.born.split("-").map(Number) : [];
  return K.concat(
    a.id, some(a.person ? a.id : null), Uint8Array.of(0), u64(a.openedAt), zero(2 + 8),
    Uint8Array.of(a.level), some(a.levelUntil === null ? null : u64(a.levelUntil)), Uint8Array.of(0),
    some(a.born ? Uint8Array.of(y & 255, y >> 8, m, d) : null), Uint8Array.of(a.welcomed ? 1 : 0),
    Uint8Array.of(0), zero(16 + 8), // no new-member hold (ADR 0044): the gift comes at once
    zero(8 + 16 + 8), u64(a.paidUntil), u64(a.paidUntil), zero(8 + 8), zero(8 + 8), Uint8Array.of(0),
    zero(8 + 8 + 8), u64(a.moves), zero(8),
    Uint8Array.of(0), yearBits(a.years.paid), some(a.years.until === null ? null : Uint8Array.of(a.years.until, 0)), u64(a.years.since), zero(8 + 8), // the years of life (ADR 0120, 0195)
  );
}

// ---------------------------------------------------------------- the live numbers (ADR 0036)
// As `capita_core::issuance::schedule::live_numbers`, for today: the room
// that sales leave over all Capita issued, shared by the age weights of the
// members. A young record keeps the payout ceiling at its start.
let sales = []; // { at (seconds), cents }
let circulation = 0; // every Capita issued: welcome gifts, birthdays, bought

function today() {
  const now = secs();
  const issuance = M.rulesAt(rules, now).issuance;
  const members = [...accounts.values()].filter((a) => a.welcomed);
  const weight = members.reduce((sum, a) => sum + M.ageWeight(issuance, ageAt(a.born, now * 1000)), 0);
  const expected = [...accounts.values()].filter((a) => !a.welcomed && now - a.openedAt < 365 * DAY).length;
  const total = members.length ? weight + Math.floor((weight * expected) / members.length) : 0;
  const revenue = sales.filter((s) => now - s.at < 365 * DAY).reduce((sum, s) => sum + s.cents, 0);
  const room = Math.max(0, Math.floor((revenue * 1e6) / issuance.backingTargetPpm) - circulation);
  const raw = total ? Math.floor((room * 1e6) / total) : 0;
  const baseline = raw - (raw % issuance.stepCents);
  const ceiling = issuance.holdDays <= 1
    ? Math.min(Math.max(baseline, issuance.ceilingStartCents), issuance.ceilingMaxCents)
    : issuance.ceilingStartCents;
  return { verifiedMembers: members.length, expectedNewMembers: expected, revenueCents: revenue, circulationCents: circulation,
    roomCents: room, totalAgeWeight: total, baselineCents: baseline, ceilingCents: ceiling, change: { kind: "same", cents: 0 },
    doseStepCents: issuance.policy.payout === "age-ladder" ? issuance.dose.startCents : null };
}

/** `LiveNumbers` as the runtime stores it (read by `decodeDay`). */
const dayBytes = (n) => K.concat(u64(n.verifiedMembers), u64(n.expectedNewMembers), u64(n.revenueCents), u64(n.circulationCents),
  u64(n.roomCents), u64(n.totalAgeWeight), u64(n.baselineCents), u64(n.ceilingCents), Uint8Array.of(0),
  ...(n.doseStepCents === null ? [Uint8Array.of(0)] : [Uint8Array.of(1), u64(n.doseStepCents)]));

// Every day of the last year shows today's numbers: the play network keeps no history.
storage.set(K.hex(C.at.closedUntil()), () => u32(M.dayOf(secs())));
for (let d = M.dayOf(secs()) - 400; d <= M.dayOf(secs()) + 400; d++) storage.set(K.hex(C.at.dayRecord(d)), () => dayBytes(today()));

// What the statistics page reads besides: sales of each day and paid sales by
// the way they came, a few of them few enough to be hidden (ADR 0184).
for (let d = M.dayOf(secs()) - 60; d <= M.dayOf(secs()) + 60; d++) storage.set(K.hex(S.at.salesOn(d)), () => u64(12_345));
storage.set(K.hex(S.at.paidBy()), () => K.concat(u64(1_234), u64(56), u64(3)));

const viewOf = (a) => {
  const numbers = today();
  const days = {};
  for (let d = M.dayOf(secs()) - 400; d <= M.dayOf(secs()); d++) days[d] = numbers;
  return { cents: a.cents, account: C.decodeAccount(accountBytes(a)), rules, days, today: numbers };
};

function open(id, keyRaw = null) {
  const hex = K.hex(id);
  if (accounts.has(hex)) return accounts.get(hex);
  const a = { id, cents: 0, person: false, level: 0, levelUntil: null, born: null, welcomed: false, years: { paid: [], until: null, since: 0 },
    openedAt: secs(), paidUntil: secs(), moves: 1, nonce: 0 };
  accounts.set(hex, a);
  storage.set(K.hex(C.at.capitaAccount(id)), () => accountBytes(a));
  storage.set(K.hex(C.mapKey("Capita", "PersonAccount", id)), () => (a.person ? id : null)); // a person is numbered as their account
  storage.set(K.hex(C.at.balance(id)), () => u64(a.cents));
  storage.set(K.hex(C.at.lapsed(id)), () => (a.person && a.levelUntil !== null && a.levelUntil <= secs() ? u32(Math.ceil(a.levelUntil / DAY)) : null));
  storage.set(K.hex(C.at.nonce(id)), () => u32(a.nonce));
  if (process.env.CARDS && keyRaw) storage.set(K.hex(familyAt.helper(id)), () => u64(secs() + 365 * DAY)); // everybody with a phone helps
  if (keyRaw) {
    storage.set(K.hex(C.at.keys(id)), () => K.concat(Uint8Array.of(4), keyRaw));
    storage.set(K.hex(C.at.keyOwner(keyRaw)), () => id);
    newest = a;
  }
  return a;
}
storage.set(K.hex(C.at.rulesCount()), () => K.fromHex(ruleVectors.count));
versionBytes.forEach((bytes, i) => storage.set(K.hex(C.at.rulesVersion(i)), () => bytes));
const ben = open(Uint8Array.from({ length: 32 }, () => 0x42));

// ---------------------------------------------------------------- the chat (ADR 0070)
// Whose signatures count, as the runtime keeps it, and an identity service
// that signs names. Where relay and mailbox are says CHAT (JSON), if they run.
const utf8 = (text) => new TextEncoder().encode(text);
const vec = (items) => K.concat(K.compact(items.length), ...items);
const place = (pallet, item) => K.concat(twox128(utf8(pallet)), twox128(utf8(item)));
const service = generateKeyPairSync("ed25519");
const serviceKey = Uint8Array.from(service.publicKey.export({ format: "der", type: "spki" }).subarray(-32));
storage.set(K.hex(place("Keys", "RelyingParties")), () => vec([Uint8Array.from(createHash("sha256").update("localhost").digest())]));
storage.set(K.hex(place("Keys", "Origins")), () => vec([origin, "https://localhost", "capacitor://localhost"].map((o) => K.concat(K.compact(o.length), utf8(o)))));
storage.set(K.hex(place("Credential", "NextIssuer")), () => u32(1));
storage.set(K.hex(K.concat(place("Credential", "Issuers"), twox64(u32(0)), u32(0))),
  // did, keys, realm, highest level, residence, attributes, longest claim, status
  () => K.concat(vec([]), vec([K.concat(Uint8Array.of(0), serviceKey)]), u32(0), Uint8Array.of(2, 0, 0, 0, 0)));
/** `NameCard` (crates/capita-chat/src/name.rs), signed. */
function nameCard(account, name) {
  const text = utf8(name);
  const card = K.concat(account, u32(Math.floor(secs() / DAY)), serviceKey, Uint8Array.of(text.length, 0), text);
  return K.hex(K.concat(card, Uint8Array.from(sign(null, K.concat(utf8("capita/name-card/v1"), card), service.privateKey))));
}

/** Bytes of a proof of membership; its length stands before it in two bytes. */
const PROOF = 128;
/** One transaction: `keys.open` or `keys.act` around a call of the money screens. */
function submit(bytes) {
  let i = [1, 2, 4][bytes[0] & 3] ?? 1; // the compact length
  // An opening (0) or a signature (1) of a petition: only the mark is kept.
  if (bytes[i] === 4 && bytes[i + 1] === 32) {
    const [call, number] = [bytes[i + 2], new DataView(bytes.buffer, bytes.byteOffset + i + 3, 4).getUint32(0, true)];
    const mark = bytes.slice(bytes.length - 32 - 2 - PROOF, bytes.length - 2 - PROOF);
    storage.set(K.hex(V.petitionAt[call ? "signer" : "opener"](number, K.hex(mark))), () => new Uint8Array([1]));
    return;
  }
  if (bytes[i++] !== 4 || bytes[i++] !== C.PALLETS.keys) throw new Error("not a call this play network knows");
  const kind = bytes[i++];
  let id = null;
  if (kind === K.KEYS.act) { id = bytes.slice(i, i + 32); i += 32; }
  const keyRaw = bytes.slice(i, i + (bytes[i] === 0 ? 33 : 34));
  i += keyRaw.length;
  const a = id ? accounts.get(K.hex(id)) : open(K.accountOf({ kind: ["ed25519", "passkey", "hardware"][keyRaw[0]], public: keyRaw.slice(1) }), keyRaw);
  if (!a) throw new Error("unknown account");
  act(a, bytes, i);
}
/** The call that begins at `i`, in the name of `a`. */
function act(a, bytes, i) {
  a.nonce++; // the first action (`keys.open`) counts too
  const [pallet, call] = [bytes[i], bytes[i + 1]];
  // What a card signed, passed on by this phone (ADR 0195): the account, the key of 34 bytes, the call.
  if (pallet === C.PALLETS.keys && call === K.KEYS.carry) return act(open(bytes.slice(i + 2, i + 34)), bytes, i + 68);
  if (pallet === 29 && call === 3) return word(K.hex(bytes.slice(i + 2, i + 34)), a.id, true);
  if (pallet !== C.PALLETS.capita) return;
  if (call === C.CAPITA.claim) {
    const due = M.claimableCents(viewOf(a), Date.now());
    if (due > 0) { a.cents += due; a.moves++; circulation += due; }
    // One year of the past every so many days (`capita_core::issuance::years::flow`).
    const span = yearsAre() ? rules.at(-1).issuance.years.backPayDays * DAY : 0;
    for (let y = a.years.paid.length + 1; span && y <= (a.years.until ?? 0) && a.years.since + span <= secs(); y++) { a.years.paid.push(y); a.years.since += span; }
    a.paidUntil = secs();
  }
  if (call === C.CAPITA.transfer) {
    const to = accounts.get(K.hex(bytes.slice(i + 2, i + 34)));
    const cents = Number(new DataView(bytes.buffer, bytes.byteOffset + i + 34, 8).getBigUint64(0, true));
    if (!to || cents <= 0 || cents > a.cents) return; // refused: nothing moves
    a.cents -= cents; a.moves++;
    to.cents += cents;
  }
}

// ---------------------------------------------------------------- words for somebody without a document (ADR 0195)
const said = new Map(); // account (hex) → what stands there
function word(who, by, helper) {
  const had = said.get(who) ?? Uint8Array.of(0);
  said.set(who, K.concat(Uint8Array.of(had[0] + 4), had.slice(1), by, u64(secs()), Uint8Array.of(helper && !had[0] ? 1 : 0)));
  storage.set(K.hex(familyAt.words(K.fromHex(who))), () => said.get(who));
  if (helper && !had[0]) storage.set(K.hex(familyAt.helper(by)), () => u64(secs() + 365 * DAY)); // in office, or the word would not count
}

// ---------------------------------------------------------------- polls and petitions
/** The runtime's own values (vectors), with times of today: one collects signatures, one is over, one was taken down. */
function petitions() {
  const vectors = (name) => JSON.parse(readFileSync(new URL(`../features/voting/${name}`, import.meta.url), "utf8"));
  const X = vectors("petition-vectors.json"), P = vectors("vectors.json");
  const put = (key, bytes) => storage.set(K.hex(key), () => bytes);
  const until = (v, at, days) => { const b = K.fromHex(v); new DataView(b.buffer, b.byteOffset).setBigUint64(at < 0 ? b.length + at : at, BigInt(secs() + days * 86400), true); return b; };
  for (const v of [P.nextPoll, P.poll, P.leaves, X.report, X.proposal]) put(K.fromHex(v.at), K.fromHex(v.value));
  const at = V.petitionAt, words = K.fromHex(X.words.value);
  put(at.nextRoll(), K.u32le(1));
  put(at.roll(0), until(X.roll.value, -16, 20)); // the last field but one
  put(at.next(), K.u32le(3));
  put(at.petition(0), K.fromHex(X.done.value));
  put(at.petition(1), until(X.collecting.value, X.topic.length + 15, 60)); // after topic, core, roll, needed, signatures, stage
  put(at.petition(2), K.fromHex(X.done.value));
  put(at.words(0), words);
  put(at.words(1), words);
  put(at.removed(2), K.fromHex(X.removed.value));
  return "The petition door is open: a poll and three petitions.";
}

// ---------------------------------------------------------------- the play buttons
let checks = []; // what the identity service offers
const mails = new Map(); // session → code
function play(path, q) {
  if (path === "petitions") return petitions();
  if (path === "mail") { checks = ["email"]; return "The identity service confirms e-mail addresses."; }
  if (path === "years") { if (!yearsAre()) yearsOn(); return "Every year of life pays once."; }
  if (path === "code") return `capita:pay?a=${K.hex(ben.id)}&s=${encodeURIComponent(origin + "/svc/")}&n=Ben`;
  if (path === "words") {
    for (const n of [1, 2, 3]) word(q.get("who"), new Uint8Array(32).fill(n), true);
    return "A helper and two others gave their word.";
  }
  const who = q.get("who") ? accounts.get(q.get("who")) : newest;
  if (!who) return q.get("who") ? null : "Open the app first and give a name: there is no account yet.";
  if (path === "name") return nameCard(who.id, q.get("name") ?? "Ada Example");
  if (path === "turn") { who.nonce++; return "One action further."; }
  if (path === "pay") {
    const cents = Number(q.get("cents") ?? 250);
    who.cents += cents;
    circulation += cents;
    return `Paid ${cents} cents to the newest account.`;
  }
  if (path === "sell") {
    const cents = Number(q.get("cents") ?? 66500);
    sales.push({ at: secs(), cents });
    const n = today();
    return `Members sold each other ${cents} cents. Room ${n.roomCents}, baseline ${n.baselineCents}, ceiling ${n.ceilingCents} cents per weighted year.`;
  }
  if (path === "verify") {
    const born = q.get("born") ?? "1990-05-17";
    const at = secs() - Number(q.get("ago") ?? 0) * 86400;
    const paid = M.paidOf(today());
    if (yearsAre()) who.years = { paid: [], until: ageAt(born, at * 1000), since: at };
    const first = who.welcomed || yearsAre() ? 0 : Math.max(M.rulesAt(rules, at).issuance.seedCents, paid);
    Object.assign(who, { person: true, level: 2, levelUntil: at + 365 * 86400, born, welcomed: true, paidUntil: at });
    who.cents += first; who.moves++;
    circulation += first;
    return `Verified, born ${born}, ${q.get("ago") ?? 0} days ago; welcome gift ${first} cents.`;
  }
  return null;
}

// ---------------------------------------------------------------- one address for everything
const TYPES = { ".html": "text/html", ".js": "text/javascript", ".mjs": "text/javascript", ".css": "text/css", ".json": "application/json",
  ".webmanifest": "application/manifest+json", ".svg": "image/svg+xml", ".png": "image/png", ".wasm": "application/wasm", ".woff2": "font/woff2" };
// The app inside a phone shell has an address of its own (tests/phones).
const CORS = { "access-control-allow-origin": "*", "access-control-allow-headers": "content-type" };
const body = (req) => new Promise((done) => { let s = ""; req.on("data", (c) => (s += c)); req.on("end", () => done(s)); });

createServer(async (req, res) => {
  const url = new URL(req.url, origin);
  const send = (status, type, text) => { res.writeHead(status, { "content-type": type, "cache-control": "no-store", ...CORS }); res.end(text); };
  const json = (status, value) => send(status, "application/json", JSON.stringify(value));
  if (req.method === "OPTIONS") return send(204, "text/plain", "");
  try {
    if (url.pathname === "/rpc" && req.method === "POST") {
      const { id, method, params } = JSON.parse(await body(req));
      const answer = (result) => json(200, { jsonrpc: "2.0", id, result });
      if (method === "chain_getBlockHash") return answer(GENESIS);
      if (method === "chain_getHeader") return answer({ number: "0x1", parentHash: GENESIS });
      if (method === "state_getStorage") {
        const v = storage.get(params[0].slice(2))?.();
        return answer(v ? "0x" + K.hex(v) : null);
      }
      if (method === "author_submitExtrinsic") { submit(K.fromHex(params[0])); return answer("0x" + "00".repeat(32)); }
      return json(200, { jsonrpc: "2.0", id, error: { code: -32601, message: "The play network does not know this." } });
    }
    if (url.pathname === "/svc/v1/info") return json(200, { audience: GENESIS, checks, chat: JSON.parse(process.env.CHAT ?? "null") });
    if (checks.includes("email") && url.pathname === "/svc/v1/email/start") {
      const session = `play${mails.size}`, code = String(createHash("sha256").update(session).digest().readUInt32BE() % 1e6).padStart(6, "0");
      mails.set(session, code);
      return json(200, { session, minutes: 30, code });
    }
    if (checks.includes("email") && url.pathname === "/svc/v1/email/confirm") {
      const { session, code } = JSON.parse(await body(req));
      if (!mails.has(session)) return json(409, { error: "over", message: "This code does not count any more." });
      if (mails.get(session) !== code) return json(409, { error: "wrong-code", message: "That is not the code." });
      mails.delete(session);
      return json(200, {});
    }
    // the hand-over box between two devices: always empty here
    if (url.pathname === "/svc/v1/relay/take") return json(200, { data: null });
    if (url.pathname === "/svc/v1/relay/put") return json(200, {});
    if (url.pathname.startsWith("/svc/")) return json(404, { error: "play", message: "The play network verifies nobody: use /play/verify." });
    if (url.pathname.startsWith("/play/")) {
      const said = play(url.pathname.slice(6), url.searchParams);
      return said ? send(200, "text/plain; charset=utf-8", said + "\n") : send(404, "text/plain", "unknown\n");
    }
    const file = normalize(join(root, url.pathname === "/" ? "index.html" : decodeURIComponent(url.pathname)));
    if (!file.startsWith(root)) return send(403, "text/plain", "no\n");
    // For the checks of the market's screens alone. MARKET=play: this page's demo lets people play at buying and selling
    // (rules/app.toml app.market.play); MARKET=open: this page's app takes the market for open (rules/alpha.toml market.open).
    const market = { play: ["PLAY = false", "PLAY = true"], open: ["  open: false,", "  open: true,"] }[process.env.MARKET];
    if (market && url.pathname === "/features/market/rules.js") return send(200, TYPES[".js"], (await readFile(file, "utf8")).replace(...market));
    // CASES=open: this page's app lets others decide quarrels (rules/alpha.toml deciders.on).
    if (process.env.CASES && url.pathname === "/features/cases/rules.js") return send(200, TYPES[".js"], (await readFile(file, "utf8")).replace("  on: false,", "  on: true,"));
    // CARDS=open: this page's app and ledger take cards and people without a document (rules/alpha.toml card.on, vouching.on).
    if (process.env.CARDS && url.pathname === "/features/helper/rules.js") return send(200, TYPES[".js"], (await readFile(file, "utf8")).replaceAll("    on: false,", "    on: true,"));
    if (process.env.CARDS && url.pathname === "/tests/soft-card.mjs") return send(200, TYPES[".js"], await readFile(new URL("./soft-card.mjs", import.meta.url)));
    return send(200, TYPES[extname(file)] ?? "application/octet-stream", await readFile(file));
  } catch (e) {
    return send(e?.code === "ENOENT" ? 404 : 400, "text/plain", `${e?.message ?? e}\n`);
  }
}).listen(port, "127.0.0.1", () => {
  console.log(`Play network (no chain, no signature checked): ${origin}/?node=${origin}/rpc&service=${origin}/svc`);
  console.log(`Verify the newest account: ${origin}/play/verify?born=1990-05-17 · pay it: ${origin}/play/pay?cents=250`);
  console.log(`Make room with sales between members: ${origin}/play/sell?cents=66500`);
});
