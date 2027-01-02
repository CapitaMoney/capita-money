# ADR 0161 – Safety: the check of files, reports, age marks

Status: built 2026-12-25 (task 2.85), the technical half. Nothing switched on; the market stays closed. Shown to buyers since 2026-12-26: [ADR 0183](0183-library-and-player.md). Rule 13 (banned goods). Builds on [ADR 0160](0160-formats-of-goods.md) (files), [ADR 0090](0090-market-offers.md) (offers, notices), [ADR 0058](0058-registry-of-works.md) (copyright check).

## Context
One harmful or stolen file hurts trust more than a missing feature. There is no server that could look at everything: works lie locked with hosts, and only sellers, buyers and the copyright check see them open.

## Decision
1. **One question, one function, everywhere the same:** `capita_safe::gate::pass(name, bytes, list)`. It says what a file is, or why it does not pass. A file passes only if a reader understands it from the first byte to the last. What nobody here knows does not pass; there is no list of dangerous kinds that would have to be complete. **Drawings, sheet music and films pass only sign for sign as our own writer writes them** (read, written again, compared): two programs cannot see two things in them. A file straight from another program is therefore refused with „make it ready first“; the seller's tool does that (ADR 0160).

| looked for | how |
|---|---|
| another file than the name says | the reader of the kind has to agree with the ending |
| two files in one | bytes behind the end; an archive behind a picture; a PDF inside a picture; gaps in an archive; names that differ between an archive's list and its pieces; notes and extra fields in an archive; bytes behind the end of a packed piece; a PDF that is not written the way our own writer does it; covers and files in the title of a sound |
| what starts by itself | macros, controls, DDE and OLE in letters and tables; JavaScript, program starts, hidden files, forms that are programs in PDF; scripts, forms, frames in e-books; scripts in SVG; G-code in 3MF; cells that calculate in CSV |
| what loads from outside | pictures, styles, templates, tables, pages, film parts from the web: whoever reads would be seen reading |
| bombs | limits for each piece and for all, counted while unpacking; for the drawings of a PDF and the rules of a drawing one sum for the whole file |

   Links that wait for a click stay, to the web or a mail address only; their hosts are returned, so that a screen can show them.
2. **Who asks:** the seller's device before an offer; the copyright check (`services/works`), in its closed-off process, before it compares (`safety.check_works`); hosts for free tastes; the buyer's device after unlocking and before opening. The last one decides: a buyer's phone need not trust anybody.
3. **Forbidden files** are known by SHA-256. The list is exchangeable (`safety.forbidden_list`: `none`, `sha256`) and empty; whoever runs a service brings it. Asked for are the file, every piece of an archive whatever its name, the tables inside a letter, the photos (JPEG) in a PDF and the pictures in a drawing. A service that should have a list and has none, or an empty one, does not start; works it remembers are read again after each start, so a longer list counts for them too.
4. **A report is a signed note** (`capita_market::report`): which offer, the offer as it was seen, why, in one's own words. It accuses somebody, so it goes sealed to those who decide and is never passed on among hosts. A report alone changes nothing, however many come: else ten friends could close any shop.
5. **Reports wait in a line:** harm to a child and malware first if a verified person says so, then what most verified people reported, then the oldest. One voice a person and offer, `safety.reports_per_day` a person. A crowd without verified people cannot push anything forward, and in a full line it makes room for any verified person. Time is the hour a report came, not the one in it.
6. **Who decides stays open.** The door for it is the trait `Deciders`, picked by name (`safety.deciders`): `none` (default) lets reports wait, `guards` takes the keys whose notices hosts obey already. The decision is the notice that exists (`capita_market::notice`): taken down, or looked at and left. Those who decide say which version of the offer they saw; a report cannot say it for them. *(Since [ADR 0196](0196-way-to-the-deciders.md): `safety.deciders` is gone, the board and the jury on the ledger decide, and hosts obey `Deciders.Offers`.)*
7. **An age mark per offer** (`safety.ages`: 0, 6, 12, 16, 18). The phone of whoever looks decides what is shown (`capita_market::age`), so nobody else learns an age. Careful defaults: minors do not see offers without a mark; whose age is not known sees only what is marked 0. Pornography is not sold at all (rule 13).

## What a screen calls (2.56, 2.14, 2.82)
- Before an offer and before opening: `gate::pass`. Show `Refusal::words` or own words for `Refusal::code`; show `Seen::hosts` before a link is followed.
- A text file is shown as text, never as a page, whatever is in it.
- Phones that show an e-book, a drawing or a PDF do so without scripts and without the net all the same: the check is the first wall, not the only one.
- Report button: `Report { … }.sign(key, audience)`, causes from `Cause::all()`; the bytes sealed to the desk like an order.
- Desk of those who decide: `Line::waiting()`, then `Notice::sign`, `Line::decide` with `Offer::hash` of what was looked at. After a restart: `Line::restore`.
- Lists of offers: `AgeRules::shown(offers, age)`; when selling: the mark as a choice, none chosen beforehand.

## What this does not do
- **No virus scanner.** It leaves no place where a program could stand in a known kind of file. A mistake in the reader's own program (a broken picture that crashes an old phone) is not found; that is why files made here are written anew (ADR 0160).
- **No judgement of pictures and words.** A hash finds the very same file only. Lists that find pictures of abuse by their looks (PhotoDNA and others) are given to checked organisations only, under contract; that needs an organisation and is not a question of code. The port is there.
- **PDF, MP3, FLAC and WAV may carry bytes nobody shows**; the check refuses what acts, not what merely lies there.
- Hosts cannot look into locked works. By design: they keep what they cannot read.
- The mark is the seller's word. A wrong one is a cause to report.

## Checked with
Files made by the tests: good ones of 24 kinds under every other name, with an archive behind them, with gaps, with scripts, programs, addresses hidden in numbers and entities; blind damage (`tools/hostile`). Everything the seller's tools make passes, also the marked copy of a buyer. „Harmful" files in the tests do nothing.

## What three reviews with fresh eyes changed
All tried to break it with files of their own (about 170). What they found had few roots, and those were pulled out rather than each file blocked:
- *Reading, throwing away, and passing the original:* the reader of drawings left out a script and let the file pass. Now only what the writer wrote passes.
- *Searching for words in a language with several spellings* (styles, entities, document types): other ways to an address than `url(` are refused altogether, names of letters outside a short list as well, remarks and orders in finished pages too.
- *A lenient reader:* the PDF reader skipped what it could not read; another program might read it. Now everything has to be read.
- *A limit for each part, none for the sum:* 40 KB became 2.6 GB. Now there is one sum.
- *One file, two lists:* a PDF can be read by its list of pieces, by an older list or by searching, and each way may show something else. Now a PDF passes only if it is, sign for sign, what our own writer makes of it (`pdf::written`), as drawings and scores do. In archives the list and the piece itself have to say the same.
- *Counting how often, not how much:* a long drawing shown 300 times counted 300. Now its length counts, also for letters and patterns made of drawings.
- *Looking for a word before looking at the style:* an attribute without `url(` was not looked at, though `\75rl(` is the same. Now every attribute that is no plain word or address is read as a style.
- *Too strict for honest tables:* „a := 5", „-ung (f.)" and „+49 (0)30 1234" pass again.
- *Believing whoever reports:* the time and the version in a report were taken as true.

## Alternatives
- *ClamAV or another scanner:* finds what is known, 1 GB of lists, C, no phone. A host may run one besides.
- *Hide an offer after so many reports:* quick against real harm, but a weapon against any seller. Open question for the owner.
- *Check on the host only:* hosts see locked works only.
