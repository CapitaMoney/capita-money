// SPDX-License-Identifier: AGPL-3.0-only
// Writes app/tests/call-vectors.json: the calls and storage addresses of
// app/chain/calls.js for fixed inputs. runtime/src/tests.rs decodes the
// same bytes with the runtime's own types; chain-read.test.mjs checks the
// file is what this script makes. Run: node app/tests/make-call-vectors.mjs
import { writeFileSync } from "node:fs";
import * as C from "../chain/calls.js";
import * as K from "../features/kudos/chain.js";
import * as M from "../chain/market.js";
import { hex } from "../chain/keys.js";

const h = (b) => "0x" + hex(b);
const fill = (n, v) => "0x" + v.repeat(n);
export function vectors() {
  const claim = {
    issuer: 7, serial: fill(16, "11"), subject: fill(32, "22"), subjectRef: fill(32, "33"),
    replaces: null, level: 1, residence: null, born: "1990-05-17", attributes: [], issuedAt: 1800000000, expiresAt: 1831536000,
  };
  const present = { call: "credential.present", from: null, claim, signature: fill(64, "44") };
  const moved = { call: "credential.requestMove", from: fill(32, "55"), claim: { ...claim, replaces: fill(32, "66"), born: null, expiresAt: null }, signature: fill(64, "77") };
  const proven = { claim: { ...claim, subjectRef: fill(32, "88"), born: null, attributes: [{ key: C.stepAttribute("bank-cent"), value: 1 }] }, signature: fill(64, "99") };
  const account = Uint8Array.from({ length: 32 }, (_, i) => i);
  const hardware = Uint8Array.of(2, ...Array.from({ length: 33 }, (_, i) => (i === 0 ? 3 : i)));
  const ed = Uint8Array.of(0, ...new Uint8Array(32).fill(9));
  const edProof = Uint8Array.of(0, ...new Uint8Array(64).fill(8));
  return {
    account: h(account),
    calls: {
      open: h(C.openAccount()),
      claim: h(C.claim()),
      transfer: { to: h(account), cents: 1250, call: h(C.transfer(account, 1250)) },
      catchUp: { account: h(account), from: 7, call: h(C.catchUp(account, 7)) },
      present: { answer: present, call: h(C.claimCall(present)) },
      requestMove: { answer: moved, call: h(C.claimCall(moved)) },
      prove: { answer: proven, call: h(C.proveCall(proven)) },
      addKey: { key: h(ed), possession: h(edProof), call: h(C.addKeyRaw(ed, edProof)) },
      removeKey: { key: h(hardware), call: h(C.removeKeyRaw(hardware)) },
      claimHome: h(C.claimHome()),
      takeHome: h(C.takeHome()),
      refuseHome: h(C.refuseHome()),
      kudosReserve: { key: h(account), cents: 1250, call: h(K.reserve(account, 1250)) },
      kudosClaim: { key: h(account), signature: fill(64, "88"), call: h(K.claim(account, new Uint8Array(64).fill(0x88))) },
      marketBuy: { seller: h(account), item: fill(32, "aa"), order: fill(32, "bb"), cents: 1250, call: h(M.buy({ seller: account, item: new Uint8Array(32).fill(0xaa), order: new Uint8Array(32).fill(0xbb), amount: 1250, delivery: "shipping" })) },
      marketSent: h(M.sent(300)),
      marketConfirm: h(M.confirm(300)),
      marketComplain: { reason: fill(32, "cc"), call: h(M.complain(300, new Uint8Array(32).fill(0xcc))) },
      marketCancel: h(M.cancel(300)),
      marketGiveBack: h(M.giveBack(300)),
      marketSettle: h(M.settle(300)),
      marketSettleMany: h(M.settleMany([300, 301])),
      worksEnter: h(M.enter([new Uint8Array(32).fill(0xaa), new Uint8Array(32).fill(0xbb)])),
      worksLeave: h(M.leave([new Uint8Array(32).fill(0xaa)])),
      worksOffer: { item: fill(32, "aa"), call: h(M.register(new Uint8Array(32).fill(0xaa))) },
      worksObject: { reason: fill(32, "cc"), call: h(M.object(300, new Uint8Array(32).fill(0xcc))) },
      worksReport: { item: fill(32, "aa"), reason: fill(32, "cc"), call: h(M.report(new Uint8Array(32).fill(0xaa), null, new Uint8Array(32).fill(0xcc))) },
      worksReportIn: { item: fill(32, "aa"), within: fill(32, "bb"), reason: fill(32, "cc"), call: h(M.report(new Uint8Array(32).fill(0xaa), new Uint8Array(32).fill(0xbb), new Uint8Array(32).fill(0xcc))) },
      worksPack: { works: [fill(32, "aa"), fill(32, "bb")], call: h(M.pack([new Uint8Array(32).fill(0xbb), new Uint8Array(32).fill(0xaa)])) },
      worksOfferMany: { items: [fill(32, "aa"), fill(32, "bb")], call: h(M.registerMany([new Uint8Array(32).fill(0xaa), new Uint8Array(32).fill(0xbb)])) },
    },
    storage: {
      keys: h(C.at.keys(account)),
      nonce: h(C.at.nonce(account)),
      homeClaim: h(C.at.homeClaim(account)),
      keyOwner: h(C.at.keyOwner(hardware)),
      credential: h(C.at.credential(account)),
      capitaAccount: h(C.at.capitaAccount(account)),
      balance: h(C.at.balance(account)),
      movedTo: h(C.at.movedTo(account)),
      personAccount: h(C.at.personAccount(account)),
      rulesCount: h(C.at.rulesCount()),
      rulesVersion: h(C.at.rulesVersion(3)),
      day: 20833,
      dayRecord: h(C.at.dayRecord(20833)),
    },
  };
}
if (import.meta.url === `file://${process.argv[1]}`) {
  writeFileSync(new URL("./call-vectors.json", import.meta.url), JSON.stringify(vectors(), null, 2) + "\n");
  console.log("written app/tests/call-vectors.json");
}
