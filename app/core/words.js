// SPDX-License-Identifier: AGPL-3.0-only
// The two names the app shows, set here and nowhere else (rule 34, task
// 2.62): the app's name and the money's unit. Texts never write them out;
// they say {app}, {unit} (one) or {units} (amounts, plural), and fill() puts
// the names in – for the core's page when the app is built
// (scripts/build-www.mjs), for a feature's screens when the core places them
// (core/index.js). Code reads WORDS. The Android and iPhone shells keep the
// app's name in their own files; tests/words.test.mjs checks they agree.
const APP = "SysTr";
const NAMES = { app: APP, unit: "Given", units: "Givens", initial: APP[0],
  // Where the web app lives: kudos links (features/kudos) lead there.
  web: "https://systr.app/" };

/** "Open {app}" → "Open SysTr"; {initial} = the app's first letter (the round mark). */
export const fill = (text) => String(text).replace(/\{(app|unit|units|initial)\}/g, (_, k) => NAMES[k]);

/** The names and fill(): what a feature gets as core.words. */
export const WORDS = Object.freeze({ ...NAMES, fill });
