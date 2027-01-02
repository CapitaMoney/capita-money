// SPDX-License-Identifier: AGPL-3.0-only
// Every English text the app shows, as the key of the language tables
// (lang/<lang>.json, ADR 0047): the words of the screens' markup (as
// core/lang.js reads them), every t("…") in the code, and the texts kept in
// lists that the screens put into the language. tests/lang.test.mjs checks
// each table against it. Run: npm run lang -- de (lists what the table lacks
// and what it has too much).
import { readFileSync, readdirSync, statSync } from "node:fs";
import { key, hasWords, SAID } from "../core/lang.js";
import { ROOMS } from "../core/words.js";
import { SAYS } from "../core/lock.js";
import { DOORS } from "../doors/list.js";
import { FEATURES } from "../features/list.js";
import { KINDS, OTHER } from "../features/wallet/logic.js";
import { STEP, FAULT } from "../features/voting/trustee.js";
import * as MARKET from "../features/market/names.js";
import { STATES_OF_THINGS, THINGS } from "../features/market/things.js";
import { SURE } from "../features/market/logic.js";
import * as CASES from "../features/cases/names.js";
import { OUTCOMES as REPORTS } from "../features/report/report.js";
import { TOPICS } from "../features/voting/topics.js";
import { WORDS as STATISTICS_WORDS } from "../features/statistics/page.js";
import { KIND_NAMES } from "../features/chat/rules.js";
import { STOPS } from "../features/tour/stops.js";
import { ASK } from "../native/film.js";
import { DIDIT } from "../native/verify.js";
import { WHY } from "../native/unlock.js";
import { refusalWords } from "../chain/calls.js";

const here = (p) => new URL(`../${p}`, import.meta.url);
const read = (p) => readFileSync(here(p), "utf8");
const filesOf = (dir) => readdirSync(here(dir)).flatMap((f) =>
  statSync(here(`${dir}/${f}`)).isDirectory() ? filesOf(`${dir}/${f}`) : f.endsWith(".js") ? [`${dir}/${f}`] : []);

/** The texts of a piece of markup that have words, as core/lang.js puts them into the language. */
export function markupKeys(html) {
  const text = html.replace(/<!--[\s\S]*?-->/g, "").replace(/<(script|style)[\s\S]*?<\/\1>/g, "");
  const out = [];
  for (const [, t] of text.matchAll(/>([^<]+)</g)) out.push(key(t));
  for (const [, , v] of text.matchAll(new RegExp(`\\s(${SAID.join("|")})="([^"]*)"`, "g"))) out.push(key(v));
  return out.filter(hasWords);
}

/** The literal texts of t("…") and t(`…`) in a piece of code. */
export function codeKeys(code) {
  const out = [];
  for (const [, q, body] of code.matchAll(/\bt\(\s*(["`])((?:\\.|(?!\1)[^\\])*)\1/g)) {
    if (q === "`" && body.includes("${")) throw new Error(`t(\`${body}\`): a text with \${…} cannot be looked up; write {name} and pass it`);
    out.push(q === '"' ? JSON.parse(`"${body}"`) : body);
  }
  return out;
}

/** Every key, each once, in the order the app's files name them. */
export async function allKeys() {
  const modules = await Promise.all(FEATURES.map((id) => import(`../features/${id}/index.js`)));
  const keys = [
    ...markupKeys(read("index.html")),
    ...modules.flatMap((m) => [m.html ?? "", ...Object.values(m.parts ?? {})].flatMap(markupKeys)),
    ...modules.flatMap((m) => (m.manifest.entries ?? []).map((e) => e.label)),
    ...Object.values(ROOMS), ...Object.values(SAYS).flat().filter(Boolean),
    ...DOORS.map((id) => JSON.parse(read(`doors/${id}.json`))).flatMap((d) => [d.name, d.sentence]),
    ...["core", "native", "features"].flatMap(filesOf).flatMap((f) => codeKeys(read(f))),
    // Lists the screens put into the language as they show them.
    ...Object.values(KINDS).map((k) => k.line), OTHER,
    ...STOPS.map((s) => s.sentence), ...KIND_NAMES, ...STATISTICS_WORDS,
    ...Object.values(STEP), ...Object.values(FAULT), ...Object.values(TOPICS), ...Object.values(ASK), DIDIT, ...Object.values(WHY),
    ...Object.values(MARKET.CATEGORIES).map(([, name]) => name), ...MARKET.DOORS.map(([, name]) => name), MARKET.OTHER,
    ...Object.values(THINGS).flat(), ...STATES_OF_THINGS,
    ...[MARKET.NONE, MARKET.LABELS, MARKET.WHY, MARKET.FIELDS, MARKET.STATES, MARKET.STAGES, MARKET.FILE_KINDS, MARKET.TICKET, MARKET.AGE_WORDS, MARKET.CASE, SURE].flatMap(Object.values),
    ...[CASES.ABOUT, CASES.ANSWERS, CASES.SIDES].flatMap(Object.values).flat(), ...[CASES.OUTCOMES, CASES.BEFORE, CASES.REPORTED, CASES.CAUSES, REPORTS].flatMap(Object.values), CASES.BOARD,
    refusalWords({ data: "Custom error: 32" }), refusalWords({ data: "Custom error: 33" }), refusalWords({ data: "Custom error: 34" }), refusalWords({}),
  ];
  return [...new Set(keys)];
}

/** The {names} a text fills in, sorted. */
export const slots = (text) => [...new Set(text.match(/\{\w+\}/g) ?? [])].sort();

if (import.meta.url === `file://${process.argv[1]}`) {
  const lang = process.argv[2] ?? "de";
  const table = JSON.parse(read(`lang/${lang}.json`));
  const keys = await allKeys();
  const missing = keys.filter((k) => !Object.hasOwn(table, k));
  const extra = Object.keys(table).filter((k) => !keys.includes(k));
  for (const k of missing) console.log(`missing: ${JSON.stringify(k)}`);
  for (const k of extra) console.log(`not used: ${JSON.stringify(k)}`);
  console.log(`${lang}: ${keys.length} texts, ${missing.length} missing, ${extra.length} not used`);
  process.exitCode = missing.length || extra.length ? 1 : 0;
}
