# Work-willingness factor – how much free money before people work less?

Research for Capita Money and the planned non-profit association Systemic Transformations e.V. (Freiburg, Germany). Draft v0.1, 2026-11-14, written with Claude (Anthropic); not peer-reviewed. Numbers marked „(Claude calc)“ are my own rough conversions, not from the studies.

## 1. Question and definition
Question: how much unconditional money can people get before they stop (or reduce) paid work – globally?
Proposed measure, so the answer can be compared across countries:

- **Transfer share** `s` = unconditional income per person as % of the local **median income per person** (World Bank PIP, after tax, PPP).
- **Work-willingness factor (WWF)** = % fall in paid work hours ÷ `s` (in %).
  - WWF 0 = no less work. WWF 0.1 = a transfer of 10 % of median income cuts paid hours by 1 %. Negative = people work *more*.
- Companion money measure from economics: **marginal propensity to earn (MPE)** = change in own earnings per 1 unit of transfer (−0.2 = each 1 € of transfer replaces 20 cents of earnings).

## 2. Short answer
1. **Up to ~25 % of local median income: no study finds less paid work.** Rich and poor countries, universal and targeted.
2. **~25–75 %: rich countries small cuts (0–5 % of hours, WWF ≈ 0–0.2), poor countries none or more work.** Cuts come mostly from young people (into education), new mothers (care) and second earners – not from prime-age main earners.
3. **Well above 100 %, permanent (large lottery wins): clear cuts** (MPE −0.1 to −0.5), yet most winners still keep working.
4. Nowhere does „stop working“ happen at scale: hypothetical surveys say 3–9 % would stop; real experiments show far less.
5. For Capita (rules v0.6: 4 × age Capita per year, same worldwide → age 18: 6/month, 30: 10/month, 65: ~22/month): in rich countries < 1–2 % of median income (WWF effect ≈ 0); at age 30 > 25 % of median in 21 poor countries, at 65 up to > 100 % in the poorest – where evidence points to no work reduction, and near-retirement cuts are wanted (pension role). **Work willingness is not the binding limit for an equal global amount at this level**; local prices and market acceptance are (open rules question).

## 3. Evidence
| Study (place, years) | Transfer | Share of local income | Design | Effect on paid work | Source |
|---|---|---|---|---|---|
| OpenResearch (Illinois + Texas, 2020–23) | $1,000/month, 3 years, low-income adults | 40 % of household income ($29,900) | RCT, 1,000 vs 2,000 | participation −4.2 pp (earlier version −2.0), −1–2 h/week; own income excl. transfer −$1,900/yr; MPE: individual −0.16, household −0.28; partners cut similar | [S1] |
| Pilotprojekt Grundeinkommen (Germany, 2021–24) | 1,200 €/month, 3 years | ≈ 70 % of German per-capita median (Claude calc) | RCT, 107–122 recipients | no significant change in work or hours; better mental health; critics: sample small | [S2] |
| Finland basic income (2017–18) | 560 €/month, unemployed only | ≈ 35 % of Finnish per-capita median (Claude calc) | RCT, 2,000 | employment +6 days (not significant) | [S3] |
| GiveDirectly UBI (rural Kenya, 2018–) | $0.75/day/adult ($1.88 PPP), 12 years | ≈ 60 % of Kenyan per-capita median (Claude calc, different PPP bases) | village RCT, ~5,000 long-term | labor supply unchanged; shift from wage work to own business; lump sums similar or larger effect | [S4] |
| Alaska Permanent Fund Dividend (1982–) | ~$1,000–2,000/person/year, permanent, universal | ≈ 4–8 % (Claude calc) | synthetic control | employment unchanged; part-time +1.8 pp (+17 %) | [S5] |
| Iran cash transfer (2011–) | universal, replaced subsidies | 28 % of median per-capita household income | panel | no fall in hours or participation; women + self-employed men up; youth down (education) | [S6] |
| US negative income tax experiments (1968–82) | guarantee ~50–150 % of poverty line, benefit withdrawn 30–70 % per $ earned | n/a | 4 RCTs | husbands −2 weeks full-time/yr (hours −5–10 %), wives −3 weeks (−17–20 %), youth −4 weeks; single mothers > −20 % | [S7] |
| Mincome (Dauphin, Canada, 1974–79) | guaranteed income, saturation site | n/a | quasi-experiment | hours −1 % men, −3 % married women, −5 % unmarried women; drop only new mothers + teenagers | [S8] |
| Eastern Cherokee casino payments (USA, 1996–) | ~$4,000+/person/year (unverified), permanent | n/a | quasi-experiment | parents did not work less, maybe more | [S9] |
| Stockton SEED (California, 2019–21) | $500/month, 2 years | n/a | RCT, 125 | full-time jobs 28 → 40 % vs control 32 → 37 % | [S10] |
| Swedish lotteries | large prizes | multiples of yearly income | natural experiment | lifetime MPE −0.11 (age 20: −0.17, age 60: −0.04); immediate, lasting, modest | [S11] |
| US lottery winners (tax data) | large prizes | wealth shock | event study | MPE ≈ −0.50 per $ per year; richer households cut more | [S12] |
| Massachusetts Megabucks | $15k vs $80k per year for 20 years | (mid-1980s) | survey | $15k/yr: no substantial change; $80k/yr: hours elasticity −0.20, participation −0.14 | [S13] |
| Dutch + Swedish lottery winners | various | – | panel / survey | cut hours, rarely leave work; < 12 % quit (Sweden) | [S14] |
| 7 RCTs, 6 developing countries | conditional + unconditional | various | re-analysis | no effect on work, men or women | [S15] |
| Review of cash transfers (developing) | various | – | narrative review | little or no change in adult work; exceptions: elderly, some refugees; business / job-search grants raise work | [S16] |
| 115 studies, 72 cash programs (low + middle income) | unconditional | – | Bayesian meta-analysis | **positive** effect on participation | [S17] |
| Surveys: Europe (Dalia 2016/2017), Germany (Splendid) | hypothetical UBI | – | surveys, 10–11k / 1k | 4 % / 3 % would stop; Germany at 1,000 €: 9 % | [S18] |

## 4. The curve (synthesis, Claude – hypothesis to test)
| Zone | Transfer share of local median | Rich countries | Poor countries | Evidence |
|---|---|---|---|---|
| 0 safe | ≤ 25 % | no measurable change (WWF ≈ 0) | none or more work | Alaska, Iran, developing-country RCTs |
| 1 mild | 25–75 % | hours 0 to −5 %, WWF 0–0.2, MPE −0.1 to −0.3 | none, shift to self-employment | OpenResearch, Germany, Finland, NIT, Kenya |
| 2 strong | ≥ 100 %, permanent | clear cuts, MPE up to −0.5; still majority keep working | no data | lotteries, Megabucks $80k |

Modifiers (consistent across studies):
- **Poverty raises work**: where cash relieves credit or liquidity limits, people invest and work more (Kenya, meta-analysis [S17], Stockton).
- **Permanence raises cuts**: 5-year NIT > 3-year NIT [S7]; lifetime wealth (lottery) > temporary.
- **Who cuts**: youth (→ education), new parents (→ care), second earners, older people near retirement. Prime-age main earners barely.
- **Universal vs targeted**: universal schemes add local demand → jobs (Alaska, Kenya) – offsets cuts.
- **Benefit withdrawal**: NIT cut aid as earnings rose (implicit tax) → part of its work drop was price effect, not income effect. A non-withdrawn UBI (Capita) should do better.

## 5. Global table
File [`median-income-by-country.csv`](median-income-by-country.csv) (164 countries, World Bank PIP via Our World in Data, median per person per day, 2021 int-$; price levels = PPP factor ÷ exchange rate, World Bank 2019–2025).
Assumptions: 1 Capita ≈ 1 € nominal; EUR/USD 1.10; US prices 2021 → 2025 ×1.15. Rough ±20 %. Flagged (exchange-rate distortions): Iran, Nigeria, South Sudan, Sudan, Liberia.

| Country | Median per person/month (int-$) | 10 Capita in % of median | 25 % of median in € (safe zone) |
|---|---|---|---|
| DR Congo | 40 | 57 % | 4 |
| Burundi | 61 | 46 % | 5 |
| Kenya | 98 | 29 % | 9 |
| Ethiopia | 106 | 24 % | 10 |
| India | 181 | 23 % | 11 |
| Bangladesh | 188 | 20 % | 13 |
| Indonesia | 206 | 16 % | 15 |
| China | 409 | 5 % | 51 |
| Brazil | 515 | 4 % | 62 |
| Mexico | 435 | 4 % | 61 |
| Poland | 1,182 | 1.5 % | 162 |
| Germany | 1,953 | 0.6 % | 410 |
| USA | 2,194 | 0.4 % | 573 |
| Switzerland | 2,186 | 0.4 % | 640 |

10 Capita/month is > 10 % of median in 59 countries, > 25 % in 21, > 50 % in 3 (Zambia, Mozambique, DR Congo).

## 6. What it means for Capita rules
- Amount (rules v0.6, rule 4: 4 × age per year, same worldwide; table above = age 30; scale ×0.6 for 18, ×2.2 for 65): work willingness is safe in all rich and middle-income countries (zone 0). In ~21 poorest countries working-age people reach zone 1, older ones zone 2 – evidence there says no work drop, rather more activity; cuts near retirement = intended pension role.
- Capita cannot be changed into euro and is worth only what local sellers accept → real value below nominal at start → effects even smaller.
- Real constraint in poor countries: local prices if Capita is widely accepted (Kenya found little inflation, unverified: ~0.1 %); and fairness („pro Kopf gleich“ vs. local value). Rule 4 already allows a later government cap on working-age years; country caps dropped 2026-11-13.
- Suggestion (Claude): keep equal amount; publish WWF zone per country and age group; trigger for a cap = a country reaching zone 2 for working ages by Capita's real purchasing power (measure via Study B), use local median, not GNI.

## 7. Gaps → research program of the e.V.
No study has: a permanent, universal UBI at ≥ 50 % of median in a rich country; one dose–response curve across many countries with the same instrument; long-run (> 5 years) behaviour. Capita can deliver all three.
- **Study A – dose-response field study**: verified members opt in; sponsors fund random top-ups (0 / 10 / 25 / 50 % of local median); short monthly in-app survey of hours (anonymous, outside the chain); pre-registered (AEA RCT Registry or OSF); ethics approval via university partner; open aggregated data. Fits the research purpose of the planned association and gives donors a reason.
- **Study B – natural variation**: same Capita amount = different share of income in 164 countries → observational WWF per country from aggregated statistics (planned statistics API; no personal data, only counts per country).
- Partners to ask: DIW Berlin (German pilot team), Uni Freiburg economics, J-PAL / IPA, GiveDirectly.
- Privacy: no hours or income data on chain; GDPR Art. 89 research rules (legal check pending).

## 8. Limits
- Studies differ in amount, duration, target group, measure; shares of income are my rough conversions.
- No experiment ran a permanent full UBI for a whole rich country.
- Several numbers taken from abstracts or summaries, not full papers (see Sources). Megabucks + Cherokee amounts unchecked.

## Sources
- [S1] Vivalt, Rhodes, Bartik, Broockman, Krause, Miller (2024): The Employment Effects of a Guaranteed Income, NBER WP 32719 – https://www.nber.org/system/files/working_papers/w32719/w32719.pdf
- [S2] DIW Berlin (2025-04-09): Pilotprojekt Grundeinkommen, Wochenbericht 15/2025 – https://www.diw.de/de/diw_01.c.945271.de/pilotprojekt_grundeinkommen__feldstudie_entkraeftet_mythos_von_der_sozialen_haengematte.html ; critique IW Köln – https://www.iwkoeln.de/presse/iw-nachrichten/dominik-h-enste-auf-duenner-datenbasis-zum-grossen-versprechen.html
- [S3] Kangas, Jauhiainen, Simanainen, Ylikännö (2020), Ministry of Social Affairs and Health Finland – https://stm.fi/en/-/perustulokokeilun-tulokset-tyollisyysvaikutukset-vahaisia-toimeentulo-ja-psyykkinen-terveys-koettiin-paremmaksi
- [S4] Banerjee, Faye, Krueger, Niehaus, Suri (2023): Universal Basic Income: Short-Term Results from a Long-Term Experiment in Kenya – https://conference.nber.org/conf_papers/f192616.pdf
- [S5] Jones, Marinescu (2022): AEJ: Economic Policy 14(2) 315–40 – https://www.aeaweb.org/doi/10.1257/pol.20190299
- [S6] Salehi-Isfahani, Mostafavi-Dehzooei (2018): Journal of Development Economics 135, 349–367 – https://econpapers.repec.org/RePEc:eee:deveco:v:135:y:2018:i:c:p:349-367
- [S7] Robins (1985), Journal of Human Resources 20(4) 567–582 – https://ideas.repec.org/a/uwp/jhriss/v20y1985i4p567-582.html ; Widerquist summary – https://widerquist.com/wp-content/uploads/2024/03/The-Negative-Income-Tax-experiments-of-the-1970s-103.pdf
- [S8] Hum, Simpson (1991); Forget (2011) – summary https://en.wikipedia.org/wiki/Mincome (secondary)
- [S9] Akee, Copeland, Keeler, Angold, Costello (2010), AEJ: Applied 2(1) – https://www.economics.uci.edu/files/docs/micro/f08/akee.pdf
- [S10] Martin-West, Castro Baker (2021), SEED first-year results – https://sp2.upenn.edu/guaranteed-income-increases-employment-improves-financial-and-physical-health/
- [S11] Cesarini, Lindqvist, Notowidigdo, Östling (2017), AER 107(12) 3917–46 – https://eml.berkeley.edu//%7Esaez/course/cesarinietalAER17.pdf
- [S12] Golosov, Graber, Mogstad, Novgorodsky (2024), QJE 139(2) 1321–95 – https://econpapers.repec.org/RePEc:nbr:nberwo:29000
- [S13] Imbens, Rubin, Sacerdote (2001), NBER WP 7001 – https://www.nber.org/papers/w7001
- [S14] Picchio, Suetens, van Ours, IZA DP 9472 – https://repec.iza.org/dp9472.pdf ; Furåker, Hedenus (Sweden), via https://onwork.substack.com/p/why-do-many-lottery-winners-continue (secondary)
- [S15] Banerjee, Hanna, Kreindler, Olken (2017), World Bank Research Observer 32(2) – https://www.hks.harvard.edu/centers/cid/publications/faculty-working-papers/debunking-stereotype-lazy-welfare-recipient
- [S16] Baird, McKenzie, Özler (2018), IZA Journal of Development and Migration – https://link.springer.com/article/10.1186/s40176-018-0131-9
- [S17] Crosta, Karlan, Ong, Rüschenpöhler, Udry (2024): Unconditional Cash Transfers: A Bayesian Meta-Analysis, NBER WP 32779 – https://www.nber.org/system/files/working_papers/w32779/w32779.pdf
- [S18] Dalia Research via basicincome.org – https://basicincome.org/news/2017/05/survey-of-11000-europeans-finds-68-would-vote-for-basic-income/ ; Splendid Research Germany (via same search, secondary)
- Data: World Bank Poverty and Inequality Platform via Our World in Data – https://ourworldindata.org/grapher/daily-median-income ; World Bank API PA.NUS.PPP, PA.NUS.FCRF – https://api.worldbank.org/v2/
