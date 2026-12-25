# ADR 0151 – Upload tool: many digital works on sale in one go

Status: built 2026-12-25 (task 2.78), engine only. No screen (they come with task 2.56), nothing switched on, the market stays closed. Rules 13, 27, 28, 37. Builds on [ADR 0090](0090-market-offers.md) (offers), [ADR 0058](0058-registry-of-works.md) (registry), [ADR 0130](0130-large-files.md) (locked files), [ADR 0160](0160-formats-of-goods.md) (formats), [ADR 0161](0161-safety-of-files.md) (safety).

## Context
Rule 37 asks sellers to begin with a hundred small things for 1, 2, 3 … cents. Until now every work took its own way by hand: make the file ready, hand it in at the registry, send it to the check, lock it, publish an offer, bring the file to a host. For a hundred files that would have been some two hundred confirmations with the money key.

## Decision
1. **A queue in the phone's store** (`app/features/market/upload.js`). The seller picks files and says for each, or for all at once: title, words, category, label, language, price or price step, free sample. Then every file goes its own way: `waiting → ready → checking → registered → locked → on-shelf → done`, or `refused` with a reason. One that is refused stops none of the others.
2. **What counts is what the ledger, the hosts and the check say, not what the queue remembers.** Each step first asks what is there already. So a break is no special case: the test ends the app at every single thing it does (50 places for three files) and starts it again; each time all works are on sale, each with one entry in the registry.
3. **One signature hands in many works:** new call `works.offer_many` (up to 20, as many as may wait at once). Each work is judged alone; a refused one emits `NotOffered { item, why }`. What it costs is claimed for the worst case of each. Nothing about the rules changes: the same limits, bans and checks as for one.
4. **The limits stay as they are.**
   - `goods.open_offers` = 20 works of a seller waiting for the check. The queue moves in rounds of as many as there are places; the check of one takes seconds, so a round is over soon. A higher limit would only help somebody who floods the check.
   - `market.offers.changes_per_day` = 50 changed lists a day. A round is published as one changed list. A full shelf of 500 offers is 25 rounds: it fits into one day.
   - So a hundred files are five rounds and ten confirmations: one to hand in, one to publish, per round. Where held works take most of the places, a run hands in once and leaves the rest for the next one (`no-place`), instead of asking for a confirmation per file.
5. **Files are made ready in the app** by the code of ADR 0160 and 0161, as a WebAssembly module (`crates/capita-goods-wasm`, 3.1 MB packed, loaded only when somebody sells). Every file gets a worker of its own: a file made to harm, or simply too much for an old phone, ends its worker and not the app. After 20 minutes a file is given up. The module may ask the browser for nothing but randomness (the build checks that); words, e-books and Markdown go as they are.
6. **A work of somebody else is never handed in.** The registry would hold it, and after 14 days without a word that is a violation (rule 28). If the ledger knows the work as another seller's, the file is refused on the phone (`taken`). A work that was held, or whose time ran out, is not handed in again by itself either. If somebody else registers the same file in between, the queue reads that from the ledger, shows until when the seller can speak (`held`, `due`) and brings the objection (`object`); the ledger gets the hash of the words, the words go to who decides.
7. **Labels** say that a work is a piece of something or not finished: snippet, outtake, demo, draft, live, rehearsal, extra (`offer.rs` `LABELS`; offer version 4). A fixed list, because it can be translated and searched; a code is never used twice.
8. **A price step** `{ from, by }` gives the n-th picked file `from + n × by` cents: `{ from: 1, by: 1 }` is the corner of rule 37. The price is set when the files are picked, so a refused file leaves a gap and moves no other price.
9. **The free sample** is made by itself where the kind has one (30 seconds of a sound, a small picture, a piece of a film), or is a file of the seller, or there is none. The whole work is never its own sample.
10. **The key of a work is written down before an offer names the file,** and locks this work only (its name in the store is the work's hash, and the hash is checked first). Locked once more after a break, it is the very same file. The buyer gets the key when the seller marks the order as sent (`sent`), only if the payment is what the offer asked, and only after the ledger has the sale as sent: until then a buyer could cancel, and a key cannot be taken back. If the hosts are away just then, `sent` once more brings it.
11. **The check reads the file openly** (ADR 0058: it has to compare it). A no of the check may be its mistake: the file stays on the phone until the seller takes the entry out, and `change` asks once more. Two files in a row that do not get through mean that the check is away; one alone goes last from then on and holds up nobody. The phone brings it to the address the identity service names (`works` in `/v1/info`, new), over `https` only. Every answer may be read by the app at its own address (`access-control-allow-origin`, no cookies involved).
12. **Files wait in the phone's store** where it has room for twice their size, else in memory; then the seller is asked to pick them again after a break. What comes of the picked file has to be the same work, else it is not taken. Files lie there as they are, not sealed: they are on their way to be sold. They go as soon as a host has them and has given back one piece of each, drawn by lot; the originals stay where the seller has them.

## What a screen calls (2.56)
All of it hangs on `engine` of the market feature (`app/features/market/market.js`).

| call | for |
|---|---|
| `engine.labels()`, `engine.categories()` | the lists to choose from |
| `engine.upload.add(files, all)` | picked files, `all` = what holds for all of them; answers the entries, refused ones with `why` and `about` |
| `engine.upload.list()`, `.watch(fn)` | the queue, and every change of it |
| `engine.upload.run()` | on „put on sale": as far as it goes. Throws what stops all of them: `closed`, `refused` (the ledger does not let this seller), `not-kept`, no connection, a confirmation not given. The queue stays; calling it again goes on |
| `engine.upload.change(n, given)` | another title, price, file; `sure: true` after the seller looked at a `doubt` once more |
| `engine.upload.again(files)` | files picked again after a break (entries with `needsFile`) |
| `engine.upload.object(n, words)` | on an entry with `held` „same-file" or „alike": the seller says why the work is theirs, before `due`. Say where the words have to go |
| `engine.upload.remove(n)`, `.stop()` | out of the queue; pause |
| `engine.onSale()` | the own works on the shelf: offer, whether taken down, whether this phone has the key, what the upload still does |
| `engine.sent(order)` | sends the key and marks the order; `no-key`: the phone that put the work on sale has it |

Show before the seller publishes: `notes` (what was left out of a file), `others` (papers and sizes made besides; picked once more with `take` they are works of their own and go into a package, [ADR 0152](0152-packages.md)), the price of each file.

Reasons (`why`): those of the formats and the safety check (`damaged`, `program`, `too-large` …), of an offer (`field`, `banned`, `doubt`, `not-declared`), and of the queue: `empty`, `twice`, `taken`, `sample`, `too-many`, `too-much`, `ledger`, `lapsed`, `unreadable`, `forbidden`; waiting: `file`, `other-file`, `no-place`, `no-check`, `tomorrow` (too many unreadable files today), `same-file` and `alike` (held: `due`, `found.earlier`, `found.percent`), `objected`, `later`, or the code of a host.

The app builds do not carry the module yet: with the screens, `app/scripts/build-goods-wasm.sh` goes into the jobs that build the app (Android, iPhone, pages, phones).

## Measured
| | |
|---|---|
| WAV of two minutes to MP3 with sample, in Chrome on this project's laptop | 3.0 s, loading the module included |
| the module | 8.5 MB, 3.1 MB packed |
| confirmations for 100 files | 10 |
| cost of `offer_many` with 20 works | see `runtime/src/tests.rs`, `works.offer_many`: claimed cost covers the measured one |

## What the review found
Two fresh readers, one for the money and keys, one for the queue, tried to break it before the merge. Changed because of them, each with a test:
- **The key went out before the sale was bound.** A buyer could have cancelled and kept the work. Now the ledger comes first, and the module refuses the key as well (`Phone::send_key`).
- **A host that only says it has the file** would have made the phone let go of it: a piece is asked back.
- **A held work looked like one still being checked,** while 14 days ran towards a violation; and the check's answer was believed where the ledger had never got it.
- **An offer that no host took** counted as published after a restart. It is brought again now, without a new signature.
- **Two picks at once** mixed up their files; so could two files of one name and size picked again. What the seller asks for goes one after the other, and picked files are told apart by what is in them.
- **One file that breaks the connection** held up all others for good.
- **„Try again tomorrow" of the check** was read as a final no (new answer 429).
- **A device that joins another account** worked on with the queue of the old one.
- **The limit of one call** was 50, more than may ever wait; now 20.
- Smaller: the original goes only when the made file is really kept; a title changed later no longer spoils making a lost file again; a confirmation not given does not stop works that are further on; one answer of a node that is behind ends nothing; no run goes in circles.

## What this does not do
- **No screen, no words** for the reasons yet.
- **One work per offer.** The second paper size of a pattern, the lossless original, the big and the small picture are made and named, not sold by themselves; since [ADR 0152](0152-packages.md) the seller can pick the file once more for another of them, and sell both as a package.
- **Many files into one book** stay a job for the computer (`tools/book`).
- **Personal marks** (ADR 0163) are not connected: hosts keep the work without a mark. How the marked copy reaches the buyer is decided with the screens (`marks.handover`).
- **The key lives on the phone that locked the work.** Another phone of the seller sells by uploading the file once more: a new key, and the offer names a new file. Buyers of the old one still need the first phone.
- **A slot at the ledger** stays taken for up to 7 days when the check cannot read the file (`goods.check_within`); there is no call to withdraw.
- **Between publishing and the last file reaching a host** a buyer may have to wait some minutes.
- **Whoever controls the identity service names the address of the check,** and would receive works before they are sold. The ledger knows the key of the checking service; before the market opens the service should prove to the phone that it holds it (open, with the hosting of the check).
- **Offers of format 3 are not read any more** (format 4 has the label). Fine with test data; from `market.open` on, a new format has to read the old one.
- **Works above 100 MB** are not taken (`services/works` `MAX_FILE`).

## Alternatives
- *Raise `goods.open_offers` to 500:* one round instead of many, but also 500 works of one seller in front of everybody else's at the check.
- *A batch call for any calls:* more than is needed, and a new way for every other rule to be got round.
- *One changed list per work:* the day's limit would be reached at the 50th work.
- *Keep the made files as text in the core's small store:* 5 MB there; one song has more.
- *Refuse a whole pick when one file is bad:* simple, and the reason sellers hate upload forms.
