// SPDX-License-Identifier: AGPL-3.0-only
// What a price could be in Givens (rule 2): by the price level of the country
// a person lives in (World Bank, prices.json) and today's exchange rate, so
// that one Given buys everywhere about what one US dollar buys at the price
// level of the median person on earth (half of humanity lives cheaper, half
// dearer) – no country's money is the yardstick, and members play no part.
// The wallet and the market ask here (both features, so it is shared).
// A recommendation only: the seller sets the price, the ledger knows no rate.
//
// The rates are one public table (CC0) from a public server, read at most
// once a day and only for a person who has said where they live. The request
// carries nothing about them.
export const RATES_URL = "https://cdn.jsdelivr.net/npm/@fawazahmed0/currency-api@latest/v1/currencies/usd.min.json";
const DAY = 86400000;
const KEEP = 7 * DAY; // an older table gives no recommendation
// Today's rate this far from the rate of the price level's year: another
// currency, or a level too old to say anything.
const DRIFT = 5;

/** The table of price levels that comes with the app. */
export const levels = async (get = fetch) => (await get(new URL("prices.json", import.meta.url))).json();

/**
 * The yardstick: the price level of the person in the middle, when every
 * person on earth is lined up by the price level of their country.
 * `countries` = [[ratio, people], …].
 */
export function medianLevel(countries) {
  const sorted = countries.filter(([, n]) => n > 0).sort((a, b) => a[0] - b[0]);
  const half = sorted.reduce((sum, [, n]) => sum + n, 0) / 2;
  let passed = 0;
  for (const [ratio, n] of sorted) if ((passed += n) >= half) return ratio;
  return null;
}

/**
 * Where the person lives, until they say: the region of the phone's language
 * ("de-DE" → DE), if the table knows it. Nothing is asked of any server.
 */
export function guessCountry(table, languages = []) {
  for (const tag of languages) {
    let region;
    try { region = new Intl.Locale(tag).maximize().region; } catch { continue; }
    if (region && table?.countries?.[region]) return region;
  }
  return "";
}

/** { currency, perUsd (local money today), ratio } for a country, or null. */
export function level(table, rates, country) {
  const [currency, ratio, official] = table?.countries?.[country] ?? [];
  const perUsd = currency && rates?.usd?.[currency.toLowerCase()];
  if (!(perUsd > 0) || perUsd / official > DRIFT || official / perUsd > DRIFT) return null;
  // The country's price level against the median person's.
  return { currency, perUsd, ratio: ratio / table.world };
}

/** Local money (in hundredths) → the recommended Capita cents. */
export const toCapita = (l, localCents) => Math.round(localCents / (l.perUsd * l.ratio));
/** Capita cents → local money (in hundredths), for the buyer. */
export const toLocal = (l, cents) => Math.round(cents * l.perUsd * l.ratio);

/** A price in local money, "12,50" → 1250; large currencies need more digits. */
export function parsePrice(text) {
  const m = /^\s*(\d{1,12})(?:[.,](\d{0,2}))?\s*$/.exec(String(text));
  return m ? Number(m[1]) * 100 + Number((m[2] || "").padEnd(2, "0")) : null;
}

export function money(localCents, currency, locale) {
  return new Intl.NumberFormat(locale, { style: "currency", currency }).format(localCents / 100);
}

/**
 * The rates, from the device if read within a day, else read anew. Without a
 * connection a table up to a week old still serves; else null.
 */
export async function rates(store, now = Date.now(), get = fetch) {
  let kept = null;
  try { kept = JSON.parse(store.get("rates")); } catch { /* none yet */ }
  if (kept && now - kept.read < DAY) return kept;
  try {
    const r = await get(RATES_URL, { credentials: "omit", referrerPolicy: "no-referrer" });
    if (!r.ok) throw new Error(String(r.status));
    const usd = (await r.json()).usd;
    if (!usd) throw new Error("no rates");
    const fresh = { read: now, usd };
    store.set("rates", JSON.stringify(fresh));
    return fresh;
  } catch {
    return kept && now - kept.read < KEEP ? kept : null;
  }
}
