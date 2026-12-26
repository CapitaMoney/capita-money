// SPDX-License-Identifier: AGPL-3.0-only
// What the market needs per month: room at the hosts, traffic, room on the
// ledger and on each phone, for 100, 1 000 and 10 000 members (ADR 0190).
// Every number stands in USE or WEIGHTS and can be changed:
//   node tools/market-costs/costs.mjs            the table
//   node tools/market-costs/costs.mjs hours=30   with another habit
// WEIGHTS were measured by the rehearsal (runtime/src/tests/rehearsal.rs,
// lines "weighs …"); USE is assumed: nobody has used the market yet.

const KB = 1e3, MB = 1e6, GB = 1e9;

/** Assumed habits, per member and month unless it says otherwise. */
export const USE = {
  hosts: 3,          // hosts that each keep everything
  sellers: 0.3,      // share of members with something on the shelf
  things: 4,         // things a seller has on the shelf
  works: 4,          // digital works a seller has on the shelf
  photos: 3,         // photos of a thing
  changes: 2,        // times a seller changes the shelf
  buysWorks: 2,
  buysThings: 1,
  again: 1.3,        // times a bought work is fetched (second phone, taken off and wanted again)
  tastes: 20,        // free samples listened to or looked at
  looks: 60,         // offers opened, with one photo each
  hours: 5,          // hours of listening on tickets
  rounds: 60,        // times the app looks for new offers
  hold: 1.5,         // files of ended offers stay 30 days: room for them on top
};

/** Bytes. The first block is measured, the second follows from the rules or is assumed. */
export const WEIGHTS = {
  offer: 130,        // without the seller's words
  list: 460,         // a seller's signed list
  head: 72,          // one line per seller, asked of every host in every round
  letter: 480,
  answer: 510,
  sale: 600,         // an open sale on the ledger; kept 30 days after its end
  steps: 250 + 2 * 150, // a purchase, "sent" and "received" on their way into blocks

  words: 400,        // title and text of an offer
  photo: 150 * KB,
  work: 12 * MB,     // songs 5, books 2, pictures 8, now and then a film of 100
  sample: 0.5 * MB,
  listen: 96_000 / 8 * 3_600, // an hour at formats.sound.listen_kbps
};

/** EUR a month: the server as comparison pages named it in 2026 (80 GB, 20 TB of traffic); more room and traffic are guessed. To be checked before anybody pays. */
export const PRICES = { server: 9, serverDisk: 80 * GB, serverTraffic: 20e12, disk: 0.06 / GB, traffic: 1.5 / 1e12 };

export function costs(members, use = USE, w = WEIGHTS, p = PRICES) {
  const sellers = members * use.sellers, things = sellers * use.things, works = sellers * use.works, offers = things + works;
  const buys = members * (use.buysWorks + use.buysThings);
  const lists = offers * (w.offer + w.words) + sellers * w.list;
  const files = works * (w.work + w.sample) + things * use.photos * w.photo;
  const letters = buys * 2 * (w.letter + w.answer);
  const disk = lists + files * use.hold + letters;
  const down = {
    works: members * use.buysWorks * use.again * w.work,
    listening: members * use.hours * w.listen,
    samples: members * use.tastes * w.sample,
    photos: members * use.looks * w.photo,
    lists: members * (use.rounds * use.hosts * sellers * w.head + use.changes * sellers * w.list + lists * 0.3),
  };
  const given = Object.values(down).reduce((a, b) => a + b, 0);
  // Every host gets every new file once; through a relay on the same machine it passes the line twice, in and out.
  const uploads = works * 0.2 * (w.work + w.sample) * use.hosts;
  const each = given / use.hosts + uploads / use.hosts;
  const euro = p.server + Math.max(0, disk - p.serverDisk * 0.8) * p.disk + Math.max(0, each - p.serverTraffic) * p.traffic;
  return {
    members, offers, disk, given, down, each,
    evening: given * 8 / (30 * 86_400) * 4,       // four times the average
    phone: lists, round: use.hosts * sellers * w.head,
    ledger: buys * 2 * w.sale, blocks: buys * w.steps,
    euro: euro * use.hosts, perMember: euro * use.hosts / members,
  };
}

const size = (b) => (b >= 1e12 ? `${(b / 1e12).toFixed(1)} TB` : b >= GB ? `${(b / GB).toFixed(b < 10 * GB ? 1 : 0)} GB` : b >= MB ? `${(b / MB).toFixed(b < 10 * MB ? 1 : 0)} MB` : `${Math.round(b / KB)} KB`);
export function table(all) {
  const row = (name, of) => `| ${name} | ${all.map(of).join(" | ")} |`;
  return [
    row("members", (c) => c.members.toLocaleString("en-GB")), `|---|${all.map(() => "--:|").join("")}`,
    row("offers on the shelves", (c) => Math.round(c.offers).toLocaleString("en-GB")),
    row("room at each host", (c) => size(c.disk)),
    row("given out by all hosts, a month", (c) => size(c.given)),
    ...["works", "listening", "samples", "photos", "lists"].map((k) => row(`– of it ${{ works: "bought works", listening: "listening tickets", samples: "free samples", photos: "photos", lists: "lists of offers" }[k]}`, (c) => size(c.down[k]))),
    row("line needed in the evening, all hosts", (c) => `${Math.max(1, Math.round(c.evening / 1e6))} Mbit/s`),
    row("list of all offers on each phone", (c) => size(c.phone)),
    row("asked for in every round of the app", (c) => size(c.round)),
    row("sales on the ledger at any time", (c) => size(c.ledger)),
    row("into blocks, a month", (c) => size(c.blocks)),
    row("three rented servers, a month", (c) => `about ${Math.round(c.euro)} €`),
    row("– per member", (c) => `${(c.perMember * 100).toFixed(c.perMember < 0.1 ? 1 : 0)} cent`),
  ].join("\n");
}

if (process.argv[1] === new URL(import.meta.url).pathname) {
  const use = { ...USE };
  for (const a of process.argv.slice(2)) {
    const [k, v] = a.split("=");
    if (!Object.hasOwn(use, k) || !(Number(v) >= 0)) { console.error(`unknown: ${a}; there are ${Object.keys(use).join(", ")}`); process.exit(1); }
    use[k] = Number(v);
  }
  console.log(table([100, 1_000, 10_000].map((n) => costs(n, use))));
}
