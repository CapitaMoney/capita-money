// SPDX-License-Identifier: AGPL-3.0-only
// Writes features/wallet/prices.json: per country the currency and the price
// level ratio (PPP conversion factor / official exchange rate, same year),
// and the yardstick: the price level of the median person on earth.
// Numbers: © World Bank, World Development Indicators, CC BY 4.0. Currencies:
// Unicode CLDR. Run once a year: node scripts/price-levels.mjs
import { writeFileSync } from "node:fs";
import { medianLevel } from "../features/wallet/price.js";

// The World Bank's API answers 502 now and then: a few tries.
const get = async (url, tries = 5) => {
  const r = await fetch(url);
  if (r.ok) return r.json();
  if (tries <= 1) throw new Error(`${r.status} for ${url}`);
  await new Promise((done) => setTimeout(done, 3000));
  return get(url, tries - 1);
};
const series = async (id) =>
  (await get(`https://api.worldbank.org/v2/country/all/indicator/${id}?format=json&date=2019:2025&per_page=3000`))[1]
    .filter((x) => x.value > 0);
const [ppp, fx, people, cldr] = [
  await series("PA.NUS.PPP"),
  await series("PA.NUS.FCRF"),
  await series("SP.POP.TOTL"),
  await get("https://raw.githubusercontent.com/unicode-org/cldr-json/main/cldr-json/cldr-core/supplemental/currencyData.json"),
];
const rate = new Map(fx.map((x) => [`${x.country.id} ${x.date}`, x.value]));
const regions = cldr.supplemental.currencyData.region;
const countries = {};
for (const x of ppp.sort((a, b) => b.date - a.date)) {
  const cc = x.country.id;
  // World Bank aggregates have no currency in CLDR and drop out here.
  const currency = (regions[cc] ?? []).map((e) => Object.entries(e)[0])
    .filter(([, v]) => !v._to && v._tender !== "false").at(-1)?.[0];
  // Euro countries: the World Bank states PPPs in euro even for years before
  // a country joined, its exchange rates not – so the euro's rate is taken.
  const official = rate.get(`${currency === "EUR" ? "DE" : cc} ${x.date}`);
  if (countries[cc] || !official || !currency) continue;
  const ratio = x.value / official;
  // Outside these bounds the two series do not speak of the same money
  // (another currency, or an official rate far from the market's): left out.
  if (ratio < 0.05 || ratio > 2) continue;
  countries[cc] = [currency, Number(ratio.toPrecision(4)), Number(official.toPrecision(4)), Number(x.date)];
}
const sorted = Object.fromEntries(Object.entries(countries).sort(([a], [b]) => a.localeCompare(b)));
// The yardstick (rule 2, owner 2026-12-17): the price level of the person in
// the middle when all people in these countries are lined up by it – not the
// US's, not an average, not weighted by money spent, not by members.
const latest = new Map(people.sort((a, b) => a.date - b.date).map((x) => [x.country.id, x.value]));
const world = medianLevel(Object.entries(sorted).map(([cc, [, ratio]]) => [ratio, latest.get(cc) ?? 0]));
writeFileSync(new URL("../features/wallet/prices.json", import.meta.url),
  JSON.stringify({ source: "World Bank, World Development Indicators (PA.NUS.PPP / PA.NUS.FCRF / SP.POP.TOTL), CC BY 4.0", world, fields: ["currency", "ratio", "official rate", "year"], countries: sorted })
    .replace(/(\],)/g, "$1\n") + "\n");
console.log(`${Object.keys(sorted).length} countries, median person's price level ${world}`);
