// SPDX-License-Identifier: AGPL-3.0-only
// This device on a test network (ADR 0020, ADR 0024, ADR 0025): its money
// key, the account the key acts for, the node and the identity service it
// talks to, and the hand-over box between two devices. No screens here.
//
// Without a test network the app stays the demo (features/wallet): nothing leaves
// the device. With one, verification, devices and money are real: the
// balance is the ledger's, a payment is signed by this device's key
// (ADR 0027).

import { WORDS, t } from "./words.js";
import * as K from "../chain/keys.js";
import * as C from "../chain/calls.js";
import * as L from "../chain/light.js";
import { readWord } from "../native/desk.js";

/** Kept under the core's own prefix (ADR 0034 point 5; core/store.js moves the old key). */
const SAVED = "core.device";
/** `keys.home_delay` of `rules/alpha.toml`: a linked device takes the home after this. */
export const HOME_DELAY_SECS = 7 * 86400;
/** Sites whose passkeys the test chains accept (`runtime/src/genesis_config_presets.rs`). */
const PASSKEY_SITES = ["app.capitamoney.com", "capitamoney.github.io", "localhost"];

// ---------------------------------------------------------------- saved state

let saved = null;
function storage() { try { return globalThis.localStorage ?? null; } catch { return null; } }
export function load() {
  try { saved = JSON.parse(storage()?.getItem(SAVED) ?? "null"); } catch { saved = null; }
  return saved;
}
function keep() { try { storage()?.setItem(SAVED, JSON.stringify(saved)); } catch { /* memory only */ } }
export const current = () => saved;
export const on = () => !!saved?.node && !!saved?.service;
export const hasKey = () => !!saved?.key;
export const account = () => K.fromHex(saved.account);
export const hex = K.hex;
export const fromHexAccount = (text) => K.fromHex(text);
export const keyRaw = () => K.fromHex(saved.key.raw);

/** Forgets the network, this device's key and account (the demo stays). */
let forgetting = [];
/** `fn()` runs when this device leaves its account: a feature deletes what it kept of its own. */
export function onForget(fn) { forgetting.push(fn); }

export async function forget() {
  for (const fn of forgetting) await fn().catch((e) => console.warn("not all forgotten", e));
  saved = null;
  lightStarting = null;
  await L.stop();
  try { storage()?.removeItem(SAVED); } catch { /* nothing kept */ }
  dropFace();
  await vault("delete").catch(() => {});
}

// The Ed25519 key a browser keeps cannot be read out; IndexedDB keeps it as it is.
function vault(op, value) {
  return new Promise((resolve, reject) => {
    if (!globalThis.indexedDB) return reject(new Error("no IndexedDB"));
    const open = indexedDB.open("capita", 1);
    open.onupgradeneeded = () => open.result.createObjectStore("keys");
    open.onerror = () => reject(open.error);
    open.onsuccess = () => {
      const tx = open.result.transaction("keys", op === "get" ? "readonly" : "readwrite");
      const s = tx.objectStore("keys");
      const r = op === "get" ? s.get("device") : op === "put" ? s.put(value, "device") : s.delete("device");
      r.onsuccess = () => resolve(r.result);
      r.onerror = () => reject(r.error);
    };
  });
}

// ---------------------------------------------------------------- network

// Two ways to the chain: a node the device trusts (its JSON-RPC address), or
// the light client, which checks what nodes answer (ADR 0033): the chain
// address is then a chain description (`….json`) whose bootnodes it joins.
const isChainSpec = (address) => /\.json(\?|#|$)/i.test(address);
let lightStarting = null;
function lightClient() {
  lightStarting ??= import(new URL("../vendor/smoldot/index-browser.js", import.meta.url).href)
    .then((smoldot) => L.start(saved.chainSpec, smoldot))
    .catch((e) => { lightStarting = null; throw e; });
  return lightStarting;
}
async function rpc(method, params = []) {
  let j;
  if (saved.chainSpec) {
    await lightClient();
    j = await L.request(method, params);
  } else {
    const r = await fetch(saved.node, {
      method: "POST", headers: { "content-type": "application/json" },
      body: JSON.stringify({ jsonrpc: "2.0", id: 1, method, params }),
    });
    j = await r.json();
  }
  if (j.error) throw Object.assign(new Error(t(C.refusalWords(j.error))), { data: j.error.data });
  return j.result;
}
/** Whether this device checks the chain itself (light client). */
export const checksItself = () => !!saved?.chainSpec;
/** The raw storage value at `address`, or null. Checked by the light client when it runs. */
export async function read(address) {
  const v = await rpc("state_getStorage", ["0x" + K.hex(address)]);
  return v ? K.fromHex(v) : null;
}
/**
 * The addresses on the ledger that begin with `prefix`, up to `most`, in the
 * ledger's order: what an account's list of entries holds.
 */
export async function under(prefix, most = 1000) {
  const all = [];
  while (all.length < most) {
    const ask = Math.min(100, most - all.length);
    const page = await rpc("state_getKeysPaged", ["0x" + K.hex(prefix), ask, all.at(-1) ?? null]);
    all.push(...page);
    if (page.length < ask) break;
  }
  return all.map(K.fromHex);
}
async function service(path, body) {
  const r = await fetch(new URL(path, saved.service), body === undefined ? {} : {
    method: "POST", headers: { "content-type": "application/json" }, body: JSON.stringify(body),
  });
  const j = await r.json().catch(() => ({}));
  if (!r.ok) throw Object.assign(new Error(j.message ?? `identity service: ${r.status}`), { code: j.error ?? "service" });
  return j;
}

/**
 * What stands behind the service's address: the identity service itself,
 * or its front desk (ADR 0056), which only hands on what the service signed.
 * The desk's word counts only with the signature of the service the ledger
 * lists; and where a desk stood once, nobody can pass for the service itself.
 */
export async function trusted(info) {
  if (!info?.queue && !info?.signed) {
    if (saved.desk == null) return info;
    throw new Error(t("The identity service does not answer as it did before. For your safety nothing was sent."));
  }
  const id = saved.desk ?? info.issuer;
  const word = await readWord(info, C.decodeIssuerKeys(await read(C.at.issuer(id))));
  if (!word || word.issuer !== id || (saved.audience && word.audience?.toLowerCase() !== saved.audience)) {
    throw new Error(t("The identity service could not prove who it is. For your safety nothing was sent."));
  }
  return word;
}

/** What the identity service says of itself (`GET v1/info`); behind a front desk only with its signature. */
export const serviceInfo = async () => trusted(await service("v1/info"));

/**
 * The code of the e-mail step (ADR 0181): the service sends it to `to`.
 * Answers { session, minutes }, and { code } where the mail is only played.
 */
export const mailStart = (to, lang) => service("v1/email/start", { to, lang });
/** The code of the mail; refused with `code` "wrong-code" or "over". */
export const mailConfirm = (session, code) => service("v1/email/confirm", { session, code });

/** Asks the service again what it checks today: that may have changed since this phone joined. */
export async function checksNow() {
  const { checks } = await serviceInfo();
  if (saved) { saved.checks = checks ?? []; keep(); }
}

const clean = (url) => String(url).trim().replace(/\/+$/, "");

/**
 * Joins a test network: the node and the identity service must belong to
 * the same chain. Keeps a key and account made before.
 */
export async function connect(node, serviceUrl) {
  const before = saved;
  saved = { ...(saved ?? {}), node: clean(node), service: clean(serviceUrl) + "/" };
  delete saved.chainSpec;
  try {
    if (isChainSpec(saved.node)) {
      const r = await fetch(saved.node);
      if (!r.ok) throw new Error(t("The chain description could not be loaded."));
      saved.chainSpec = await r.text();
      await L.stop();
      lightStarting = null;
    }
    const genesis = await rpc("chain_getBlockHash", [0]);
    const info = await trusted(await service("v1/info"));
    if (info.audience?.toLowerCase() !== genesis.toLowerCase()) throw new Error(t("The node and the identity service belong to different networks."));
    if (before?.audience && before.audience !== genesis.toLowerCase()) {
      throw new Error(t("This device belongs to another test network. Leave it first."));
    }
    saved.audience = genesis.toLowerCase();
    saved.checks = info.checks ?? [];
    // Once a network has checked documents, this phone keeps asking for a
    // look before a vote, whatever another service says later (ADR 0053).
    saved.documents = saved.documents || saved.checks.includes("document");
    // Behind this address stands a front desk (ADR 0056), and whose.
    saved.desk = info.queue ? info.issuer : null;
    // Face dedup (ADR 0030): the document check asks for consent first.
    saved.faceDedup = !!info.faceDedup;
    // How long before its end the next verification is due (ADR 0051).
    saved.renewSeconds = info.renewSeconds ?? 30 * 86400;
    keep();
    return info;
  } catch (e) {
    saved = before;
    if (L.running()) { await L.stop(); lightStarting = null; }
    throw e;
  }
}

const audience = () => K.fromHex(saved.audience);

// ---------------------------------------------------------------- the key

/**
 * Makes this device's money key – in the phone's security chip, else a
 * passkey, else a key the browser keeps (ADR 0024) – and remembers it.
 * `account` is the account it is linked to; absent = the account it opens.
 */
export async function makeKey(name, linkTo = null) {
  let kind = await K.bestKeyKind();
  if (kind === "passkey" && !PASSKEY_SITES.includes(location.hostname)) kind = "ed25519";
  let made;
  if (kind === "hardware") {
    made = { key: (await K.hardwareKey()) ?? (await K.createHardwareKey()).key };
  } else if (kind === "passkey") {
    const p = await K.createPasskey({ rpId: location.hostname, userName: name || WORDS.app, appName: WORDS.app });
    made = { key: p.key, credentialId: K.hex(p.credentialId), rpId: location.hostname };
  } else {
    const d = await K.createDeviceKey();
    await vault("put", d.privateKey);
    made = { key: d.key };
  }
  const raw = K.keyBytes(made.key);
  saved = {
    ...saved,
    key: { kind: made.key.kind, public: K.hex(made.key.public), raw: K.hex(raw) },
    credentialId: made.credentialId ?? null,
    rpId: made.rpId ?? null,
    account: K.hex(linkTo ?? K.accountOf(made.key)),
    opened: !!linkTo,
    added: { [K.hex(raw)]: Date.now() },
  };
  keep();
  return saved;
}

const myKey = () => ({ kind: saved.key.kind, public: K.fromHex(saved.key.public) });

/** Signs `challenge` with this device's key; phones ask for fingerprint, face or screen lock. */
export async function prove(challenge, title = "Confirm") {
  const kind = saved.key.kind;
  if (kind === "hardware") return K.hardwareProof(challenge, { title });
  if (kind === "passkey") return K.passkeyProof({ rpId: saved.rpId, credentialId: K.fromHex(saved.credentialId), challenge });
  const secret = await vault("get");
  if (!secret) throw new Error(t("This browser lost its key."));
  return K.deviceKeyProof(secret, challenge);
}

// ---------------------------------------------------------------- reading the chain

export const keysOf = async () => C.decodeKeys(await read(C.at.keys(account())));
export const homeClaim = async () => C.decodeHomeClaim(await read(C.at.homeClaim(account())));
export const credential = async () => C.decodeCredential(await read(C.at.credential(account())));
export async function ownerOf(raw) {
  const v = await read(C.at.keyOwner(raw));
  return v ? K.hex(v) : null;
}
const nonce = async () => C.decodeNonce(await read(C.at.nonce(account())));

/** Asks `check` every 1.5 s (or `every` ms) until it answers something, for `seconds`. */
export async function waitFor(check, seconds = 45, signal, every = 1500) {
  const end = Date.now() + seconds * 1000;
  for (;;) {
    if (signal?.aborted) throw new DOMException("stopped", "AbortError");
    const v = await check().catch(() => null);
    if (v) return v;
    if (Date.now() > end) return null;
    await new Promise((r) => setTimeout(r, every));
  }
}

// ---------------------------------------------------------------- acting

/**
 * Sends `call` for this device's account, signed by its key, without fee
 * (`keys.act`; the first action opens the account with `keys.open`).
 * Answers once the chain has counted the action; whether the call itself
 * did what it should, the caller checks in the chain's state.
 *
 * `last()` is asked once the number of this action is known, and stops it by
 * throwing. Whatever this account sent before and is not on the ledger by
 * then cannot come beside this action: the ledger takes each number once.
 */
export async function act(call, title, last) {
  const acc = account();
  let opening = !saved.opened && K.hex(acc) === K.hex(K.accountOf(myKey()));
  if (opening && (await ownerOf(keyRaw()))) {
    saved.opened = true; keep(); opening = false;
  }
  const n = opening ? 0 : await nonce();
  await last?.();
  const proof = await prove(K.actChallenge(audience(), acc, n, call), title);
  const tx = opening ? K.openCall(myKey(), call, proof) : K.actCall(acc, myKey(), call, n, proof);
  await rpc("author_submitExtrinsic", ["0x" + K.hex(K.bareExtrinsic(tx))]);
  const counted = await waitFor(async () => (await nonce()) > n);
  if (!counted) throw new Error(t("The network did not take it. Try again."));
  if (opening) { saved.opened = true; keep(); }
}

/** A block just made, the one before the newest: { number, hash }. Nobody knows its hash in advance (ADR 0195). */
export async function justMade() {
  const head = await rpc("chain_getHeader", []), number = parseInt(head.number, 16);
  return number > 0 ? { number: number - 1, hash: K.fromHex(head.parentHash.replace(/^0x/, "")) } : { number: 0, hash: audience() };
}

/** Sends `call` as a transaction without signer (a ballot: no account, ADR 0035). */
export async function submitBare(call) {
  await rpc("author_submitExtrinsic", ["0x" + K.hex(K.bareExtrinsic(call))]);
}

/** Opens the account on the ledger (no Capita yet: they come with the verification), if it is not open. */
export async function ensureOpen() {
  if (await read(C.at.capitaAccount(account()))) { if (!saved.opened) { saved.opened = true; keep(); } return; }
  await act(C.openAccount(), "Open your account");
  if (!(await read(C.at.capitaAccount(account())))) throw new Error(t("The account was not opened."));
}

/**
 * `answer` of the identity service with the call that is right for the account
 * `id` now. The service does not learn whether an earlier claim ever arrived;
 * the ledger knows: while another account holds the person, that one moves
 * here (`from`), else the claim is presented.
 */
export async function addressed(id, answer) {
  let holder = null;
  for (const person of [answer.claim.subjectRef, answer.claim.replaces]) {
    if (person && !holder) holder = await read(C.at.personAccount(K.fromHex(person.replace(/^0x/, ""))));
  }
  for (let n = 0, next; holder && n < 64 && (next = await read(C.at.movedTo(holder))); n++) holder = next;
  const moves = !!holder && K.hex(holder) !== K.hex(id);
  return { ...answer, call: moves ? "credential.requestMove" : "credential.present", from: moves ? "0x" + K.hex(holder) : null };
}

/**
 * Presents an identity service's claim (`credential.present` or `requestMove`).
 * `face`: what the check saw of the person, for the looks that open votes;
 * kept only when the chain took the claim for this account.
 */
export async function present(answer, face = null, late = false) {
  // The signed name for the chat comes with the claim and stays here: no chain sees it (ADR 0032).
  if (answer.nameCard && answer.claim.subject.replace(/^0x/, "") === saved.account) { saved.nameCard = answer.nameCard.replace(/^0x/, ""); keep(); }
  await ensureOpen();
  answer = await addressed(account(), answer);
  await act(C.claimCall(answer), "Confirm your verification");
  // `act` only knows that the chain counted the action. What the chain made
  // of it shows in its state: the claim lies with this account, or the
  // account it asked for is on its way here (ADR 0028).
  const held = await credential();
  const here = held?.issuedAt === answer.claim.issuedAt;
  if (!here && !(answer.call === "credential.requestMove" && (await read(C.at.moveOf(account()))))) {
    throw new Error(t("The network did not accept the verification."));
  }
  if (here) {
    saved.documents = saved.documents || (saved.checks ?? []).includes("document");
    keep();
    keepFace(face, late);
  }
}

/** The own name, signed by the identity service (hex), or null before a verification that brought one. */
export const nameCard = () => saved?.nameCard ?? null;

// ---------------------------------------------------------------- money (ADR 0027)

/**
 * The account's money as the ledger has it: { cents, account, rules, days,
 * today } – `account` null while the ledger does not know it; `days` the
 * live numbers of the days a claim now would pay birthdays with, `today`
 * those of the last day the ledger closed (app/chain/calls.js, ADR 0036).
 */
// Which day records a reading needs is the wallet's business (the payout
// schedule, features/wallet/money.js): it says so once (`wantDays`), the
// core reads them with every look at the money, also after a payment.
let daysWanted = () => [];
/** `fn(view)` answers the day numbers whose live numbers the money screens need. */
export function wantDays(fn) { daysWanted = fn; }

/** The ledger's rules and its latest numbers, for who has no account yet: { rules, today, days }, a view without an account. */
export async function general() {
  const [{ list }, closed] = await Promise.all([rulesFor([]), read(C.at.closedUntil())]);
  const last = C.decodeClosedUntil(closed);
  return { rules: list, days: {}, today: last === null ? null : C.decodeDay(await read(C.at.dayRecord(last))) };
}

export async function money() {
  const acc = account();
  const [balance, state, closed] = await Promise.all([
    read(C.at.balance(acc)), read(C.at.capitaAccount(acc)), read(C.at.closedUntil()),
  ]);
  const mine = C.decodeAccount(state);
  const { list } = await rulesFor([{ account: mine, accounted: true }]);
  const view = { cents: C.decodeBalance(balance), account: mine, rules: list, days: {}, today: null };
  const last = C.decodeClosedUntil(closed);
  const wanted = new Set(daysWanted(view));
  if (last !== null) wanted.add(last);
  const records = await Promise.all([...wanted].map(async (day) => [day, C.decodeDay(await read(C.at.dayRecord(day)))]));
  for (const [day, numbers] of records) if (numbers) view.days[day] = numbers;
  view.today = last !== null ? view.days[last] ?? null : null;
  // Without a verification: since when, and whether it closed by itself (ADR 0193).
  if (mine?.person) {
    const [lapsed, rested] = await Promise.all([read(C.at.lapsed(acc)), mine.status === "closed" ? read(C.at.rested(acc)) : null]);
    view.lapsedDay = C.decodeLapsed(lapsed);
    view.rested = !!rested;
  }
  // An account moving to this key (ADR 0028): when it arrives.
  const from = await read(C.at.moveOf(acc));
  view.incoming = from ? C.decodeAccount(await read(C.at.capitaAccount(from)))?.moveUntil ?? null : null;
  return view;
}

// ---------------------------------------------------------------- the versions of the rules (ADR 0043)

// Statuses in which entitlement accrues (`AccountStatus::accrues`).
const ACCRUES = new Set(["active", "holder-frozen", "disputed", "moving"]);

/**
 * The versions of the rules a call on `entries` needs, read as the chain
 * reads them – from the newest back to the one in force at the earliest
 * moment the accounts reach back to: where their entitlement was accounted
 * (`accounted`: a claim) and, while demurrage is charged, where it was
 * settled. Answers { list (oldest first), first (position of the oldest) }.
 */
export async function rulesFor(entries) {
  const count = C.decodeRulesCount(await read(C.at.rulesCount()));
  const now = Math.floor(Date.now() / 1000);
  const newestFirst = [];
  const reached = (t) => newestFirst.length > 0 && newestFirst[newestFirst.length - 1].validFrom <= t;
  const back = async (t) => {
    while (!reached(t) && newestFirst.length < count) {
      const version = C.decodeVersion(await read(C.at.rulesVersion(count - 1 - newestFirst.length)));
      if (!version) break;
      newestFirst.push(version);
    }
  };
  await back(now);
  const charging = (newestFirst.find((v) => v.validFrom <= now)?.demurragePpm ?? 0) > 0;
  let reach = now;
  for (const { account: a, accounted } of entries) {
    if (!a || a.status === "closed") continue;
    if (accounted && ACCRUES.has(a.status)) reach = Math.min(reach, a.paidUntil);
    if (charging) reach = Math.min(reach, a.demurrageSettledAt);
  }
  await back(reach);
  return { list: newestFirst.reverse(), first: count - newestFirst.length };
}

/**
 * Brings the account `id` forward until a call on it loads no more versions
 * of the rules than the chain does in one call: one `catch_up` per window.
 * Anyone may do it for any account; nothing it is entitled to or owes
 * changes.
 */
export async function fit(id, accounted, title) {
  for (let step = 0; step < 64; step++) {
    const state = C.decodeAccount(await read(C.at.capitaAccount(id)));
    const { list, first } = await rulesFor([{ account: state, accounted }]);
    if (list.length <= C.MAX_VERSIONS) return;
    await act(C.catchUp(id, first), title);
  }
  throw new Error(t("The account did not catch up with the rules."));
}

/** "This was not me": the old key stops the move of its account (ADR 0028). */
export const stopMove = () => act(C.stopMove(), "Stop the move of your account");

/** Whether Capita can be paid to `toHex`: the ledger knows the account. */
export const canReceive = async (toHex) => !!(await read(C.at.capitaAccount(K.fromHex(toHex))));

// A ledger operation of the account itself – a payment made, Capita minted –
// counts up `moves`; a payment received does not. So this tells whether the
// own call did something, whatever else happened in the same block.
async function moved(call, title) {
  const before = await money();
  await act(call, title);
  const after = await money();
  return after.account && after.account.moves > (before.account?.moves ?? 0) ? after : null;
}

/** Pays `cents` to the account `toHex`, signed by this device. Answers the money after. */
export async function pay(toHex, cents, title) {
  // A payment settles both accounts: while demurrage is charged, each must
  // have caught up with the rules.
  await fit(account(), false, title);
  await fit(K.fromHex(toHex), false, title);
  const after = await moved(C.transfer(K.fromHex(toHex), cents), title);
  if (!after) throw new Error(t("The network did not make the payment."));
  return after;
}

/** Claims what fell due (birthdays). Answers the money after, or null if nothing came. */
export async function claimDue(title) {
  await fit(account(), true, title);
  return moved(C.claim(), title);
}

// ---------------------------------------------------------------- verification

/** The account to verify and, in helper mode, this device's own account. */
export const checkFor = (target) => ({
  service: saved.service,
  account: target,
  helper: K.hex(target) === saved.account ? null : saved.account,
  trusted,
});

/**
 * This account's word at the identity service, for the occasion `tag`
 * (`Signed` of services/issuer/src/didit.rs). Only the key the account began
 * with can give it: the service asks no chain.
 */
export async function wordFor(tag, title) {
  if (saved.account !== K.hex(K.accountOf(myKey()))) throw new Error(t("Please use the device your account began on."));
  const at = Math.floor(Date.now() / 1000);
  const proof = await prove(K.serviceChallenge(tag, audience(), account(), at), title);
  return {
    key: saved.key.raw, at, signature: K.hex(proof.signature),
    ...(proof.kind === "passkey" ? { authenticator_data: K.hex(proof.authenticatorData), client_data_json: K.hex(proof.clientDataJSON) } : {}),
  };
}

// ---------------------------------------------------------------- the face print of this phone (ADR 0053)
// What the last document check of this account saw: the print of the chip
// photo, and which models made it. It opens votes by a look into the camera
// and stays on the phone (the Android app is kept out of backups for it).
// Kept only for a check the chain took for this very account (`present`): a
// check of somebody else on this phone must never open its votes.

const FACE = "core.face";
let checked = null; // when such a check passed, in this run of the app only
function keepFace(face, late) {
  // A check judged later (ADR 0056) says nothing about who holds the phone now.
  checked = late ? null : { ticks: performance.now(), clock: Date.now() };
  if (!face?.print) return;
  const kept = { account: saved.account, print: face.print, models: face.models };
  try { storage()?.setItem(FACE, JSON.stringify(kept)); } catch { /* the next vote asks for the passport */ }
}
/** { print, models } of this account's last check, or null. */
export function face() {
  try {
    const kept = JSON.parse(storage()?.getItem(FACE) ?? "null");
    return kept?.print && kept.account === saved?.account ? kept : null;
  } catch { return null; }
}
/**
 * Whether a full check passed within the last `secs` of this run of the app
 * and has opened nothing yet. Never read from storage: a clock set back must
 * not bring an old check to life.
 */
export function checkedWithin(secs) {
  if (!checked) return false;
  const clock = Date.now() - checked.clock;
  return clock >= 0 && Math.max(clock, performance.now() - checked.ticks) < secs * 1000;
}
/** That check has opened something: it opens nothing more. */
export function useCheck() { checked = null; }
export function dropFace() {
  checked = null;
  try { storage()?.removeItem(FACE); } catch { /* nothing kept */ }
}

/** Hands a face print over: sealed with the key of the QR code, which the service never sees. */
export async function putFace(box, key, face) {
  const iv = crypto.getRandomValues(new Uint8Array(12));
  const sealed = await crypto.subtle.encrypt({ name: "AES-GCM", iv }, await boxKey(key, "encrypt"), new TextEncoder().encode(JSON.stringify(face)));
  await put(box, "face", { iv: K.hex(iv), sealed: K.hex(new Uint8Array(sealed)) });
}
/** The handed-over face print, or null. */
export async function takeFace(box, key) {
  try {
    const { iv, sealed } = await take(box, "face");
    const open = await crypto.subtle.decrypt({ name: "AES-GCM", iv: K.fromHex(iv) }, await boxKey(key, "decrypt"), K.fromHex(sealed));
    return JSON.parse(new TextDecoder().decode(open));
  } catch { return null; }
}
const boxKey = (key, use) => crypto.subtle.importKey("raw", K.fromHex(key), "AES-GCM", false, [use]);

// ---------------------------------------------------------------- the hand-over box (ADR 0025)

export const newBox = () => K.hex(crypto.getRandomValues(new Uint8Array(16)));
export const put = (box, slot, value) => service("v1/relay/put", { box, slot, data: JSON.stringify(value) });
export async function take(box, slot) {
  const { data } = await service("v1/relay/take", { box, slot });
  return data ? JSON.parse(data) : null;
}

/** QR words. The service is named only to compare: each device uses its own. `key` seals what the service must not see. */
export const verifyCode = (box, name, key) =>
  `capita:verify?b=${box}&a=${saved.account}&s=${encodeURIComponent(saved.service)}&n=${encodeURIComponent(name ?? "")}&k=${key}`;
export const linkCode = (box) => `capita:link?b=${box}&s=${encodeURIComponent(saved.service)}`;
/** The code of a phone that fetches what another one of the same person bought (features/market); `mark`: of the question that lies in the box, so that the service cannot put another one there. */
export const libraryCode = (box, mark) => `capita:library?b=${box}&h=${mark}&s=${encodeURIComponent(saved.service)}`;
/** The code a payer scans: this account, the name to show, and the amount asked for, if any. */
export const payCode = (name, cents = null) =>
  `capita:pay?a=${saved.account}&s=${encodeURIComponent(saved.service)}&n=${encodeURIComponent(name ?? "")}${cents ? `&c=${cents}` : ""}`;

/** The code of somebody without a document, for who knows them and gives their word (ADR 0195): their account (hex). */
export const vouchCode = (who) => `capita:vouch?a=${who}&s=${encodeURIComponent(saved.service)}`;

/** Reads a scanned code: { what: "verify"|"link"|"library"|"vouch"|"pay"|"demo", ... } or null. */
export function readCode(text) {
  let u;
  try { u = new URL(text); } catch { return null; }
  const q = u.searchParams;
  // A link that opens the app with a code in it (a kudos button, a shop's order).
  if (u.protocol === "https:") return text.startsWith(WORDS.web) ? readCode(q.get("order") ?? q.get("give") ?? "") : null;
  if (u.protocol !== "capita:") return null;
  const what = u.pathname.replace(/^\/+/, "").split("/")[0];
  const box = q.get("b");
  const sameService = !q.get("s") || !saved?.service || clean(q.get("s")) === clean(saved.service);
  if (what === "verify" && /^[0-9a-f]{32}$/.test(box) && /^[0-9a-f]{64}$/.test(q.get("a") ?? "")) {
    return { what, box, account: q.get("a"), name: q.get("n") ?? "", key: /^[0-9a-f]{32}$/.test(q.get("k") ?? "") ? q.get("k") : null, sameService };
  }
  if (what === "link" && /^[0-9a-f]{32}$/.test(box)) return { what, box, sameService };
  if (what === "library" && [box, q.get("h") ?? ""].every((v) => /^[0-9a-f]{32}$/.test(v))) return { what, box, mark: q.get("h"), sameService };
  if (what === "vouch" && /^[0-9a-f]{64}$/.test(q.get("a") ?? "")) return { what, account: q.get("a"), sameService };
  if (what === "pay" && /^[0-9a-f]{64}$/.test(q.get("a") ?? "")) {
    const cents = /^[1-9]\d{0,8}$/.test(q.get("c") ?? "") ? Number(q.get("c")) : null;
    return { what, account: q.get("a"), name: q.get("n") ?? "", cents, sameService };
  }
  // The order of a shop (features/shop, ADR 0091).
  if (what === "order") {
    const [account, order, item] = ["a", "o", "i"].map((k) => q.get(k) ?? "");
    const right = [account, order, item].every((v) => /^[0-9a-f]{64}$/.test(v))
      && /^[1-9]\d{0,8}$/.test(q.get("c") ?? "") && ["digital", "pick-up", "shipping"].includes(q.get("d"));
    return right ? {
      what, text, account, order, item, cents: Number(q.get("c")), delivery: q.get("d"), sameService,
      name: (q.get("n") ?? "").slice(0, 60), ref: (q.get("r") ?? "").slice(0, 40),
    } : null;
  }
  // The code of somebody's chat, or of a chat room (features/chat): the feature reads it.
  if (what === "chat" || what === "room") return { what, text, sameService: true };
  if (what.startsWith("demo")) return { what: "demo", sameService: true }; // the unconnected demo's code
  return null;
}

/** New device: signs that its key may join `acc` and hands key and signature over. */
export async function handKey(box, acc) {
  const raw = keyRaw();
  const possession = await prove(K.addChallenge(audience(), K.fromHex(acc), myKey()), "Join your account");
  await put(box, "key", { key: K.hex(raw), possession: K.hex(K.proofBytes(possession)) });
}

/** The phone: links the handed-over key to this account. */
export async function addKey(handed) {
  const raw = K.fromHex(handed.key);
  await act(C.addKeyRaw(raw, K.fromHex(handed.possession)), "Add the device");
  const added = (await keysOf()).some((k) => K.hex(k.raw) === handed.key);
  if (!added) throw new Error(t("The network did not add the device."));
  saved.added = { ...saved.added, [handed.key]: Date.now() };
  keep();
}

/** New device: it now acts for `acc`. */
export function joined(acc) {
  saved.account = acc;
  saved.opened = true;
  keep();
}

export async function removeKey(raw) {
  await act(C.removeKeyRaw(raw), "Remove the device");
  return !(await keysOf()).some((k) => K.hex(k.raw) === K.hex(raw));
}
export const askHome = () => act(C.claimHome(), "Make this the main device");
export const takeHomeNow = () => act(C.takeHome(), "Become the main device");
export const keepHome = () => act(C.refuseHome(), "Keep this phone as main");
