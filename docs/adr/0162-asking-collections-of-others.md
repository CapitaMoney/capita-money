# ADR 0162: Asking collections of others about new works

**Status:** accepted, built, switched off · **Date:** 2026-12-25 · **Task:** 2.83 · Rules 27, 28; ADR 0058, 0161

## Context
The registry of works (ADR 0058) only knows what was offered here. Whoever offers a song from the radio first is „new". Before people without an ID may sell (corner of 2.75), new sounds should be compared with recordings known elsewhere.

## Decision
1. **A port, `services/works` `outside::Outside`:** it is asked about a sound, a picture or a text and answers with what is alike there. Who is asked stands in the rules by name (`safety.outside_sound`, `_pictures`, `_texts`); for pictures and texts only `none` exists so far.
2. **First collection: AcoustID** (`acoustid`), about recordings of music. It gets the print of the first two minutes (`capita_prints::AcoustPrint`, the same numbers its own tool makes) and the length in seconds. Never the file, its hash, its name, the seller or the case.
3. **A hit is a question, never an answer.** The owner of a song finds it there too: musicians enter their own works. So the finding is `Alike`, and the ledger does what it does with every „alike" already: the work is held and the seller asked. No objection within `goods.answer_time`: the offer lapses, **without a sanction**. Objection: a person decides; only if that person finds the work stolen does the ladder of rule 28 begin, as with every other objection. The hit alone never leads there; a test holds that. A seller who was cleared for a recording is not asked about the same one again for the next edition.
4. **What the ledger gets:** in place of an earlier work, the hash of the collection's name and the name of the recording there (`Hit::mark`). The registry has no work of that hash; the service's answer to the app tells which it is, with links for people. The service writes the hit down before it signs, and gives the answer again to whoever has the file of a held case: the app that lost it, the person who decides. It is hashed twice, so no file has that hash. Anybody who knows the recording can compute the mark: it says „this file sounds like that recording", nothing about a person beyond the open case.
5. **No answer is no „new".** If the collection cannot be asked, the check answers „later" and the case waits, up to `goods.check_within`. The same work asked again the same day gets the kept answer; on another day it is asked about again, without reading the file again. After any error nobody asks for a minute, so whoever tries again and again blocks nothing. One exception: AcoustID says that this very print cannot be compared (its codes 3 and 8). That will not change, so it counts as „nothing alike" and stands in the log.
6. **Asked last.** Only a work that is new here, passes the check of ADR 0161 and belongs to an open case is asked about. Sounds and films with sound only.
7. **The other side is a stranger too:** at most 1 MiB of answer, 10 seconds for the whole question whatever it hangs on, no redirects (they would carry the keys along), only `https` (or this very computer, for tests), names must look like names before they become links, shares between 0 and 1. An odd entry takes nothing from a good one, but alone it is no „nothing alike". Keys stand in files and never in a log.
8. **Off means off.** `safety.outside_sound = "none"`; no key exists, no call was ever made. Rules and configuration must say the same, or the service does not start.

| value | start | status |
|---|---|---|
| `safety.outside_sound` | `none` | default |
| `safety.outside_pictures`, `safety.outside_texts` | `none` | default, nobody built |
| `safety.outside_alike` | 80 % | default, not measured against the real AcoustID |
| `safety.outside_per_second` | 3 | AcoustID's limit |

## AcoustID: terms, prices, limits (read 2026-12-25 on acoustid.org and acoustid.biz)

| | |
|---|---|
| Who | AcoustID OÜ, Estonia |
| Free | open source projects and non-commercial use, 3 questions a second |
| Paid | commercial use: the first 10,000 searches free, then 50 € a month up to 1 million, 100 € up to 15 million, 500 € up to 150 million; no limit a second, ends monthly |
| Keys | one for the program; from 2027-01-01 also one of the user for every question |
| Too fast | HTTP 429, error 14: the service is silent for a minute |
| Data | CC BY-SA 3.0; the links to MusicBrainz CC0 |
| Kept there | address, program and question: logs 14 days, counts with addresses 90 days |
| Not found | general terms of use, a rule on keeping answers, the form of error answers |

Capita Money is open source, but sellers earn: whether that is „free" is for AcoustID to say. **Ask them before switching on.** Nothing is ever entered there: entries are public and stay.

## What it does not find
- Music nobody entered: small bands, audio books, sound effects, speech.
- Another speed or pitch, cover versions, live versions.
- A song in the middle of a longer sound: only whole recordings are found, from their beginning.
- Whether the seller may sell it. Only a person can ask for the contract.

## What a screen has to call
The answer of `POST /v1/check/<case>` has `outside: [{source, id, alikePercent, links}]` beside `found: "alike"`. The screen says: „This sounds like a recording known elsewhere. Is it yours, or may you sell it? Then object and say why." The word „stolen" has no place there.

## Not built
- Collections of pictures and texts: not looked for yet. The port takes the prints of `capita-prints`; a collection that wants the file itself would be a new decision, because the file would leave the house.
- Words on the decider's page (board, 2.54).

## Alternatives
- *Refuse at once on a hit:* hits musicians with their own songs first.
- *A copy of AcoustID's data on our server:* no question leaves the house, but a big collection to keep fresh; how big was not looked up. Possible later behind the same port.
- *The seller's phone asks:* a cheater's phone says what it likes, and the phone's address would go to a stranger.

## What a review with fresh eyes changed
A hit could be lost at midnight and the work become new; the time limit did not hold while the line was being locked; every error cost a full reading of the file and one of two places; a lost answer was lost for ever; two alike that waited over an hour could both become new. Each has its test now.
