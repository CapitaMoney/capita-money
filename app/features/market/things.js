// SPDX-License-Identifier: AGPL-3.0-only
// What people often have to give or to sell, in one word each, by category
// (names.js; task 2.91, ADR 0187): so that a thing without a barcode is
// named by a tap instead of typed. Things only, no brands. English here, the
// screens put them into the language; lang/de.json has the German.
export const THINGS = Object.freeze({
  20: ["Kettle", "Teapot", "Pot", "Pan", "Plates", "Cups", "Glasses", "Cutlery", "Bowl", "Vase", "Lamp", "Mirror", "Clock", "Picture frame", "Cushion", "Blanket", "Bed linen", "Towels", "Curtains", "Carpet", "Chair", "Table", "Shelf", "Chest of drawers", "Bed", "Sofa", "Armchair", "Basket", "Jars", "Candle holder", "Plant", "Flowerpot", "Watering can", "Garden chair"],
  21: ["Jacket", "Coat", "Jumper", "T-shirt", "Shirt", "Blouse", "Dress", "Skirt", "Trousers", "Jeans", "Shoes", "Boots", "Hat", "Scarf", "Gloves", "Belt", "Bag", "Jewellery"],
  22: ["Phone", "Tablet", "Laptop", "Screen", "Keyboard", "Printer", "Headphones", "Loudspeaker", "Radio", "Record player", "Camera", "Television", "Charger", "Toaster", "Coffee machine", "Mixer", "Iron", "Vacuum cleaner", "Hairdryer", "Fan"],
  23: ["Novel", "Cookbook", "Non-fiction book", "Children's book", "Comics", "Records", "CDs", "Films on DVD", "Magazines", "Sheet music"],
  24: ["Soft toy", "Doll", "Toy car", "Building bricks", "Wooden toys", "Puzzle", "Board game", "Children's clothes", "Children's shoes", "Pram", "Child seat", "Cot", "High chair", "Balance bike"],
  25: ["Drill", "Hammer", "Saw", "Screwdrivers", "Pliers", "Spanners", "Toolbox", "Ladder", "Spade", "Rake", "Lawn mower", "Sewing machine"],
  26: ["Bicycle", "Bicycle helmet", "Ball", "Tent", "Sleeping bag", "Rucksack", "Suitcase", "Skis", "Ice skates", "Inline skates", "Skateboard", "Racket", "Yoga mat", "Dumbbells", "Guitar", "Keyboard instrument", "Fishing rod"],
  27: ["Knitted socks", "Knitted hat", "Quilt", "Pottery", "Candles", "Soap", "Necklace", "Earrings", "Painting", "Wood carving", "Basketwork", "Greeting cards"],
  39: ["Pet things", "Musical instrument", "Collection", "Office things", "Craft materials", "Fabric", "Wool", "Moving boxes", "Decorations"],
});

/** The state of a thing, best first; it stands as a line of its own in the seller's words. */
export const STATES_OF_THINGS = Object.freeze(["As good as new", "Good, was used", "Shows its age", "Needs repair"]);

const fold = (s) => String(s).toLowerCase().normalize("NFD").replace(/\p{M}/gu, "").replace(/ß/g, "ss");
/**
 * Things that go with what somebody typed so far: [{ name, category }], those
 * that begin with it first. `t` puts a word into the language.
 */
export function like(text, t, most = 6) {
  const q = fold(text).trim();
  if (q.length < 2) return [];
  const all = Object.entries(THINGS).flatMap(([c, list]) => list.map((en) => ({ name: t(en), category: Number(c) })));
  const at = (x) => { const f = fold(x.name); return f.startsWith(q) ? 0 : f.split(/[\s-]+/).some((w) => w.startsWith(q)) ? 1 : 2; };
  return all.filter((x) => at(x) < 2 && fold(x.name) !== q).sort((a, b) => at(a) - at(b)).slice(0, most);
}
/** The category the words of a title speak for: the longest thing named in it, or null. */
export function categoryOf(title, t) {
  const words = ` ${fold(title).replace(/[^\p{L}\p{N}]+/gu, " ").trim()} `;
  let found = null, long = 0;
  for (const [c, list] of Object.entries(THINGS)) for (const en of list) {
    const w = fold(t(en)).replace(/[^\p{L}\p{N}]+/gu, " ");
    if (w.length > long && words.includes(` ${w} `)) { found = Number(c); long = w.length; }
  }
  return found;
}
/** The seller's words with the line of a state at their start, in the place of another one. `states`: in the language. */
export function withState(text, state, states) {
  const rest = text.split("\n").filter((l) => !states.includes(l.trim())).join("\n").trim();
  return [state, rest].filter(Boolean).join("\n");
}
/** Which state stands in the words, or null. */
export const stateIn = (text, states) => { const lines = text.split("\n").map((l) => l.trim()); return states.find((s) => lines.includes(s)) ?? null; };
