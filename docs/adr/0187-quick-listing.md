# ADR 0187 – Selling quickly: photo and barcode fill the form

Status: built 2026-12-26 (task 2.91). The market stays closed (`market.open = false`) and nobody outside is asked (`app.market.lookup = false`). Every choice is a default until the owner has seen it. Rules 2, 13, 45. Builds on [ADR 0182](0182-market-screens.md) (the market in the app).

## Context
Rule 45: the main thing at the start is a full shop. Whoever empties a cellar has thirty things, not one. The form of ADR 0182 is short, but it wants words, and writing on a phone is what takes the time. Goal: one thing in under 30 seconds, the seller only checks and presses.

## Decision
**One screen before the form** (`quick`, `quick.js`). It opens the camera; one button takes a photo, the next one starts the next thing. A barcode in the picture is read by itself. Photos from the album and numbers typed by hand do the same. Every photo is a draft on the phone. Then the one form of ADR 0182 opens for each in turn ("1 of 3"); country, place and way stay as in the last one, and each begins as a sale, never as a gift; at the end one declaration covers the series, and all go on the shelf together. Nothing is put on sale without the person having seen it.

**What fills the form**
| From | What | Where it happens |
|---|---|---|
| the number (EAN-13, EAN-8, UPC-A, ISBN-10 and -13, GS1 Digital Link in a QR code) | the number; from an open collection the name, brand, amount, title and author | reading: on the phone. The name: a question with the number alone, switched off |
| the photo | six names to tap, each with its category | on the phone |
| taps | condition ("As good as new" to "Needs repair"), usual round prices | on the phone |
The price recommendation of rule 2 stays where it was. No word is written into the form by the picture model by itself: it proposes, a tap takes. What somebody typed is never overwritten.

**Our own reader of barcodes** (`codes.js`, plain JavaScript, no dependency). Phones that have one of their own (`BarcodeDetector`) use that; iPhones and Firefox do not. A number counts only with its check digit and when two lines through the picture (three for the short code) say the same.

**A small picture model of our own making to run, not to train.** TinyCLIP ViT-8M/16 (Microsoft, MIT licence, trained on YFCC15M), the picture half alone, a byte per weight: 8.5 MB. `crates/capita-picture` reckons it (own Rust code, no dependency, 59 kB as WebAssembly); `tools/picture-model/make.py` makes the model and the 139 words from pinned originals. It compares the photo with the words of our own categories (`things.js`), so new words need no training. It comes with the first photo from where the app itself comes from, is not part of the app's first download, does not come at all to somebody who saves data, and leaves the memory after a minute. Without it the form has its categories and names to tap.

**Open collections are a port** (`lookup.js`). The question holds the number and the language, nothing about the person: no cookie, no page it comes from. Own numbers of shops (they begin with 2) are never sent. An answer is a stranger's text: one plain line, cut to length, never markup. Nothing of it is stored apart from the offer; there is no collection of our own that would have to be shared alike. An offer whose name comes from Open Food Facts carries the line "Open Food Facts (ODbL)"; it goes when the seller writes a name of their own.

| Collection | Terms, read 2026-12-26 |
|---|---|
| Open Food Facts and sisters (beauty, pet food, products) | collection ODbL 1.0, contents DbCL 1.0, photos CC BY-SA (not used). Name the source, share changed collections alike. 15 product questions a minute; an app should say who it is, and is asked to get in touch |
| Open Library | the Internet Archive claims no rights of its own, some entries may have some. 1 question a second, 3 with a contact; not meant as the backbone of big commercial services |

**Reading the print on a thing was tried and left out.** On four photos of books the open reader Tesseract gave rubbish, for several megabytes more. Phones offer "scan text" in their own keyboard, which works in every field here.

## What was measured
- **The picture model**, 218 free photos of 59 kinds of things (Open Images), the shipped files in Chrome, Firefox and WebKit: the right word first in 61 %, among the six shown in 87 %. About 0.25 s a photo on a PC. The wording of some words was adjusted on the same photos (before: 60 % and 86 %), so other photos may come out a little worse. On a real phone it was not measured; reckoned from its power 0.7–1.1 s on a middling one.
- **The barcode reader**, 11 real photos with a code (Wikimedia Commons), several on crumpled bags: 10 read from the photo, 7 from a single picture of the camera; none read wrongly. 218 photos without a code: no number seen.
- **The time**, clicked through in Chrome with a film as the camera, hand times assumed (1.5 s a tap, 0.4 s a letter, 5 s to aim): with a barcode 20 to 22 s, with a photo 15 to 21 s (the longer ones while the PC was busy), six or seven taps and no letter each. Assumed hands, not real ones: the count of taps is certain, the seconds are not.

## What was checked
- `app/tests/codes.test.mjs`: codes turned, blurred, in shadow; no number from random stripes.
- `app/tests/quick.test.mjs`: answers of strangers, the line about the source, words and categories, series of drafts; with the switch off nobody is asked.
- `app/tests/quick-room.test.mjs`: answers that come late, going back and forth, many taps at once. A fresh reader of the code found 22 faults in two rounds, most of them of this kind (a photo lost on the way back to the camera, a late name on the wrong thing); all repaired, the worst ones are tests now. What its seller has looked through is changed by nothing found later.
- `crates/capita-picture/tests`: the same numbers as the original model (likeness above 0.99); CI builds the module and compares it with the shipped one.
- `app/tests/access/quick.mjs`: the whole way in English and German, keyboard, contrast, large letters, right to left.
- `app/tests/phones/market.mjs`: the model in browsers of two makers.

## Limits
- No real phone and no real hand has tried it. Glossy, very crumpled or tiny codes are missed; then the number is typed or the photo speaks.
- Phones before 2021 (iPhone before iOS 16.4) cannot load the model and get names to tap.
- The model knows 139 kinds of things. It cannot tell a maker, a size or whether something works.
- While the lookup is off, a barcode gives only the number, not the name.

## Offene Frage
1. **Switch the lookup on with the market?** Built: off. Recommendation: yes, after a word to both collections.
2. **The address of the connection.** A collection sees the phone's network address with each number. Built: asked directly. Recommendation: later through a host of ours, which passes on only the number.
3. **Does the ODbL reach an offer?** Built: the source is named, nothing is collected. For the lawyer's list: whether many offers with such names are a "derived database".
4. **Food**: the market has no category for it; the collection for food mostly names food. Built: the form says so and asks to choose. Belongs to the open question of task 2.56.
