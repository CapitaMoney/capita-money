// SPDX-License-Identifier: AGPL-3.0-only
// What a helper's phone does for the card of somebody without a phone (ADR
// 0195). The card signs, for this phone's account alone; this phone sends it
// on in its own name (`keys.carry`), and the ledger keeps whose phone it was.
// No screens here; the PIN goes through to the card and is kept nowhere.
//
// Every action is signed for the turn (nonce) the account had when the person
// was read: tried again after the network was gone it is the same turn, and
// the ledger takes one of the two at most. Nobody pays twice. What does no
// harm twice – fetching, a verification – is signed for the turn of now.
import * as C from "../../chain/calls.js";
import * as K from "../../chain/keys.js";
import { at, decodeCardSpent, decodeHelper, decodeWords, vouchCall } from "./chain.js";
import { RULES } from "./rules.js";

const sha256 = async (b) => new Uint8Array(await crypto.subtle.digest("SHA-256", b));
const fail = (code) => Object.assign(new Error(code), { code });

/**
 * `D`: the device (core/device.js); `withCard(use)`: waits for the card
 * (native/card.js); `rules`: RULES; `now()`: seconds.
 */
export function cards({ D, withCard, rules = RULES, now = () => Date.now() / 1000 }) {
  /** The verification level that counts now: none once it has run out. */
  const levelOf = (account) => (!account || (account.levelUntil !== null && account.levelUntil <= now()) ? 0 : account.level);

  /** Whether this phone's account may pass on what a card signed. */
  async function mayCarry() {
    if (!rules.card.on) return false;
    if (rules.card.carrier === "member") return levelOf(C.decodeAccount(await D.read(C.at.capitaAccount(D.account())))) >= 2;
    return isHelper();
  }
  /** Whether this phone's account is an accredited helper now. */
  async function isHelper() {
    const name = (await D.read(at.family(D.account()))) ?? D.account();
    return decodeHelper(await D.read(at.helper(name))) > now();
  }

  /** The person behind a card's key: { key, id, hex } and what the ledger knows of their account. */
  async function look(key) {
    const id = K.accountOf(key);
    // The turn first: whatever happens while the rest is read, it is not too new.
    const nonce = await nonceOf(id);
    const [balance, state, spent, moving] = await Promise.all(
      [C.at.balance(id), C.at.capitaAccount(id), at.cardSpent(id), C.at.moveOf(id)].map(D.read));
    const account = C.decodeAccount(state), cents = C.decodeBalance(balance) ?? 0;
    const spentCents = decodeCardSpent(spent, Math.floor(now() / 86400));
    // What may be sent: nothing while the account is locked or in its first
    // week, not what came before a document (ADR 0120).
    const open = account?.status === "active" && account.heldUntil === null;
    const free = open ? Math.max(0, cents - Math.max(0, account.years.lockedCents - account.carriedCents)) : 0;
    return {
      key, id, hex: K.hex(id), nonce, account, cents, level: levelOf(account), until: account?.levelUntil ?? null,
      waitsCents: account?.years.heldCents ?? 0, spentCents,
      payCents: Math.min(free, Math.max(0, rules.card.dailyLimitCents - spentCents)),
      movesAt: moving ? C.decodeAccount(await D.read(C.at.capitaAccount(moving)))?.moveUntil ?? null : null,
    };
  }

  /** Reads the card at the back of the phone; null: it is new. */
  async function read() {
    const key = await withCard((card) => card.key());
    return key && look(key);
  }

  const nonceOf = async (id) => C.decodeNonce(await D.read(C.at.nonce(id)));

  /** What the card signs so that this phone, and no other, may send `call` in the next minutes. */
  const challenge = async (id, nonce, seen, call) =>
    sha256(K.carryChallenge(K.fromHex(D.current().audience), id, D.account(), nonce, seen.hash, call));

  /** Sends on what the card signed. The ledger counts it only if it took it. */
  async function send({ id, key, nonce }, seen, call, signature, title) {
    await D.act(K.carryCall(id, key, call, nonce, seen.number, { kind: "card", signature }), title);
    if ((await nonceOf(id)) === nonce) throw fail("not-carried");
  }

  /** `call` in the name of `person`, signed by their card with the PIN. Answers the person after. */
  async function carry(person, call, pin, title) {
    // Their turn has passed: it arrived the first time, or the card was used elsewhere.
    if ((await nonceOf(person.id)) !== person.nonce) throw fail("counted");
    const seen = await D.justMade();
    const hash = await challenge(person.id, person.nonce, seen, call);
    const signature = await withCard(async (card) => {
      const key = await card.key();
      if (!key || K.hex(key.public) !== K.hex(person.key.public)) throw fail("other-card");
      return card.sign(pin, hash);
    });
    await send(person, seen, call, signature, title);
    return look(person.key);
  }

  /**
   * Makes a new card somebody's, with the PIN they chose, and opens their
   * account – with one touch. A card that was made and whose account never
   * opened, because the network was gone or the card was taken away, goes on
   * from there, with its PIN.
   */
  async function begin(pin, title) {
    const call = C.openAccount(), seen = await D.justMade();
    const { person, signature } = await withCard(async (card) => {
      const had = await card.key();
      const waits = had && !(await D.read(C.at.capitaAccount(K.accountOf(had))));
      const key = waits ? had : await card.make(pin);
      const made = { key, id: K.accountOf(key), nonce: 0 };
      return { person: made, signature: await card.sign(pin, await challenge(made.id, 0, seen, call)) };
    });
    await send(person, seen, call, signature, title);
    return look(person.key);
  }
  /** The same account once more, if the network was gone when the card was made. */
  const open = (person, pin, title) => carry(person, C.openAccount(), pin, title);

  // What an own operation did shows in the number of moves (core/device.js,
  // moved): the person after, `came` true if it did something.
  async function moved(person, call, pin, title) {
    const { account, spentCents } = await look(person.key);
    const after = await carry(person, call, pin, title);
    return { ...after, came: (after.account?.moves ?? 0) > (account?.moves ?? 0), spentBefore: spentCents };
  }

  /** Pays `cents` to the account `to` (hex). */
  async function pay(person, to, cents, pin, title) {
    if (cents > person.payCents) throw fail("too-much");
    await D.fit(person.id, false, title);
    await D.fit(K.fromHex(to), false, title);
    const after = await moved(person, C.transfer(K.fromHex(to), cents), pin, title);
    if (!after.came) throw fail("not-paid");
    // Another sum went out today: a payment sent before this one arrived in its place.
    if (after.spentCents !== after.spentBefore + cents && after.spentCents !== cents) throw fail("counted");
    return after;
  }

  /** Fetches what is due; `came` false if nothing was. */
  async function claim(person, pin, title) {
    await D.fit(person.id, true, title);
    return moved(await look(person.key), C.claim(), pin, title);
  }

  /** Brings the answer of the identity service to the account of the card. */
  async function present(person, said, pin, title) {
    const answer = await D.addressed(person.id, said);
    // Without a document the date of birth stays what it was; the ledger refuses another.
    if (answer.claim.level < 2) {
      const born = C.decodeAccount(await D.read(C.at.capitaAccount(answer.from ? K.fromHex(answer.from.slice(2)) : person.id)))?.born;
      if (born && born !== answer.claim.born) throw Object.assign(fail("other-birthday"), { born });
    }
    const after = await carry(await look(person.key), C.claimCall(answer), pin, title);
    const held = C.decodeCredential(await D.read(C.at.credential(person.id)));
    const here = held?.issuedAt === answer.claim.issuedAt;
    if (!here && !(answer.call === "credential.requestMove" && after.movesAt)) throw fail("not-taken");
    return after;
  }

  /** Who gave their word for `who` (hex): { helper, others, mine, done } – done: the ledger counted them with a claim. */
  async function words(who) {
    const id = K.fromHex(who);
    const [said, stand, family] = await Promise.all([at.words(id), at.vouched(id), at.family(D.account())].map(D.read));
    // What counts is what the ledger will count (`Family::counts`).
    const counts = async (w) => w.at + rules.vouching.withinSecs > now() && (await D.read(at.barred(K.fromHex(w.by)))) === null
      && (!w.helper || decodeHelper(await D.read(at.helper(K.fromHex(w.by)))) > now());
    const all = decodeWords(stand ?? said), good = stand ? all : await Promise.all(all.map(counts));
    const list = all.filter((w, i) => good[i]), me = K.hex(family ?? D.account());
    return {
      helper: list.some((w) => w.helper), others: list.filter((w) => !w.helper).length,
      mine: list.some((w) => w.by === me), done: !!stand,
    };
  }
  const gave = async (who, before) => {
    const after = await words(who);
    if (after.helper === before.helper && after.others === before.others) throw fail("no-word");
    return after;
  };
  /** This phone's holder gives their word for `who` (hex). */
  async function vouch(who, title) {
    const before = await words(who);
    if (before.mine) return before;
    await D.act(vouchCall(K.fromHex(who)), title);
    return gave(who, before);
  }
  /** The holder of a card does. */
  async function vouchWith(person, who, pin, title) {
    const before = await words(who);
    await carry(person, vouchCall(K.fromHex(who)), pin, title);
    return gave(who, before);
  }

  return { mayCarry, isHelper, look, read, begin, open, pay, claim, present, words, vouch, vouchWith };
}
