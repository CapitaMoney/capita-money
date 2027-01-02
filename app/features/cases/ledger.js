// SPDX-License-Identifier: AGPL-3.0-only
// The cases of this person as the ledger has them (ADR 0196): those they are
// party to, the one they were drawn for, and for a member of the board all
// open ones. The words of both sides come sealed through the market's module
// (`words`, the bus's "market.hearing"). demo.js answers the same calls.
//
// A case for the screens: { subject, name, role ("party", "juror", "board"),
// jury, seats, answered (how many), counting (a jury has answered, its
// answers are being counted), mine (the own answer, or null; on a jury only
// that there is one), spoke
// (whether the own words are there), silent (parties without words), opened,
// until (seconds; null: no end), facts }. What is not with those who decide
// yet – a work somebody reported, its seller may answer – is one too, with
// `before`: "reported", "disputed", "missed" or "late", and no role but "party".
import * as Q from "../../chain/deciders.js";
import * as M from "../../chain/market.js";
import { fromHex, hex } from "../../chain/keys.js";

/** A shift of the ledger (`ShiftBlocks`), seconds. */
const SHIFT = 3600;
/** Most open cases the board's phones look at. */
const MOST = 300;
const fail = (code) => Object.assign(new Error(`cases: ${code}`), { code });
const now = () => Math.floor(Date.now() / 1000);

/** What came of a case, once it is off the ledger: a key of `OUTCOMES`, or null while nothing did. */
export function cameOf(subject, { purchase, held, work, offer, seller }) {
  switch (subject.kind) {
    case "sale": return purchase?.stage === "paid" ? "paid" : purchase?.stage === "refunded" ? (purchase.blamed ? "blamed" : "refunded") : null;
    case "offer": return offer === null || offer === undefined ? null : offer ? "down" : "stays";
    case "move": return "settled";
    default:
      if (["objected", "disputed", "late"].includes(held?.stage)) return null;
      if (work?.stolen) return "stolen";
      return work?.seller === seller || held?.stage === "checking" ? "sellers" : "others";
  }
}

/** `seal`: seals the answer of somebody drawn and answers the call (the voting feature, bus "voting.seal"). */
export function onLedger({ D, words, seal, wait = D.waitFor }) {
  const person = async () => hex(await D.read(M.at.first(fromHex(D.current().account))) ?? fromHex(D.current().account));
  const caseOf = async (subject) => Q.decodeCase(await D.read(Q.at.case(subject)));
  const read = {
    sale: async ({ id }) => ({ purchase: M.decodePurchase(await D.read(M.at.purchase(id))) }),
    async work({ id }, seller, item) {
      const held = M.decodeCase(await D.read(M.at.works(id))), of = held?.item ?? item;
      return { held, work: of ? M.decodeWork(await D.read(M.at.work(fromHex(of)))) : null, item: of, seller: held?.seller ?? seller };
    },
    offer: async ({ id }) => ({ offer: Q.decodeOutcome(await D.read(Q.at.offer(id))) }),
    move: async () => ({}),
  };
  const facts = ({ subject, seller, item }) => read[subject.kind === "late" ? "work" : subject.kind](subject, seller, item);

  function roleOf(c, me, board) {
    if (c.parties.includes(me)) return "party";
    if (c.jury) return c.votes.some((v) => v.by === me) ? "juror" : null;
    return board ? "board" : null;
  }
  async function view(subject, me, board, shift) {
    const [c, said] = await Promise.all([caseOf(subject), D.read(Q.at.said(subject)).then(Q.decodeSaid)]);
    const role = c && roleOf(c, me, board);
    if (!role) return null;
    const at = (when) => now() + (when - shift) * SHIFT;
    const own = c.votes.find((v) => v.by === me);
    return {
      subject, name: Q.nameOf(subject), role, jury: c.jury, seats: c.seats,
      answered: c.votes.filter((v) => v.answer !== null).length, counting: c.all, mine: own?.answer ?? null,
      spoke: said.some((s) => s.by === me), silent: c.parties.filter((p) => !said.some((s) => s.by === p)).length,
      opened: at(c.opened), until: role === "juror" && !c.all ? at(c.due) : null,
    };
  }
  /** Works of this seller somebody reported, as far as nobody opened a case. */
  async function ofWorks(me, open) {
    const under = await Promise.all([M.at.casesOf, M.at.missed].map((at) => D.under(at(fromHex(me)))));
    const all = await Promise.all(under.flat().map(async (a) => {
      const number = M.decodeNumber(await D.read(a)), c = M.decodeCase(await D.read(M.at.works(number)));
      if (!c?.finder || !["reported", "disputed", "missed", "late"].includes(c.stage)) return null;
      const subject = { kind: ["missed", "late"].includes(c.stage) ? "late" : "work", id: number }, name = Q.nameOf(subject);
      if (open.some((o) => o.name === name)) return null;
      return { subject, name, role: "party", before: c.stage, jury: false, seats: 0, answered: 0, counting: false, mine: null, spoke: false, silent: 0, opened: c.offered, until: c.due, item: c.item, seller: c.seller };
    }));
    return all.filter(Boolean);
  }
  /** Who is who of the parties, in the order of `SIDES`: [person]. */
  async function sides(subject, parties) {
    if (!["work", "late"].includes(subject.kind)) return parties;
    const { work } = await facts({ subject }), before = parties.slice(1).find((p) => p === work?.seller);
    return [parties[0], before ?? null, parties.slice(1).find((p) => p !== before) ?? null];
  }

  return Object.freeze({
    /** Every open case of this person. */
    async all() {
      const me = await person(), mine = Q.at.partyTo(me);
      const [partyTo, sits, board, shift] = await Promise.all([
        D.under(mine), D.read(Q.at.sits(me)).then(Q.decodeSubject), D.read(Q.at.board()).then(Q.decodeBoard), D.read(Q.at.shift()).then(Q.decodeShift)]);
      const onBoard = board.includes(me), open = Q.at.cases();
      const some = [...partyTo.map((a) => Q.subjectAt(a, mine)), ...(sits ? [sits] : []), ...(onBoard ? (await D.under(open, MOST)).map((a) => Q.subjectAt(a, open)) : [])];
      const once = [...new Map(some.map((s) => [Q.nameOf(s), s])).values()];
      const all = (await Promise.all(once.map((s) => view(s, me, onBoard, shift)))).filter(Boolean);
      return [...all, ...await ofWorks(me, all)];
    },
    /**
     * For a member of the board: { key (whether reports can be sealed to this
     * phone), all: [{ name, about, since, title, hash (of the offer as it was
     * seen, or as it is now), offer, reports: [{ cause, words, at, verified }],
     * others (whom a case names) }] }; null for everybody else. What is put to
     * the vote or decided is not there any more.
     */
    async reported() {
      const me = await person(), board = Q.decodeBoard(await D.read(Q.at.board()));
      if (!board.includes(me)) return null;
      const w = await words(), key = (await w.desk()).there;
      if (!key) return { key, all: [] };
      const all = await Promise.all((await w.reports.all()).map(async (r) => {
        const hash = r.about.kind !== "offer" ? null : /^0+$/.test(r.about.seen) ? r.offer?.hash ?? null : r.about.seen;
        if (hash) {
          const subject = { kind: "offer", id: hash };
          const [open, said] = await Promise.all([D.read(Q.at.case(subject)), D.read(Q.at.offer(hash))]);
          if (open || said) return null;
        }
        // Who reported it is not named on the ledger – but must not decide it either.
        const first = async (a) => hex(await D.read(M.at.first(fromHex(a))) ?? fromHex(a));
        const own = (await Promise.all(r.reports.map((x) => first(x.by)))).find((p) => board.includes(p));
        return {
          name: r.reports.map((x) => x.name).sort().join(), about: r.about, since: r.since, hash, offer: r.offer?.offer ?? null,
          title: r.offer?.offer.title ?? r.about.title ?? null, reports: r.reports.map(({ cause, words: text, at, verified }) => ({ cause, words: text, at, verified })),
          others: r.about.kind === "offer" ? [r.about.seller, ...(own ? [own] : [])] : [],
        };
      }));
      return { key, all: all.filter(Boolean) };
    },
    /** One case, or null: nobody opened it, or it is not this person's. */
    async one(subject) {
      const me = await person();
      const [board, shift] = await Promise.all([D.read(Q.at.board()).then(Q.decodeBoard), D.read(Q.at.shift()).then(Q.decodeShift)]);
      return view(subject, me, board.includes(me), shift);
    },
    facts,
    cameOf: async (kept) => cameOf(kept.subject, await facts(kept)),
    /** Whether the words of both sides can come to this phone. */
    ready: async () => (await (await words()).desk()).there,
    /** Names the phone's desk on the ledger, if it is not there. */
    async makeReady() {
      const w = await words(), desk = await w.desk();
      if (desk.there) return;
      await D.act(Q.setDesk(desk), "Open the papers");
      if (!await wait(async () => (await w.desk()).there, 30)) throw fail("refused");
    },
    /**
     * What was written: [{ side (its place in `SIDES`, or null: the board),
     * mine, words: { text, at, offer } | null }]. Brings what came meanwhile,
     * and hands on what is here to those who lack it.
     */
    async papers(subject) {
      const h = await (await words()).look(subject);
      if (!h) return null;
      const who = await sides(subject, h.parties);
      return h.said.map(({ by, mine, words: w }) => { const side = who.indexOf(by); return { side: side < 0 ? null : side, mine, words: w }; });
    },
    /**
     * The own words about it: opens the case, or answers the one that is
     * open. `about`: what the market's module needs to add the offer. A
     * seller whose work was reported first tells the registry that they
     * answer. `others`: whom the board names.
     */
    async speak(subject, text, about = {}, others = []) {
      // First what must be quick and cannot be done twice; the desk only
      // sends the words, which this phone has kept by then.
      const w = await words(), name = await w.write({ case: subject, text, ...about }), me = await person();
      if (["work", "late"].includes(subject.kind)) {
        const stage = async () => M.decodeCase(await D.read(M.at.works(subject.id)));
        const c = await stage();
        if (c?.seller === me && ["reported", "missed"].includes(c.stage)) {
          await D.act(M.object(subject.id, fromHex(name)), "Say your side");
          if (!await wait(async () => (await stage())?.stage !== c.stage, 30)) throw fail("refused");
        }
      }
      await D.act(await caseOf(subject) ? Q.say(subject, name) : Q.open(subject, name, others), "Say your side");
      if (!await wait(async () => Q.decodeSaid(await D.read(Q.at.said(subject))).some((s) => s.by === me), 30)) throw fail("refused");
      await this.makeReady();
      await w.look(subject).catch(() => {}); // the next look hands them on
    },
    /**
     * `said`: the number of the answer, or null: rather not. `jury`: whether
     * the screen asked for it as one of those drawn. Meanwhile the case may be
     * over, or the board's: then nothing is sent, for even a refused call
     * stands in a block for good, and with it an answer that was to be secret.
     */
    async answer(subject, said, jury) {
      const me = await person(), c = await caseOf(subject);
      const board = async () => Q.decodeBoard(await D.read(Q.at.board())).includes(me);
      if (!c || c.jury !== jury || !(jury ? c.votes.some((v) => v.by === me) : await board())) throw fail("refused");
      let call = Q.answer(subject, said);
      if (jury && said !== null) {
        const ballot = Q.decodeBallot(await D.read(Q.at.ballot(subject)));
        if (!ballot) throw fail("refused");
        call = fromHex(await seal({ genesis: D.current().audience, subject: Q.nameOf(subject), opened: c.opened, key: ballot.key, answers: c.answers, juror: me, said }));
      }
      await D.act(call, said === null ? "Rather not" : "Your answer");
      const seen = async () => {
        const c = await caseOf(subject), own = c?.votes.find((v) => v.by === me);
        return !c || (said === null ? !own : own?.answer !== null && own?.answer !== undefined);
      };
      if (!await wait(seen, 30)) throw fail("refused");
    },
  });
}
