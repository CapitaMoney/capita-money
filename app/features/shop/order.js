// SPDX-License-Identifier: AGPL-3.0-only
// An order of a shop, as its payment code names it and as the ledger has it
// (task 2.63, ADR 0091). The code is a claim of the shop's page; everything
// that counts is read from the ledger.
import * as M from "../../chain/market.js";
import * as C from "../../chain/calls.js";
import { fromHex, hex } from "../../chain/keys.js";
import { RULES } from "./rules.js";

const DAY = 86400;

/**
 * Where the order `code` (D.readCode, what "order") stands for this device's
 * account: { role, sale }. `role`:
 *   "seller"   it is this member's own shop (`sale` null: not paid yet)
 *   "buyer"    paid by this member
 *   "taken"    paid by somebody else
 *   "closed"   nobody can buy anything yet
 *   "unknown"  the shop's account may not sell: not verified, or not there
 *   "pay"      can be paid
 * `sale`: { number, …chain/market.js decodePurchase }.
 */
export async function look(D, code) {
  const me = hex(await first(D, D.account()));
  const shop = await first(D, fromHex(code.account));
  const own = hex(shop) === me;
  const at = await D.read(M.at.order(shop, fromHex(code.order)));
  if (at) {
    const number = M.decodeNumber(at);
    const sale = M.decodePurchase(await D.read(M.at.purchase(number)));
    if (sale) {
      const mine = hex(await first(D, fromHex(sale.buyer))) === me;
      return { role: own ? "seller" : mine ? "buyer" : "taken", sale: { number, ...sale } };
    }
  }
  if (own) return { role: "seller", sale: null };
  const open = await D.read(M.at.open());
  if (!(open ? open[0] === 1 : RULES.open)) return { role: "closed", sale: null };
  const seller = C.decodeAccount(await D.read(C.at.capitaAccount(fromHex(code.account))));
  if (seller?.status !== "active" || !seller.person || !seller.level) return { role: "unknown", sale: null };
  return { role: "pay", sale: null };
}

/** The first key an account ever had: a shop's orders are kept under it. */
async function first(D, account) {
  return (await D.read(M.at.first(account))) ?? account;
}

/** The purchase that pays the order: exactly what the code says. */
export const payment = (code) => M.buy({
  seller: fromHex(code.account), item: fromHex(code.item), order: fromHex(code.order), amount: code.cents, delivery: code.delivery,
});

/** What this member can do with a sale now: names of `ACTS`, the usual one first. */
export function choices(role, sale, now) {
  if (!sale) return [];
  if (role === "seller") {
    if (sale.stage === "waiting") return sale.delivery === "pick-up" ? ["giveBack"] : ["sent", "giveBack"];
    return sale.stage === "sent" || sale.stage === "complained" ? ["giveBack"] : [];
  }
  if (role !== "buyer") return [];
  switch (sale.stage) {
    case "waiting": return now >= sale.bought + RULES.sendWithinDays * DAY ? ["received", "cancel"] : ["received"];
    case "sent": return ["received", "complain"];
    case "complained": return ["received"];
    default: return [];
  }
}

/** Each step: the call, and the stages that show it was done. */
export const ACTS = Object.freeze({
  sent: { call: M.sent, done: ["sent"] },
  giveBack: { call: M.giveBack, done: ["refunded"] },
  received: { call: M.confirm, done: ["accepted", "paid"] },
  cancel: { call: M.cancel, done: ["refunded"] },
  complain: { call: M.complain, done: ["complained"] },
});

/** SHA-256 of what a complaint says; only this goes on the ledger. */
export const reason = async (text) => new Uint8Array(await crypto.subtle.digest("SHA-256", new TextEncoder().encode(text)));
