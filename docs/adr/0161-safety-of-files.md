# ADR 0161 – Safety: the check of files, reports, age marks

Status: built 2026-12-25 (task 2.85), the technical half. No screen, nothing switched on; the market stays closed. Rule 13 (banned goods). Builds on [ADR 0160](0160-formats-of-goods.md) (files), [ADR 0090](0090-market-offers.md) (offers, notices), [ADR 0058](0058-registry-of-works.md) (copyright check).

## Context
One harmful or stolen file hurts trust more than a missing feature. There is no server that could look at everything: works lie locked with hosts, and only sellers, buyers and the copyright check see them open.

## Decision
1. **One question, one function, everywhere the same:** `capita_safe::gate::pass(name, bytes, list)`. It says what a file is, or why it does not pass. A file passes only if a reader understands it from the first byte to the last. What nobody here knows does not pass; there is no list of dangerous kinds that would have to be complete.

| looked for | how |
|---|---|
| another file than the name says | the reader of the kind has to agree with the ending |
| two files in one | bytes behind the end; an archive behind a picture; a PDF inside a picture; gaps in an archive; names that differ between an archive's list and its pieces |
| what starts by itself | macros, controls, DDE and OLE in letters and tables; JavaScript, program starts, hidden files, forms that are programs in PDF; scripts, forms, frames in e-books; scripts in SVG; G-code in 3MF; cells that calculate in CSV |
| what loads from outside | pictures, styles, templates, tables, pages, film parts from the web: whoever reads would be seen reading |
| bombs | limits for each piece and for all, counted while unpacking |

   Links that wait for a click stay, to the web or a mail address only; their hosts are returned, so that a screen can show them.
2. **Who asks:** the seller's device before an offer; the copyright check (`services/works`), in its closed-off process, before it compares (`safety.check_works`); hosts for free tastes; the buyer's device after unlocking and before opening. The last one decides: a buyer's phone need not trust anybody.
3. **Forbidden files** are known by SHA-256. The list is exchangeable (`safety.forbidden_list`: `none`, `sha256`) and empty; whoever runs a service brings it. Pictures, sounds and films inside an archive are asked for as well. A service that should have a list and has none does not start.
4. **A report is a signed note** (`capita_market::report`): which offer, the offer as it was seen, why, in one's own words. It accuses somebody, so it goes sealed to those who decide and is never passed on among hosts. A report alone changes nothing, however many come: else ten friends could close any shop.
5. **Reports wait in a line:** harm to a child and malware first if a verified person says so, then what most verified people reported, then the oldest. One voice a person and offer, `safety.reports_per_day` a person. A crowd without verified people cannot push anything forward, and in a full line it makes room.
6. **Who decides stays open.** The door for it is the trait `Deciders`, picked by name (`safety.deciders`): `none` (default) lets reports wait, `guards` takes the keys whose notices hosts obey already. The decision is the notice that exists (`capita_market::notice`): taken down, or looked at and left.
7. **An age mark per offer** (`safety.ages`: 0, 6, 12, 16, 18). The phone of whoever looks decides what is shown (`capita_market::age`), so nobody else learns an age. Careful defaults: minors do not see offers without a mark; whose age is not known sees only what is marked 0. Pornography is not sold at all (rule 13).

## What a screen calls (2.56, 2.14, 2.82)
- Before an offer and before opening: `gate::pass`. Show `Refusal::words` or own words for `Refusal::code`; show `Seen::hosts` before a link is followed.
- A text file is shown as text, never as a page, whatever is in it.
- Report button: `Report { … }.sign(key, audience)`, causes from `Cause::all()`; the bytes sealed to the desk like an order.
- Desk of those who decide: `Line::waiting()`, then `Notice::sign`, `Line::decide`.
- Lists of offers: `AgeRules::shown(offers, age)`; when selling: the mark as a choice, none chosen beforehand.

## What this does not do
- **No virus scanner.** It leaves no place where a program could stand in a known kind of file. A mistake in the reader's own program (a broken picture that crashes an old phone) is not found; that is why files made here are written anew (ADR 0160).
- **No judgement of pictures and words.** A hash finds the very same file only. Lists that find pictures of abuse by their looks (PhotoDNA and others) are given to checked organisations only, under contract; that needs an organisation and is not a question of code. The port is there.
- **PDF and MP3 may carry bytes nobody shows**; the check refuses what acts, not what merely lies there.
- Hosts cannot look into locked works. By design: they keep what they cannot read.
- The mark is the seller's word. A wrong one is a cause to report.

## Checked with
Files made by the tests: good ones of 24 kinds under every other name, with an archive behind them, with gaps, with scripts, programs, addresses hidden in numbers and entities; blind damage (`tools/hostile`). Everything the seller's tools make passes, also the marked copy of a buyer. „Harmful" files in the tests do nothing.

## Alternatives
- *ClamAV or another scanner:* finds what is known, 1 GB of lists, C, no phone. A host may run one besides.
- *Hide an offer after so many reports:* quick against real harm, but a weapon against any seller. Open question for the owner.
- *Check on the host only:* hosts see locked works only.
