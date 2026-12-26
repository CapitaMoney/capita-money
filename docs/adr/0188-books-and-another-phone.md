# ADR 0188 – Books and PDFs open in the app; the library on another phone

Status: built 2026-12-26 (task 2.92), the second half of [ADR 0183](0183-library-and-player.md). The market stays closed (`market.open = false`). Every choice is a default until the owner has seen it. Rules 7, 13, 37, 42. Builds on [ADR 0161](0161-safety-of-files.md) (safety of files), [ADR 0090](0090-market-offers.md) (offers and sealed answers), [ADR 0025](0025-hand-over-between-devices.md) (the hand-over box), [ADR 0028](0028-stopped-moves-and-locks.md) (moving an account) and [ADR 0130](0130-large-files.md) (passing files on).

## Context
A bought book or PDF could only be saved and opened with another app. And what opens a purchase, a secret made for each one, lay only on the phone that bought: with a new phone the library was empty.

## Decision: strangers' books and PDFs
**Nothing a stranger wrote reaches the screen as it is.** The Rust module reads the file in a worker of its own and writes something new:
- **A book** (`capita-formats`, `book.rs`): each page is read and written anew from a short list of elements that only set words. Looks, addresses, films, sounds, forms and scripts stay behind; a link becomes its words. A picture becomes a number, is checked and drawn again, and the app puts it in.
- **A PDF** (`leaf.rs`): a page leaves the module as dots and as plain words. The app draws a picture on a canvas; the words stand below it, for screen readers and for copying.

The safety check of ADR 0161 runs first, inside the same call (`reader.rs`), so no caller can forget it. All sizes have limits: pages, dots, letters, depth. On Android the shell puts its bridge to the phone into every frame of the app; the frame of a book refuses that script too, as the walk on the emulator showed. The frame shares its thread with the app, so a page of a book is also cut when it has too many elements, pictures or letters, in the middle of a paragraph if need be; a long table goes on in a second one, a table has at most 100 columns, and a table in a table becomes words.

**The closed-off frame all the same.** A book stands in an `<iframe sandbox="allow-same-origin">`: no script, no form, no way to another address, and its own content policy (`default-src 'none'`, pictures only from the memory of this window). `allow-same-origin` lets the app look in, to know where somebody stopped; without scripts nobody inside can look out.

**No screens of their own.** Books and PDFs open in the `viewer`. A book has its contents, one page at a time, and goes on where somebody stopped. Letter size and dark mode are the buttons that stand above every screen; the book follows them. A PDF opens as wide as the screen, zooms in five steps, and shows a page in its **true size**: a browser does not say how large a dot is, so the person lays a bank card on the screen once.

**It comes when it is needed.** `reader.js` and the module load with the first file that is opened, not with the start of the app.

### The engine for PDF: `hayro` 0.7.1, pinned
| | `hayro` | `pdf.js` | the phone's own viewer |
|---|---|---|---|
| Licence | Apache-2.0 or MIT | Apache-2.0 | – |
| Written in | Rust, `forbid(unsafe_code)` | JavaScript | each phone another |
| Known holes (looked up 2026-12-26) | none reported | three of high severity in which a PDF ran script in the page (2022, 2024, 2026) | unknown to us |
| Upkeep | commits the day before, about 100 open issues | large project | comes with the phone |
| Size | 1.8 MB packed (measured with 0.10.0 alone), and we already had it for sheet music | not measured | nothing |

The kind of hole counts: a fault in `pdf.js` can become script beside the person's keys. A fault in `hayro` runs in a WebAssembly worker without network or keys and can at worst draw a wrong picture or stop. So the version is pinned (`=0.7.1`), the one that was already in use and looked at; 0.10.0 has come since and is for the next look at our dependencies. No engine for books was needed.

## Decision: the library on another phone
**The old phone is at hand: it hands over.** The new phone shows a code, the old one scans it, says how many purchases it would give, and gives them after a yes and a signature.
- The new phone makes a key for this one hand-over. Its question is signed with the key of its device. The old phone asks the ledger, freshly, whether that key belongs to the same person and an account in use, and seals everything to the key of the hand-over. The answer is signed too, and the new phone checks it the same way.
- The code on the screen names the hand-over and carries a mark of the question. So the service in the middle cannot put a question of its own in its place.
- It travels in pieces through the hand-over box of the identity service (ADR 0025). The service sees sealed bytes, how many, and which accounts asked. The names of the further boxes come from the code, so nobody who has not seen it can find them.
- Also handed over: titles of the works of a package, and where somebody stopped. The new phone believes these only for purchases that came, and what it knows itself stays.

**The old phone is gone: the sellers' phones are asked.** One signature covers the question about all files. It lies with the hosts of the market until the seller's phone looks in. That phone checks on the ledger that the same person has paid and nothing was given back, and seals the key anew to the asking phone. The seller has nothing to do. Hosts keep one question per order, the newest, and at most 1000 are read in one look, each time from another place on. A seller's phone checks up to 8 questions per order, so a host that adds false ones keeps nobody from an answer.

**What does not come back is said on the screen,** before anybody needs it:
- Without the old phone: purchases that ended more than about a month ago (`market.escrow.keep_ended`), because the ledger has forgotten them; files whose seller does not come any more, or which no host keeps; words and links a seller sent.
- Listening tickets, always: on two phones their hours would run twice.

So the screen asks people to save a copy of what matters to them. A saved copy opens everywhere (rule 7: no locks after the sale).

## Decision: passing files on, only the screen
ADR 0130 built it, off. Now there is a screen that says what it would do, on Wi-Fi and power only, and what others would learn: the internet address, and that this phone has the file. The switch is locked (`app.market.share = false`), and nothing is wired to it.

## What was checked
- `capita-formats/tests/reader.rs`, `capita-safe`: scripts, addresses, forms and looks in books; damaged and hostile files.
- `capita-market/tests/moving.rs`: a stranger's phone, a removed key, a moved account, a changed bag, a wrong order, given back, hostile bytes.
- `app/tests/move.test.mjs`: the way through boxes as strict as the real ones, breaks, leaving, lies of the other app.
- `app/tests/access/library.mjs`, `app/tests/phones/walk.mjs`: all screens in English and German; keyboard, contrast, large letters, right to left; Safari's and Firefox' engines too.
- Two reviews with fresh eyes, one for the books and PDFs, one for the keys. Neither found a way for a stranger to run script, to load something from outside or to get a secret. They found 20 faults, and 18 more when they looked again; all are repaired unless they stand under Limits. The heaviest pages of 28 books written to stop the app were then timed in the engines of Chrome, Firefox and Safari: the slowest takes about two seconds on a desktop computer. The worst: a book of 3 KB with 200,000 drawings and a table of 2 KB that would have stopped the whole app; the place in a book was lost on leaving; one false host could keep every seller from answering; the service in the middle could have swapped the question of the new phone if it worked together with the node the old phone asks; the app hardly looked for the sellers' answers.

## Limits
- No real phone has handed anything over to another one yet, and no real purchase exists.
- The identity service learns which two devices of a person met. It knows as much from moving an account.
- If two new phones ask for the same purchase, the newer question gets the answer. The other phone notices at its next question to the hosts, within a day, and offers to ask once more.
- The hand-over box takes 10,000 boxes at once and knows no limit per person. A hand-over of 2,000 purchases takes about 500 for ten minutes. Many at the same time would hold up others who hand something over; that belongs into the look at the services before the start.
- What a browser finds hard to set is only known by trying: accents, a change of direction, words over words, cells over many rows and shapes shown again are counted dearer than plain letters. A pattern nobody has thought of may still hold up one page. Then the app is closed and opened again; it does not come back to that book by itself.
- The page around the frame has no content policy of its own. It would be a second line behind the first; a task of its own, because every part of the app has to be tried with it.
- A PDF page is drawn within the memory the phone gives. A picture inside a PDF that is too large for it can end the page, on an old phone the app; it then opens at the last page that stood there.
- A seller who has moved to another account is not found by the question.
- A book loses its own looks: fonts, colours, columns. Books that are drawn page by page look plain; the saved copy has everything.

## Offene Frage
1. **Shall the phone remind people to save a copy before the ledger forgets a purchase?** Built: only the sentence on the screen. Recommendation: yes, one quiet note about a week before.
2. **Shall files be handed over with their keys?** Built: only the keys; the new phone fetches the files from the hosts. Recommendation: later, with passing files on, because a host may have dropped an old file.
3. **When does the switch for passing files on open?** Built: locked. Recommendation: after the market has opened and a review has looked at what a stranger learns; then off until somebody switches it on.
