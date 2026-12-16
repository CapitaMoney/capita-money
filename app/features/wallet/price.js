// SPDX-License-Identifier: AGPL-3.0-only
// What a price could be in Capita (rule 2): by the price level of the country
// a person lives in (World Bank, prices.json) and today's exchange rate, so
// that one Capita buys everywhere about what one US dollar buys at the world's
// average price level – no country's money is the yardstick.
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

/** { currency, perUsd (local money today), ratio } for a country, or null. */
export function level(table, rates, country) {
  const [currency, ratio, official] = table?.countries?.[country] ?? [];
  const perUsd = currency && rates?.usd?.[currency.toLowerCase()];
  if (!(perUsd > 0) || perUsd / official > DRIFT || official / perUsd > DRIFT) return null;
  // The country's price level against the world's average.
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
