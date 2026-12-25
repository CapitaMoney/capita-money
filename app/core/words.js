// SPDX-License-Identifier: AGPL-3.0-only
// The words the app shows. Two names, set here and nowhere else (rule 34,
// task 2.62): the app's name and the money's unit. Texts never write them
// out; they say {app}, {unit} (one) or {units} (amounts, plural), and fill()
// puts the names in – for the core's page when the app is built
// (scripts/build-www.mjs), for a feature's screens when the core places them
// (core/index.js). Code reads WORDS. The Android and iPhone shells keep the
// app's name in their own files; tests/words.test.mjs checks they agree.
//
// And the language (rule 25, task 2.60, ADR 0047): every text is written in
// English, and the English text is its own key. A table per language
// (lang/<lang>.json, English → that language) gives the words; t() looks a
// text up and fills it. A text missing from the table stays English.
// core/lang.js picks the language from the phone and loads its table.
const APP = "SysTr";
const NAMES = { app: APP, unit: "Given", units: "Givens", initial: APP[0],
  // Where the web app lives: kudos links (features/kudos) lead there.
  web: "https://systr.app/" };

/** The names of the rooms (core/rooms.js, ADR 0180), one line each; their German stands in lang/de.json. */
export const ROOMS = Object.freeze({
  money: "Money",
  market: "Market",
  talk: "Talk",
  vote: "Vote",
  you: "You",
});

/** The languages the app speaks, English first (the texts are written in it). */
export const LANGUAGES = Object.freeze(["en", "de"]);
/** Per language: how dates are written and the mark between whole and cents. */
const FORMS = Object.freeze({ en: { locale: "en-GB", decimal: "." }, de: { locale: "de-DE", decimal: "," } });
let lang = "en";
let table = Object.freeze({});

/**
 * "Open {app}" → "Open SysTr"; {initial} = the app's first letter (the round
 * mark). With `vars`, {name} etc. too; other braces stay as they are.
 */
export const fill = (text, vars) => String(text).replace(/\{(\w+)\}/g, (all, k) =>
  vars && Object.hasOwn(vars, k) ? String(vars[k]) : ["app", "unit", "units", "initial"].includes(k) ? NAMES[k] : all);

/** A text in the app's language, filled: t("To {who}", { who }) → "An Anna". */
export const t = (text, vars) => fill(Object.hasOwn(table, text) ? table[text] : text, vars);

/** Sets the language and its table (core/lang.js); an unknown language means English. */
export function useLanguage(code, words = {}) {
  lang = LANGUAGES.includes(code) ? code : "en";
  table = Object.freeze(lang === "en" ? {} : { ...words });
}

/** The names, fill(), t() and the language: what a feature gets as core.words. */
export const WORDS = Object.freeze({
  ...NAMES, fill, t,
  /** "en" or "de": the language the app speaks now. */
  get lang() { return lang; },
  /** For dates and countries: "en-GB", "de-DE". */
  get locale() { return FORMS[lang].locale; },
  /** "." or ",": between whole units and cents. */
  get decimal() { return FORMS[lang].decimal; },
});
