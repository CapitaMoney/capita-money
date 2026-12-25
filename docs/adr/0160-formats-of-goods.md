# ADR 0160 – Files of all other kinds: sound, pictures, things to make, practical files, video

Status: built 2026-12-25 (task 2.80). A library and a program for the computer, no screen; the market stays closed (`market.open = false`). Owner 2026-12-24: seven kinds of digital goods. Writing is [ADR 0140](0140-reading-formats.md); programs are not taken. Builds on [ADR 0090](0090-market-offers.md) (offers) and [ADR 0019](0019-sold-digital-goods.md) (personal copies).

## Context
A seller has a file; a buyer wants one that works on an old phone, prints in the right size and does nothing behind their back. Files carry more than their maker knows: where a photo was taken, who sat at the computer, a macro, the part of a film that was cut away.

## Decision
1. **On the seller's own device**, like the books: `crates/capita-formats` is pure (bytes in, bytes out) and builds for WebAssembly; `tools/formats` is the program (`capita-files look | make | audiobook`).
2. **Written anew from what was understood.** No file is passed through. Each is read, and a new one is written from its parts; what nobody understood does not come along or the file is refused with a reason a seller understands. So one rule covers hidden notes, stowaways behind a picture, macros and names, instead of a list of tricks. What was left out is told.
3. **Convert only where it is good, small and free to use; else accept the ready format and check it.**

| kind | taken | goes out as | refused, with a hint |
|---|---|---|---|
| sound | MP3 | the same sound, title anew | AAC without a container, ALAC, Opus, WMA |
| | WAV, FLAC, AIFF, OGG | MP3 192 kbit/s; WAV and FLAC also as the original | |
| | M4A (AAC, MP3 inside) | M4A | with copy protection |
| | several sounds | one audiobook with chapters; parts, if too large | chapters of different rate or channels |
| pictures | JPEG, PNG, WebP, GIF that do not move | JPEG or PNG: full size, 2560, 1080; preview 480 | moving pictures, HEIC, AVIF, TIFF, PSD, camera files |
| things | PDF | A4 and Letter in true size; larger pages as sheets to glue, with a plan and lines to measure, and in one piece | locked PDF, somebody's personal copy |
| | MusicXML, MXL | MusicXML | |
| | STL, 3MF | the same | G-code (made for one printer, can harm another) |
| | SVG | SVG | |
| practical | DOCX, XLSX, ODT, ODS, templates | the same, without macros, controls, outside links | DOC, XLS, RTF; DOCM, XLSM |
| | CSV | CSV with commas, UTF-8 | cells that calculate |
| video | MP4, MOV with H.264 and AAC or MP3 | MP4, subtitles inside and beside (WebVTT) | HEVC, AV1, VP9, ProRes, 10 bit, MKV, WebM, AVI |

4. **A PDF is never made smaller to fit.** A page goes on the other paper only if everything on it fits in true size (5 mm edge); else that version is missing and the seller reads why.
5. **Films are not converted.** The pictures and the sound stay bit by bit; the container is written anew, beginning with the table, so a film starts while it still loads. Frames before a cut made on the phone are dropped as far back as the last whole picture allows.
6. **Each file in a process of its own** that can open no file and no connection (`crates/capita-apart`, now shared with `tools/book`): 4 GB, 15 minutes. Limits per kind: 1 GB for sound and film, 200 MB for the rest. On Windows only the process is its own: memory and files are not limited there yet, only the time.
7. **`crates/capita-safe` stands alone**, in the common workspace and with two small dependencies, so that hosts and phones can use the same readers to check a file (task 2.85).

Values: `formats.*` in the rules file; the largest work and taste come from `market.offers`.

## Licences and patents (looked up 2026-12-25; no legal advice)
- **MP3:** the last patents ran out in 2017. Encoder: `rusty_mp3` 1.8.1, Apache-2.0, plain Rust. It is young (first published in June 2026), so it stands behind a trait (`sound::Encoder`) and its version is fixed. LAME and Shine are LGPL; LAME is C and does not build for the web here.
- **JPEG, PNG, GIF, WebP:** free; `image` (MIT or Apache-2.0).
- **H.264 and AAC:** patents still run in some countries; licences are asked for encoders and decoders. This program has neither: it moves finished pieces. Phones and browsers bring their own decoders. This is the reason for decision 5.
- **HEVC:** several patent pools, and old phones cannot play it. AV1 and VP9 are free, but iPhones play them only partly.
- **PDF:** `lopdf` (MIT), `hayro` (MIT or Apache-2.0) to find the ink. **MusicXML, 3MF, STL, SVG:** open formats.

## Measured
MP3 against LAME, signal to noise in dB, two pieces of 50 seconds, higher is better (the ear hears otherwise than this number, but a bad encoder shows):

| | rusty_mp3 | LAME |
|---|---|---|
| piece a, 128 / 192 kbit/s | 36.2 / 43.1 | 40.8 / 45.2 |
| piece a, second channel | 33.7 / 38.3 | 36.1 / 38.8 |
| piece b, 128 / 192 kbit/s | 58.4 / 63.0 | 45.5 / 52.7 |
| piece b, second channel | 51.7 / 55.7 | 41.1 / 48.1 |

Better on one piece, worse on the other; at 192 the gap is small, so 192 is the default. 50 seconds take 0.2 seconds.

Films written by ffmpeg, with B-frames and with a cut: every picture is the same afterwards, at the same moment; the sound too (after a cut the AAC noise generator starts elsewhere, which nobody hears). DOCX, XLSX, ODT and ODS open again in LibreOffice.

## What a screen calls (2.78, 2.90)
- `capita_formats::make(name, bytes, beside, subtitles, rules) -> Good { kind, files, facts, notes }` for one file, `audiobook(parts, beside, rules)` for many.
- `files`: each with a `Role` (work, a size, A4, Letter, one piece, original, subtitles; preview and taste are free to see). `facts`: length, size, pages. `notes`: what was left out, what needs a look. Show the notes before the seller offers the work.
- `Refusal { code, words }`: `words` for the seller, `code` to translate.
- On a phone it belongs in a worker of its own: a stranger's file must not stop the app. Built: `app/features/market/goods.js` ([ADR 0151](0151-upload-tool.md)).

## What a review found
A second look with fresh eyes (2026-12-25) wrote files to get round the checks: 20 findings, 7 of them grave, all closed and in the tests. What they teach:

- **Two readings of one file** were the root of most: an attribute with two prefixes, a child inside letters that are judged, a quote in the name of a sheet, `%61` for `a`. Now anything said twice is refused (`two-faced`), letters that are judged stand alone, and names are read as browsers read them.
- **Lists of what is forbidden grow old.** Functions of tables are allowed by name (about 480); a new one that loads from the web is unknown until somebody looks at it.
- **Too much was thrown away without a word:** letters of a font called `A`, empty pages, parts of a model that cut a hole. Now they stay, or the seller is told.

Real papers go through: 60 templates of LibreOffice, the same as Word files, tables with 60 usual functions. Refused of them were those with macros, old Windows drawings, addresses from outside.

## What this does not do
- **No judgement of content**, no search for forbidden pictures or viruses (task 2.85).
- **Old files stay old:** no DOC, no HEVC; the seller saves them anew.
- **Large lessons:** a work may have 105 MB (`market.offers.file_bytes`), some 10 to 20 minutes of film. Longer courses have to be cut into lessons.
- Colour profiles beyond sRGB are not carried along.
- Remarks among the orders of a PDF page go only as far as the first picture that stands among them: its dots may look like a remark.
- INDIRECT in a table may put an address together from cells. Excel and LibreOffice load nothing from there without asking.
- An SVG with letters needs the font on the buyer's device; the seller is told.
- How a printer lays the sheets can only be checked on paper: the lines to measure are there for that.

## Checked with
Files made by the tests themselves, of every kind; blind damage of each (`tools/hostile`); letters and tables with macros, DDE, outside templates, pictures and data; ZIP and PDF bombs; an SVG that multiplies itself; films that name the same bytes twice. Films and sound of ffmpeg where it is installed (in CI it is).

## Alternatives
- *Pass files through and only search them for known tricks:* less work, keeps every feature; but each new trick needs a new rule, and private notes would be sold.
- *ffmpeg for everything:* reads all, but large, in C, with the patents of its encoders, and no good fit for the phone.
- *Convert on a host:* unfinished work of strangers on somebody's server, computing time nobody pays.
