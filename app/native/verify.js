// SPDX-License-Identifier: AGPL-3.0-only
// The document check from the app's side (ADR 0021): ask the identity
// service for a challenge, read the chip, film the movements, send both.
// The answer is the claim as the call the app sends to the chain
// (`credential.present`), or a refusal in plain words.

import { t } from "../core/words.js";
import { readChip } from "./chip.js";
import { filmMoves } from "./film.js";
import { faceCheck } from "./ondevice.js";
import { askHash, faceHolds, hex as hexOf, packet } from "./desk.js";
import { b64, preparePhone, requestDigest, unb64 } from "./phone.js";

async function post(url, body) {
  const r = await fetch(url, { method: "POST", headers: { "content-type": "application/json" }, body: JSON.stringify(body) });
  const j = await r.json().catch(() => ({}));
  if (!r.ok) {
    const e = new Error(j.message ?? `identity service: ${r.status}`);
    e.code = j.error ?? "service";
    // the face check (ADR 0038): may it be tried again, or is Didit next?
    e.retry = !!j.retry;
    e.didit = !!j.didit;
    // "Did you have a Capita account before?" (ADR 0051): answered with this
    e.question = j.question ?? null;
    throw e;
  }
  return j;
}

/** `GET /v1/info`: the service's settings – `faceCheck` says where the face check runs. */
export async function serviceInfo(service) {
  const r = await fetch(new URL("/v1/info", service));
  if (r.ok) return r.json();
  const why = await r.json().catch(() => ({}));
  throw Object.assign(new Error(why.message ?? `identity service: ${r.status}`), { code: why.error ?? "service" });
}

const hex = (b) => Array.from(b, (x) => x.toString(16).padStart(2, "0")).join("");

/**
 * `POST /v1/document/start`. Answers { session, nonce, chipNonce, validSeconds } (nonces in base64).
 * `helper`: this phone's own account (hex) when it checks somebody else (ADR 0022).
 */
export const documentStart = (service, account, ticket, helper) =>
  post(new URL("/v1/document/start", service), {
    account: hex(account), ...(ticket ? { ticket } : {}), ...(helper ? { helper } : {}),
  });

/**
 * `POST /v1/before`: the answer to "Did you have a Capita account before?",
 * asked when a finished check fits another account already (ADR 0051).
 * Answers the claim, as the check itself would have.
 */
export const answerBefore = (service, question, before) => post(new URL("/v1/before", service), { question, before });

/** `POST /v1/document/moves`: the steps of the challenge (movements, one blink), each try a new one. */
export const documentMoves = (service, session) => post(new URL("/v1/document/moves", service), { session });

/** `POST /v1/document/finish` with chip data (base64), pictures (data addresses) and the phone check. */
export const documentFinish = (service, session, chip, frames, phone) =>
  post(new URL("/v1/document/finish", service), {
    session, sod: chip.sod, dg1: chip.dg1, dg2: chip.dg2,
    ...(chip.dg14 ? { dg14: chip.dg14 } : {}), ...(chip.dg15 ? { dg15: chip.dg15 } : {}),
    ...(chip.active ? { active: chip.active } : {}),
    chipAuthenticated: !!chip.chipAuthenticated,
    frames, phone,
  });

/**
 * `POST /v1/document/finish` with the face check done on the phone (ADR 0038):
 * the photo only as its hashes, the pictures not at all – the outcome instead;
 * for face dedup (ADR 0030) the face print of the chip photo, never the photo.
 */
export const documentFinishPhone = (service, ...parts) => post(new URL("/v1/document/finish", service), finishBody(...parts));

const finishBody = (session, chip, dg2Digests, outcome, phone, print) => ({
  session, sod: chip.sod, dg1: chip.dg1, dg2Digests, outcome,
  ...(print ? { print } : {}),
  ...(chip.dg14 ? { dg14: chip.dg14 } : {}), ...(chip.dg15 ? { dg15: chip.dg15 } : {}),
  ...(chip.active ? { active: chip.active } : {}),
  chipAuthenticated: !!chip.chipAuthenticated,
  phone,
});

const opt = (text) => (text ? unb64(text) : undefined);
const pause = (ms) => new Promise((r) => setTimeout(r, ms));

/** What the person reads when the face check is to be done another way (rule 26, 35). */
export const DIDIT = "The face check did not succeed this time. Another way to check (a short video call with Didit) will be offered here; you can also try again later.";

/** The state of a check left at the front desk, `{ state: "waiting" | "done" | "gone", sealed }`. */
export const deskAnswer = (service, session, done = false) =>
  post(new URL("/v1/desk/answer", service), { session, ...(done ? { done } : {}) });

/**
 * The two ways a check goes in, with the same four steps: straight to the
 * identity service, or – its word has a `queue` – sealed to its front desk
 * (ADR 0056), where it is judged later. `finish` answers the claim, or
 * `{ waiting: { session, key, at } }`.
 */
const direct = ({ service, account, ticket, helper }) => ({
  start: () => documentStart(service, account, ticket, helper),
  moves: (session) => documentMoves(service, session),
  finish: (session, chip, dg2Digests, measured, phone, print) =>
    documentFinishPhone(service, session, chip, dg2Digests, measured.outcome, phone, print),
});

export function atDesk({ service, account, ticket, helper, rules, queue, before, keep }) {
  const ask = JSON.stringify({ account: hex(account), ...(ticket ? { ticket } : {}), ...(helper ? { helper } : {}) });
  const blind = hexOf(crypto.getRandomValues(new Uint8Array(32)));
  let signed = null, steps = null, had = false, tries = rules.tries ?? 3;
  return {
    async start() {
      // Asked before, not after: nobody waits for a question here (ADR 0051).
      had = await before();
      const s = await post(new URL("/v1/desk/start", service), { ask: await askHash(blind, ask) });
      signed = s.ticket;
      return s;
    },
    async moves() {
      if (tries-- <= 0) throw Object.assign(new Error("tries"), { didit: true });
      const m = await post(new URL("/v1/desk/moves", service), { ticket: signed });
      steps = m.signed;
      return m;
    },
    async finish(session, chip, dg2Digests, measured, phone, print) {
      if (!faceHolds(measured, rules)) {
        throw Object.assign(new Error(t("The face check did not succeed this time.")), { retry: tries > 0, didit: tries <= 0 });
      }
      const inside = { ask, blind, before: had, finish: finishBody(session, chip, dg2Digests, measured.outcome, phone, print) };
      const { sealed, key } = await packet(queue.key, signed.text, inside);
      const waiting = { session, key, at: Date.now() };
      // Kept first: if the reply gets lost on the way, the answer can still
      // be fetched and opened.
      keep(waiting);
      try {
        await post(new URL("/v1/desk/put", service), { ticket: signed, steps, sealed });
      } catch (e) {
        const there = await deskAnswer(service, session).catch(() => null);
        if (there?.state === "gone") keep(null); // it never arrived
        if (!there || there.state === "gone") throw e;
      }
      return { waiting };
    },
  };
}

/**
 * The whole check on one phone (ADR 0024): start (nonces), the phone's
 * session key, the chip, the movements, the film, the signed finish.
 * `say` shows requests on the screen. `seen({ print, models })` hands the app
 * the face print of the chip photo and the models that made it, for the looks
 * into the camera that open votes (ADR 0053): to keep on the person's own
 * phone once the check has passed; the service never gets it from here.
 */
export async function verifyWithDocument({ service, account, ticket, helper, key, video, say, camera, dedupConsent, trusted, before, keep, seen }) {
  const said = await serviceInfo(service);
  const info = trusted ? await trusted(said) : said;
  // The service keeps a face print only with consent (ADR 0030): asked again
  // here, as the service says now, before the chip is read.
  if (info.faceDedup && !dedupConsent) {
    throw Object.assign(new Error(t("The identity service now looks for second accounts. Agree to it above, then continue.")), { code: "consent" });
  }
  const rules = info.faceCheck;
  // A front desk never gets a picture (ADR 0056).
  if (info.queue && rules?.policy !== "phone") throw new Error(t("This identity service cannot take the check now. Please try again later."));
  if (rules?.policy === "phone") {
    const face = faceCheck();
    try {
      const who = { service, account, ticket, helper, rules };
      const way = info.queue ? atDesk({ ...who, queue: info.queue, before, keep }) : direct(who);
      return await onPhone({ service, way, key, video, say, camera, rules, face, dedup: !!info.faceDedup, seen });
    } finally {
      face.close();
    }
  }
  const { session, nonce, chipNonce } = await documentStart(service, account, ticket, helper);
  const phoneNonce = unb64(nonce);
  const phone = await preparePhone(phoneNonce);
  say(t("Hold your document to the back of the phone"), "chip");
  const chip = await readChip(key, chipNonce);
  // The steps are asked for only now: they hold a few minutes, holding a
  // document may take longer.
  const { steps, moves } = await documentMoves(service, session);
  await camera?.();
  const frames = await filmMoves({ video, moves: steps ?? moves, say });
  say(t("Checking …"), "wait");
  const digest = await requestDigest(phoneNonce, session, {
    sod: unb64(chip.sod), dg1: unb64(chip.dg1), dg2: unb64(chip.dg2),
    dg14: opt(chip.dg14), dg15: opt(chip.dg15), active: opt(chip.active),
    chipAuthenticated: !!chip.chipAuthenticated,
    frames: frames.map(unb64),
  });
  return documentFinish(service, session, chip, frames, await phone.prove(digest));
}

/** What a helper's account signs for one check of somebody without a document (`capita_issuer::vouched::helper_tag`). */
export const helperTag = (session) => new TextEncoder().encode(`capita vouched check v1\0${session}`);

/**
 * The check of somebody without any document on a helper's phone (ADR 0195):
 * the same film as with a passport, but no chip – in its place the phone signs
 * the date of birth the person says – and no photo: the print is the one of
 * the face before the camera. `sign(tag)`: the word of the helper's account.
 */
export async function verifyWithoutDocument({ service, account, ticket, helper, born, video, say, camera, trusted, sign }) {
  const said = await serviceInfo(service);
  const info = trusted ? await trusted(said) : said;
  const rules = info.faceCheck;
  if (info.queue || rules?.policy !== "phone" || !info.faceDedup || !info.checks?.includes("vouched")) {
    throw new Error(t("This identity service takes nobody in without a document now."));
  }
  const way = {
    start: () => post(new URL("/v1/vouched/start", service), { account: hex(account), helper, born, ...(ticket ? { ticket } : {}) }),
    moves: (session) => documentMoves(service, session),
    async finish(session, chip, dg2Digests, measured, phone, print) {
      // Nobody followed the steps: there is no face to send.
      if (!print) throw Object.assign(new Error(t("The face check did not succeed this time.")), { retry: true });
      return post(new URL("/v1/vouched/finish", service), { session, outcome: measured.outcome, print, phone, signed: await sign(helperTag(session)) });
    },
  };
  const chip = { sod: "", dg1: b64(new TextEncoder().encode(`capita vouched v1 ${born}`)), dg2: "", chipAuthenticated: false };
  const face = faceCheck();
  try {
    return await onPhone({ service, way, chip, video, say, camera, rules, face, dedup: true, didit: false });
  } finally {
    face.close();
  }
}

/**
 * The check with the face check on this phone (ADR 0038): the models are
 * fetched and checked first; the chip is read (unless `chip` stands for it
 * already); then up to `faceCheck.tries` challenges, each filmed, measured
 * here and sent as numbers with the phone key's signature. A failed try is
 * never final (rule 35): again, or Didit – which looks at documents (`didit`:
 * false for who has none).
 */
async function onPhone({ service, way, key, chip, video, say, camera, rules, face, dedup, seen, didit = true }) {
  say(t("Preparing the face check … (the first time it loads about 40 MB)"), "wait");
  await face.prepare(service, rules.models);
  const { session, nonce, chipNonce } = await way.start();
  const phone = await preparePhone(unb64(nonce));
  if (!chip) {
    say(t("Hold your document to the back of the phone"), "chip");
    chip = await readChip(key, chipNonce);
  }
  await camera?.();
  for (;;) {
    try {
      const { steps } = await way.moves(session);
      const frames = await filmMoves({ video, moves: steps, say });
      say(t("Checking on this phone …"), "wait");
      // Face dedup (ADR 0030): only the face print of the chip photo goes
      // along, signed with the rest; without dedup nothing of the photo.
      const measured = await face.measure(steps, rules, chip.dg2, frames, dedup || !!seen);
      seen?.({ print: measured.print, models: rules.models });
      const print = dedup ? measured.print : undefined;
      const { digest, dg2Digests } = await face.digest(nonce, session, chip, steps, measured.outcome, print);
      return await way.finish(session, chip, dg2Digests, measured, await phone.prove(unb64(digest)), print);
    } catch (e) {
      if (e.didit && didit) throw Object.assign(new Error(t(DIDIT)), { code: "didit" });
      if (!e.retry) throw e;
      say(t("{why} Once more, please.", { why: e.message }), "again");
      await pause(3000);
    }
  }
}
