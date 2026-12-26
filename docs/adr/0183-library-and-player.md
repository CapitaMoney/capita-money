# ADR 0183 – The library: what was bought stays, and opens

Status: first half built 2026-12-26 (task 2.82): library, sound, pictures, films, plain text, listening tickets. Books (EPUB), PDF and the library on another phone came the same day (task 2.92, [ADR 0188](0188-books-and-another-phone.md)). The market stays closed (`market.open = false`). Every choice is a default until the owner has seen it. Rules 7, 13, 37, 42. Builds on [ADR 0130](0130-large-files.md) (locked files), [ADR 0154](0154-listening-tickets.md) (tickets), [ADR 0161](0161-safety-of-files.md) (safety of files), [ADR 0182](0182-market-screens.md) (the market in the app).

## Context
Files could be bought, and their keys arrived, but nothing in the app opened them. The owner's concept for digital goods: protect by identity, not by locks. No encryption after the sale, no binding to a device, no special reader.

## Decision
**Four screens in the room Market.** `library` lists the works, one row each, those of a package too, and the tickets. `player` plays sound. `viewer` shows pictures, films and text. `ticket` lists the songs of a listening ticket.

**The keys are kept as soon as they come** (`phone/library.rs`). Hosts drop the letters of a sale some time after its end, so the app asks for missing keys with every round of the market, when an answer is shown, and when it looks what is new. All answers a host holds are kept. A key that has opened its work stays the first one: what a seller sends later cannot take a work away. A key that does not open is found out by the first piece of the file, and then the hosts are asked for a better one.

**A file is fetched when it is opened, and stays.** The locked file comes from the hosts in pieces, a break costs only what is missing, and it is opened by the module. Its size is held to the rules before anything is fetched. It then lies in the market's store on the phone and opens without a network. It goes when the person takes it off the phone (asked for twice), when the purchase was given back, or with the account. That something was given back is noted on the phone, because the ledger forgets it after a while. A purchase counts once it was seen on the ledger, and that is noted too; one that was stopped before it was paid stands nowhere. The list shows at once what the phone knows, then what the ledger says.

**Nothing is shown before the safety check** (ADR 0161). The check runs in a worker of its own and says what a file is; the name the seller gave is not asked. The same pass reads what a player shows beside it, which browsers do not read: title, maker and chapters of an MP3, subtitles of a film (`capita-formats`, `inside.rs`).

**How a stranger's file is shown** (`shown.js`): pictures and drawings as `<img>`, films as `<video>` with their subtitles as tracks, sound as `<audio>`. In these the browser runs no script and loads nothing from outside. Text is set as text, 20,000 letters at a time. Nothing of a file becomes part of the page. Hosts that links lead to are named. A picture may have 134 million dots at most, as many as our own side reads: a small file can claim any size. No frame is needed for these kinds; the closed-off frame comes with books and PDF.

**No engine from outside.** These kinds are played by the phone itself, so nothing had to be chosen, pinned and kept up. The choice for books and PDF is part of task 2.92.

**The player**: play and pause, 15 seconds back, 30 on, a bar to move in, six speeds, chapters, the next one of the same package, the buttons of headphones and lock screen. It goes on where somebody stopped; a song that follows by itself begins at its beginning. Who leaves the screen stops the sound.

**A copy can be saved**, always. A browser downloads it, an iPhone opens its sheet, Android asks where to put it (`CapitaPhonePlugin.saveFile`, no right to any other file). The app says nothing about a personal mark, because the marks of ADR 0163 are not connected yet.

**Listening tickets.** The time begins with the first song and cannot be stopped, so the first tap only says so and the second begins it. A tap that follows within 0.7 seconds does not count. A song is fetched whole and checked as a whole, the next one while this one plays. „Keep this song" first shows the price and what it means for the ticket, then buys.

**Another phone.** What opens a seller's answer is a secret made for each purchase, and it lies only on the phone that bought. The library counts what was bought elsewhere and says so. Bringing it along means saving a copy there. A way to ask the seller's phone again belongs to task 2.92.

**The demo** has six made-up works and a ticket (`played.js`), made when they are opened, so everybody can try the screens before anything can be bought.

## What was checked
- `crates/capita-market/tests/files.rs`: a real purchase over hosts, waiting without a key, worse keys that come later, given back, forgotten.
- `crates/capita-formats/tests/goods.rs`: chapters and subtitles of our own files, damaged notes, lengths that lead nowhere.
- `app/tests/library.test.mjs`: fetched once, opened without a network, no room, another account meanwhile, packages, copies on three kinds of phones.
- `app/tests/access/library.mjs`: all screens in English and German with sound that really plays, a film with subtitles; keyboard, contrast, large letters, right to left.
- `app/tests/phones/walk.mjs`: a sound plays and a drawing shows on a simulated iPhone, a simulated Android phone and three browsers.
- `app/tests/library-room.test.mjs`: answers that come late, going back and forth, double taps, on a pretended page.
- A fresh reader of the code found 14 faults and some small ones, all repaired. The worst: a song kept again after a refund counted as refunded, a wrong first key kept the good one away, and keys were fetched only when certain screens opened. A second look found two more in the repairs: a paid work whose confirmation got lost could stay hidden, and one bad answer blocked a whole package. They are tests now.

## Limits
- No real purchase was opened on a real phone: the market is closed.
- Whether the sound goes on with the screen locked depends on the phone; an iPhone app needs a permission of its own for it, which was not asked for.
- FLAC and some M4A files do not play everywhere. The player then says so and offers the copy.
- Files lie on the phone as they are, like those of the upload queue: whoever can read the app's storage can read them. They are the buyer's own.

## Offene Frage
1. **Shall the sound go on when somebody leaves the player?** Built: it stops. Recommendation: go on, with a small bar at the bottom of every screen; that is a change of the shell.
2. **Shall small files be fetched by themselves after the purchase?** Built: only when they are opened, with a word that it should be soon. Recommendation: yes, up to about 10 MB.
3. **How long do hosts keep a file after its seller has taken it off?** Built: as before. Recommendation: for buyers at least until the seller is paid.
