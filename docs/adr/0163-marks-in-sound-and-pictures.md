# ADR 0163: Personal marks in sound, films and pictures

**Status:** accepted, built, used by no screen yet · **Date:** 2026-12-25 · **Task:** 2.84 · Extends ADR 0019 (marks in EPUB, PDF, text), closes the fork ADR 0130 left open

## Context
A copy that turns up elsewhere should tell whose it was. For books that exists. Sound, films and pictures are changed by everybody who passes them on (smaller, other format, cut), so a mark has to live in what is heard and seen. And hosts keep one locked file that is the same for everybody (ADR 0130), so a personal mark has to come another way.

## Decision
1. **Compare with the original, do not read from the copy.** The seller has the original. The mark is no number written into the work but a pattern of plus and minus, thrown by a coin that only sale and kind decide (`trace::Coins`). To find out whose a copy is, it is laid beside the original and asked for every sale: does the difference follow its coins? So very little is needed in each place, and no reader for the mark exists that a stranger could test against.
2. **Sound** (MP3, M4A) and **films with sound:** the work is cut at its quiet moments into stretches of 0.25 to 1 second, about 300 at most. In half of them the „how loud" number of the format itself is one step smaller: 1.5 dB. The sound is not packed anew; the file keeps its length to the byte.
3. **Pictures** (JPEG, PNG): a net of about 128 squares along the long side; each is half a step of 255 lighter or darker where the picture is smooth, one and a half where much happens. JPEG is written again at quality 93.
4. **When somebody is named:** only if the pattern of one sale fits so well that chance would do so for any of the sales asked at most once in a thousand million searches (`Trace::needed`; 7.3 for 400 sales). Below that the answer is „nobody", with the score. Two who mix their copies are both named.
5. **How the copy reaches the buyer** is a trait picked by name, `handover::Handover`, `marks.handover` in the rules:

| name | hosts keep | the buyer gets with the key | for |
|---|---|---|---|
| `none` | the work, locked | nothing | – |
| `whole-copy` | nothing | their own file | pictures, books, everything small |
| **`small-part`** (default) | the work without its „how loud" numbers: silence | these numbers, with the mark in them: 1 % of an MP3, 0.1 % of a film | sound, films with sound; everything else goes as `whole-copy` |

6. **The mark reader proves nothing by itself.** A copy may have been stolen from the buyer. It is a hint for a person, as with books (ADR 0019).

**Why not two versions of some pieces of the locked file** (the other way ADR 0130 named): each piece of 256 KiB in two versions gives 16 to 40 places for a song, too few to name one of many buyers, and hosts keep twice as much. The numbers for loudness are a part so small that each buyer can have their own, and hold hundreds of places. Two fresh voices (Haiku, Sonnet, asked for the simplest thing) proposed the two versions; the count of places decided against it.

## Measured
Real files on this computer: a song made of synthesizer sounds (5 min), a speech (5 min), three photos of 1920×1200; 402 sales, one of them right. The score has to reach 7.3; twice as much is certain.

| sound: what was done | song | speech |
|---|---|---|
| MP3 128, 64 kbit/s; AAC 96, 48; Ogg 96; WAV | 15–16 | 16 |
| MP3 32 kbit/s, mono | 11 | 16 |
| quieter; louder evened out (two ways); noise mixed in | 15–16 | 15–16 |
| more bass, less treble | 11 | 16 |
| 3 % faster; 4 % faster and higher | 16 | 16 |
| 60 seconds out of the middle | 9.5 | 9.5 |
| **strongly compressed (3:1)** | **6.4–8.0** | **7.2, not named** |
| **30 seconds out of the middle** | **6.0, not named** | **5.9, not named** |
| **17 % faster** | **not found** | **not found** |
| film, smaller (H.264, crf 32), sound AAC 64 kbit/s | 15.7 | |
| two copies mixed | both: 11.9 and 11.4 | |

| picture: what was done | score |
|---|---|
| JPEG at usual and at bad quality; WebP | 57–89 |
| 1000 dots wide; 500; 250 | 62–67; 21–26; 9–10 |
| 70 % of it; 40 % of it made larger | 52–58; 29–31 |
| like a photo of the screen: other size, lighter, more contrast | 83–85 |
| grey; stretched; turned; mirrored (test) | 64–80 |

The marked picture differs from the original by 43 to 51 dB, the new packing included.

## What it does not survive, and what is not known
- **Short pieces:** sounds under 25 seconds get no mark at all; 30 seconds cut out of a work name nobody.
- **Strong compression** of the loudness, as radio stations do it: on the edge.
- **More than 6 % faster or slower;** faster at the same pitch counts as well.
- **A film without its sound, or with another one:** the picture of a film carries no mark. Marking it means packing the film anew.
- **A picture photographed at an angle,** or in a frame, or beside others: cut it out straight first, then it is found.
- **Several buyers who mix many copies,** or one who changes every stretch at random by 2 dB: the mark fades. Whoever knows this text can remove it. It is a fence, not a wall.
- **Nobody with trained ears has listened yet.** 1.5 dB in steps at quiet moments is little, but in quiet held tones it may be heard. A musician has to listen before the first real sale.
- **The songs were made by a program, not bought ones.** Real music of several kinds still has to be measured.
- Opus, Ogg, WAV, FLAC and GIF carry no mark; `capita-formats` makes MP3, JPEG and PNG of them. The *original* a seller offers beside the MP3 (WAV, FLAC) therefore goes without a mark or not at all: the seller's choice in 2.78.
- **The hash:** a personal copy has a hash of its own. The registry and the check „is it the work I paid for?" (`WorkKey::open`, ADR 0130) know the original's. For `small-part` the file for everybody can be checked by its name as before; what comes out has to pass `capita_safe::gate` and, for `whole-copy`, is taken on the seller's word. A signed line „this copy belongs to this sale" beside the key is the place for it: 2.78.

## What a screen has to call
- **Seller:** `handover(name, work)`, then `everybody(work)` once (if not empty: lock and offer it as before), and for each paid order `one(work, payload)` in the sealed answer beside the key; `payload = Payload::for_sale(key, sale, copy)`.
- **Buyer:** `open(everybody, one)`, then `capita_safe::gate::pass`, then show it. The sentence `BUYER_NOTICE` before the purchase stays.
- **Seller, later:** `differences(original, found_copy)?.trace(&sales)`; the screen says „most likely from this sale" or „no sale fits", never „thief". On the command line: `capita-marks trace original copy sales.txt`.
- A comparison takes about a second for a picture, a few for a song.

## Alternatives
- *A mark written with an error-correcting code and read without the original* (as Audiowmark, trustmark): needs stronger marks for the same safety, or a trained net of 20 MB and more; and a reader everybody has shows a cheater when it is gone.
- *Every buyer their own whole file for sound as well:* 100 MB from the seller's phone for each sale.
