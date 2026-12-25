# ADR 0163: Personal marks in sound, films and pictures

**Status:** accepted, built, used by no screen yet · **Date:** 2026-12-25 · **Task:** 2.84 · Extends ADR 0019 (marks in EPUB, PDF, text), closes the fork ADR 0130 left open

## Context
A copy that turns up elsewhere should tell whose it was. For books that exists. Sound, films and pictures are changed by everybody who passes them on (smaller, other format, cut), so a mark has to live in what is heard and seen. And hosts keep one locked file that is the same for everybody (ADR 0130), so a personal mark has to come another way.

## Decision
1. **Compare with the original, do not read from the copy.** The seller has the original. The mark is no number written into the work but a pattern of plus and minus, thrown by a coin that a secret of the seller, the sale and the work decide (`trace::Coins`, `payload::Mark`). The number a book shows for the same sale does not tell the coins, and copies of other works do not either. To find out whose a copy is, it is laid beside the original and asked for every sale: does the difference follow its coins? So very little is needed in each place, and there is no reader for the mark that a stranger without the original and the secret could test against.
2. **Sound** (MP3, M4A) and **films with sound:** the work is cut at its quiet moments into stretches of 0.25 to 1 second: about 300 for a song, more for a work of over five minutes. In half of them the „how loud" number of the format itself is one step smaller: 1.5 dB. The sound is not packed anew; the file keeps its length to the byte. In AAC (M4A, films) only the first of two channels has a number that can be found without unpacking, so there the mark is in one channel: whoever passes on the other channel alone may pass on no mark. AAC with more than two channels carries none.
3. **Pictures** (JPEG, PNG): a net of about 128 squares along the long side; each is half a step of 255 lighter or darker where the picture is smooth, one and a half where much happens. JPEG is written again at quality 93. Pictures whose colours this would change (four inks, 16 bits, a brightness or profile of their own) are refused; `capita-formats` makes ordinary ones of them, and does not keep the dots an inch.
4. **When somebody is named:** only if the pattern of one sale fits so well that chance would do so for any of the sales asked at most once in a thousand million searches (`Trace::needed`; 7.3 for 400 sales). Below that the answer is „nobody", with the score. Two who mix their copies are both named.
5. **How the copy reaches the buyer** is a trait picked by name, `handover::Handover`, `marks.handover` in the rules:

| name | hosts keep | the buyer gets with the key | for |
|---|---|---|---|
| `none` | the work, locked | nothing | – |
| `whole-copy` | nothing | their own file | pictures, books, everything small |
| **`small-part`** (default) | the work without what says how loud it is and how to read it: silence | these bytes, with the mark in them: 1 % of an MP3 (28 KB for 3 minutes), 0.9 KB a second of a film or M4A | sound, films with sound; everything else goes as `whole-copy` |

   Of an MP3 the numbers for loudness are kept back, of AAC the first 20 bytes of each piece (the number of its second channel lies at a place that is hard to find). The way is **tried out before the offer goes online**: `handover()` asks the check of ADR 0161, makes a copy, puts it together and looks for its mark. A sale itself checks nothing any more that could go wrong for one buyer and not for another. What a small part cannot carry goes as a whole copy, what carries no mark at all goes as `none`, and the name says so. No sale fails after the payment. The part names the hash of the finished file, so a changed part is noticed.

6. **The mark reader proves nothing by itself.** A copy may have been stolen from the buyer, and the seller can make the copy of any sale. It is a hint for a person, as with books (ADR 0019).

**Why not two versions of some pieces of the locked file** (the other way ADR 0130 named): each piece of 256 KiB in two versions gives 16 to 40 places for a song, too few to name one of many buyers, and hosts keep twice as much. The numbers for loudness are a part so small that each buyer can have their own, and hold hundreds of places. Two fresh voices (Haiku, Sonnet, asked for the simplest thing) proposed the two versions; the count of places decided against it.

## Measured
Real files on this computer: a song made of synthesizer sounds (3 min), a speech (3 min), three photos of 1920×1200; 402 sales, one of them right. The score has to reach 7.3; twice as much is certain.

| sound: what was done | song | speech |
|---|---|---|
| MP3 128, 64 kbit/s; AAC 96, 48; Ogg 96; WAV | 15–16 | 16 |
| MP3 32 kbit/s, mono | 11 | 16 |
| quieter; louder evened out (two ways); noise mixed in | 15–16 | 15–16 |
| more bass, less treble | 11 | 16 |
| 3 % faster; 4 % faster and higher | 16 | 16 |
| 60 seconds out of the middle | 9.5 | 9.5 |
| **strongly compressed (3:1)** | **6.4–8.0** | **7.2–7.6** |
| **30 seconds out of the middle** | **6.1, not named** | **5.7–5.9, not named** |
| **17 % faster** | **not found** | **not found** |
| film, smaller (H.264, crf 32), sound AAC 64 kbit/s | 15.7 | |
| two copies mixed | both: 11.5 and 11.4 | |
| three copies mixed | all: 9.6, 8.9 and 8.6 | |
| 20 minutes out of a speech of 1:50 h | | 32 |

| picture: what was done | score |
|---|---|
| JPEG at usual and at bad quality; WebP | 57–89 |
| 1000 dots wide; 500; 250 | 62–67; 21–26; 7.6–10 |
| 70 % of it; 40 % of it made larger | 42–58; 28–31 |
| like a photo of the screen: other size, lighter, more contrast | 75–85 |
| grey; stretched; turned; mirrored (test) | 57–80 |

The marked picture differs from the original by 43 to 51 dB, the new packing included.

## What it does not survive, and what is not known
- **Short pieces:** sounds under 25 seconds get no mark at all; 30 seconds cut out of a work name nobody.
- **Strong compression** of the loudness, as radio stations do it: on the edge.
- **More than 6 % faster or slower;** faster at the same pitch counts as well.
- **A film without its sound, or with another one:** the picture of a film carries no mark. Marking it means packing the film anew.
- **A picture photographed at an angle,** or in a frame, or beside others: cut it out straight first, then it is found.
- **Three buyers of a song who lay their parts side by side** and take the larger number each time get the original back, without a mark and without any loss: the larger one is always the true one. One alone who changes every stretch at random by 2 dB makes the mark fade. Whoever knows this text can remove it. It is a fence, not a wall.
- **What everybody keeps is hidden by the lock, not by the silence:** whoever puts any one number in all places of a silent MP3 hears the sound again, only its loudness is wrong; speech can probably be understood. The silence keeps a buyer from passing on key and file for everybody without a mark; the lock keeps out everybody else.
- **Nobody with trained ears has listened yet.** 1.5 dB in steps at quiet moments is little, but in quiet held tones it may be heard. A musician has to listen before the first real sale.
- **The songs were made by a program, not bought ones.** Real music of several kinds still has to be measured.
- Opus, Ogg, WAV, FLAC and GIF carry no mark; `capita-formats` makes MP3, JPEG and PNG of them. The *original* a seller offers beside the MP3 (WAV, FLAC) therefore goes without a mark or not at all: the seller's choice in 2.78.
- **The hash:** a personal copy has a hash of its own. The registry and the check „is it the work I paid for?" (`WorkKey::open`, ADR 0130) know the original's. For `small-part` the file for everybody can be checked by its name as before, and what comes out against the hash in the part, which is the seller's word; it has to pass `capita_safe::gate` and, for `whole-copy`, is taken on the seller's word. A signed line „this copy belongs to this sale" beside the key is the place for it: 2.78.

## What a screen has to call
- **Seller:** `handover(way, name, work)` before the offer goes online (a few seconds for a song, about ten for an hour of sound); if its name is `none`, say that copies carry no mark. Then `everybody(work)` once (if not empty: lock and offer it as before), and for each paid order `one(work, mark)` in the sealed answer beside the key; `mark = Mark::for_sale(secret, sale, copy)`. **Secret and original have to be kept:** without them no copy is ever traced.
- **Buyer:** `open(everybody, one)`, then `capita_safe::gate::pass`, then show it. The sentence `BUYER_NOTICE` before the purchase stays.
- **Seller, later:** `differences(original, found_copy)?.trace(&sales)`; the screen says „most likely from this sale" or „no sale fits", never „thief". On the command line: `capita-marks trace original copy sales.txt`.
- A comparison takes about a second for a picture, a few for a song.

## Alternatives
- *A mark written with an error-correcting code and read without the original* (as Audiowmark, trustmark): needs stronger marks for the same safety, or a trained net of 20 MB and more; and a reader everybody has shows a cheater when it is gone.
- *Every buyer their own whole file for sound as well:* 100 MB from the seller's phone for each sale.

## What a review with fresh eyes changed
- The coins came from the number that books show: whoever saw a leaked e-book could have made a song that points at its innocent buyer. Now they come from the seller's secret, and are others for each work.
- The file for everybody was silent as MP3 only; of a film the second channel could still be heard. Now the beginning of each piece is missing, and `everybody` listens before it says yes.
- Works that carry no mark failed at the first sale. Now each way is tried out before.
- A film whose sound begins later than its file says got a mark nobody found. Now each copy is checked for its own mark.
- A small film with 32 tracks that all name the same bytes took 3 GB; one sum for all tracks now (ADR 0161). Eight copies of a large picture are no longer held at once.
- Three, not „many", are enough to remove the mark from a song: said above.
- A second look at these changes: whether a copy sounded right was asked at each sale, and for drums after silence the answer depended on the buyer; up to 137 of 300 sales failed. Now it is asked once, in the trial. A film with a second track of a kind this code does not know kept that track audible; now the check of ADR 0161 comes first and refuses it.
