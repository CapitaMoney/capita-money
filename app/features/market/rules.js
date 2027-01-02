// SPDX-License-Identifier: AGPL-3.0-only
// The rules of the market the app follows, as in rules/alpha.toml (ADR 0034:
// values in the rules file, never chosen here). The module of the market
// reads this very object (crates/capita-market/src/door.rs).
// tests/market.test.mjs fails when it differs from the file.

/** Whether one can play at buying and selling in the demo while the market is closed (`app.market.play` of rules/app.toml). */
export const PLAY = false;

/** Whether the number of a barcode is sent to an open collection to learn its name (`app.market.lookup`). */
export const LOOKUP = false;
/** Whether a phone can be told to pass files on to others (`app.market.share`): so far there is only the screen. */
export const SHARE = false;
/** Whether the phone looks at the photo of a thing and proposes names (`app.market.look`): 8.5 MB, once. */
export const LOOK = true;

export const RULES = Object.freeze({
  /** Whether anything can be bought (`market.open`). */
  open: false,
  /** Days a seller's list holds after it was signed (`market.offers.days`). */
  days: 60,
  /** Offers of one seller (`market.offers.most`). */
  most: 500,
  /** Longest title and description (`market.offers.title_chars`, `text_chars`). */
  titleChars: 80,
  textChars: 4000,
  /** Photos of one offer, bytes of one photo, bytes of all photos of a seller. */
  photos: 8,
  photoBytes: 200000,
  sellerBytes: 40000000,
  /** Largest work and largest free sample, all files of a seller (bytes). */
  fileBytes: 105000000,
  sampleBytes: 5000000,
  sellerFileBytes: 2000000000,
  /** Changed lists a host takes from one seller a day. */
  changesPerDay: 50,
  /** Works of one seller that wait for the copyright check at the same time (`goods.open_offers`). */
  openOffers: 20,
  /** Days the earnings of a new work are held (`goods.earnings_hold`). */
  earningsHoldDays: 14,
  /** How a seller's files are made ready (`formats.*`), as crates/capita-formats reads it. */
  formats: Object.freeze({
    kinds: Object.freeze(["sound", "pictures", "things", "practical", "video"]),
    kbps: 192, speech_kbps: 64, listen_kbps: 96, taste: 30, sizes: Object.freeze([1080, 2560]), preview: 480, overlap: 10,
  }),
  /** Whose signed note takes an offer down (`market.offers.guards`). */
  guards: Object.freeze([]),
  /** From what age an offer is fit to be seen: the marks there are (`safety.ages`). */
  ages: Object.freeze([0, 6, 12, 16, 18]),
  /** Reports (`safety.report*`): the longest explanation, a day, kept by a host, days they can be read. */
  reports: Object.freeze({ chars: 1000, perDay: 5, waiting: 10000, days: 90 }),
  /** Paid on top of the price for packing and posting, in cents (`market.postage.effort_fee`). */
  effortFee: 300,
  /** The 1-cent corner (`market.corner.*`, ADR 0153): place n costs at most n steps. */
  corner: Object.freeze({
    /** Whether somebody who has not shown an ID may sell there. */
    withoutId: false,
    /** Places to begin with, places at most, cents per place. */
    places: 10,
    most: 100,
    step: 1,
    /** Days the earnings of a seller without an ID wait, from each purchase. */
    showIdWithinDays: 60,
    /** Whether such a seller needs a proven e-mail address. */
    needsEmail: true,
    /** All files of such a seller (bytes). */
    sellerFileBytes: 500000000,
  }),
  /** Days after its end in which the ledger still knows a sale that went well (`market.escrow.keep_ended`). */
  keepEndedDays: 30,
  /** Listening tickets (`market.tickets.*`, ADR 0154). */
  tickets: Object.freeze({
    /** Proposed to a seller: minutes, and cents. */
    lengthMinutes: 60,
    price: 10,
    /** Minutes of a ticket at most. */
    longestMinutes: 1440,
    /** Days in which its price comes off one purchase („keep this song"). */
    offWithinDays: 14,
  }),
  /** Seconds an account read from the ledger counts (`chat.chain_fresh_secs`, `chat.chain_stale_secs`). */
  chainFreshSecs: 60,
  chainStaleSecs: 3600,
  /**
   * What the law of one country bans: "country/what", or with "/sell" or
   * "/buy" behind it (`market.offers.countries`, ADR 0194). Empty for now.
   */
  countries: Object.freeze([]),
  /** What may not be offered: "reason/words", * = any letters (`market.offers.banned_words`). */
  bannedWords: Object.freeze([
    "money/*gutschein*", "money/*voucher*", "money/gift card*", "money/giftcard*", "money/*geschenkkarte*", "money/*guthabenkarte*",
    "money/prepaid card*", "money/prepaidkarte*", "money/paysafe*", "money/store credit", "money/bitcoin*", "money/*coin wallet*", "money/ethereum*",
    "money/crypto", "money/cryptocurrenc*", "money/krypto", "money/kryptowaehrung*", "money/usdt", "money/stablecoin*", "money/paypal*",
    "money/euro gegen", "money/euros for", "money/cash for", "money/bargeld", "money/gold bar", "money/gold bars", "money/goldbarren",
    "gambling/casino*", "gambling/lottery*", "gambling/lotto*", "gambling/*sportwette*", "gambling/betting*", "gambling/*gluecksspiel*",
    "gambling/raffle ticket*", "adult/porn*", "adult/xxx", "adult/erotic*", "adult/erotik*", "adult/nudes", "adult/onlyfans*",
    "adult/escort service*", "adult/escortservice*", "adult/sex", "weapons/firearm*", "weapons/handgun*", "weapons/pistol*", "weapons/revolver*",
    "weapons/rifle", "weapons/rifles", "weapons/ammunition*", "weapons/munition", "weapons/*schusswaffe*", "weapons/*sprengstoff*",
    "weapons/explosive*", "weapons/switchblade*", "weapons/springmesser", "drugs/cocaine", "drugs/kokain", "drugs/heroin", "drugs/cannabis*",
    "drugs/marijuana", "drugs/ecstasy", "drugs/mdma", "drugs/ketamin*", "drugs/*rezeptpflichtig*", "drugs/prescription drug*", "drugs/viagra",
    "drugs/ozempic", "drugs/zigaretten", "drugs/cigarettes", "drugs/tabak", "drugs/tobacco", "malware/malware*", "malware/ransomware*",
    "malware/keylogger*", "malware/spyware*", "malware/botnet*", "malware/exploit kit*", "malware/*passwort hack*", "copies/bootleg*",
    "copies/pirated", "copies/cracked", "copies/raubkopie*", "copies/warez", "copies/keygen*", "copies/counterfeit*", "copies/fake rolex",
    "copies/leaked", "law/stolen", "law/gestohlen*", "law/fake id*", "law/fake passport*", "law/forged passport*", "law/gefaelscht*",
    "law/ivory carving*", "law/elfenbeinschnitzerei*", "law/human kidney*", "law/human organ*", "law/account password*",
  ]),
});
