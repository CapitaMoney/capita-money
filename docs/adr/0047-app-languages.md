# ADR 0047 – The app in English and German: the English text is the key, a table per language

Status: accepted (2026-12-21). Built: `core/words.js` (`t()`, `useLanguage`, `WORDS.lang` / `locale` / `decimal`), `core/lang.js` (the phone's language, the table, screens put into the language as the core places them), `lang/de.json` (441 texts), German help book `texts/help/de/` (signed package `content/help.de.json`, ADR 0041), `scripts/lang-keys.mjs` (`npm run lang -- de`), `tests/lang.test.mjs`. No runtime change. Task 2.60.

## Context
- Rule 25 (F1): the app speaks English and German. Until now every text was English, written straight into the markup of the screens and into the code (≈ 440 texts in the core, `native/` and nine features).
- The app's name and unit are never written out: texts say {app}, {unit}, {units} (rule 34, `core/words.js`).
- Long texts (help, rule explanations) are already signed Markdown packages per language (ADR 0041); the help feature asks for the phone's language first.
- Owner (2026-12-17, task 2.60): a text table per language, German beside English, the language follows the phone. German texts: Sie, no gendering.

## Options
- **A: the English text is the key.** Code and markup stay written in English; `t("To {who}", { who })` looks the text up in the table of the app's language (English → German) and fills it. A missing text stays English.
- **B: made-up keys.** `t("wallet.sent.to")` with an English and a German table. Every text gets a name, and the screens can no longer be read in the code.
- **C: the tables as signed content packages** (ADR 0041), fetched like the help.

Chosen: **A**, the table as a plain file shipped with the app. A keeps the screens readable and needs no second table for English. A test reads every text from the files and checks the table against it, so a text without German or a German line nobody uses fails the build; B's main advantage (a renamed text does not lose its translation silently) is covered that way. C would make the first start of a German phone depend on a mirror, and the table is small (≈ 10 KB gzip); the table stays one JSON file, so moving it into a package later changes only `core/lang.js`.

## Decision
1. **The language.** `core/lang.js` takes the first language of the phone (`navigator.languages`) the app speaks (`en`, `de`; `de-AT`, `de-CH` count as `de`), else English. It reads `lang/<lang>.json` once at start, before any feature is placed; English reads nothing. Without its table (offline before the first copy was kept) the app stays English. No switch in Settings: the phone decides, as the owner asked.
2. **The table.** `lang/de.json`: English text → German, nothing else, in the order the files name the texts. {names} in the German are the same as in the English (test). German never writes out the app's or unit's name and always says Sie (tests).
3. **Screens.** The core puts every screen into the language as it places it: each text with words, and the attributes people read or hear (`aria-label`, `placeholder`, `title`, `alt`, the theme button's `data-t-*`), then fills the names. A text of the markup is its key with its spaces folded to one. The core's own page (`index.html`) gets the same at start; the build fills the names only outside `<main>`, so the screens' texts stay keys (no screen shows before the core has placed the features).
4. **Code.** Every text the code shows goes through `t()` (`core.words.t` in features; `core/`, `native/` import it from `core/words.js`). Texts with a value write `{name}` and pass it – never `${…}` inside `t()`, which could not be looked up (the reader fails on it). Pure parts that tests run without a table (`logic.describe`, `money.statusNote`, `trustee.nextStep`, `faultWords`) take the translator as their last argument and answer English without it. Texts kept in lists (history kinds, trustee steps and faults, face-check moves, the Didit text, the chain's two refusals) are put into the language where the screen shows them; the reader names these lists. A test fails on a line that shows a capitalised English literal without `t()`.
5. **Numbers and dates.** Amounts follow the language: `12.50` / `12,50` (`L.formatCents(cents, W.decimal)`); the keys show the language's mark and still type a point; amounts typed by hand take either. Dates and country names use `W.locale` / `W.lang` (`en-GB`, `de-DE`) instead of a fixed `en-GB` or the browser's guess.
6. **Help.** The help book in German (`texts/help/de/`, same page names, so links between pages hold), packed and signed (`npm run content`); the help feature asks in the app's language first.
7. **What stays English.** Messages from the identity service or the node pass through as they come (t() finds them only if the table has them); developer-level errors of `chain/` (malformed values, light client) stay English.

## Consequences
- A new screen or text needs its German in the same change, or `npm test` fails; `npm run lang -- de` lists what is missing.
- A third language = `lang/<code>.json` + its code in `LANGUAGES` + `FORMS` (`core/words.js`) + its help book.
- German texts are Claude's translation of Claude's English drafts: owner texts (M7, M16, M17) are kept close to their English; the owner may correct any line in `lang/de.json`.
- The offline shell caches the German table for every phone (≈ 10 KB gzip).
