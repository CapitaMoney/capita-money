# ADR 0140 – Reading formats: many single files become one book

Status: built 2026-12-24 (task 2.79). A tool, no screen yet; the market stays closed (`market.open = false`). Rules 27 and 28, owner O151 (kinds of digital goods, three stages). Builds on [ADR 0019](0019-sold-digital-goods.md) (personal copies), [ADR 0058](0058-registry-of-works.md) (prints), [ADR 0090](0090-market-offers.md) (offers).

## Context
Writers have their work in many small files: a course of a thousand lessons, a drawer of stories, recipes with a photo each. Nobody buys a thousand files one by one, and nobody reads them on a phone. The market sells texts as an EPUB to read and a PDF to print (default, digital goods).

## Decision
1. **It runs on the seller's own device**, not on a host and not on a server of ours. As few servers as possible (master rule); unpublished work stays at home until its writer offers it; a host pays nothing for it. The library (`crates/capita-books`) is pure: bytes in, bytes out, no disk, no network, no clock. Today it is a program for the computer (`tools/book`), where such collections lie. The same library builds for WebAssembly and ran there in a trial (17 MB to load, a small book in a tenth of a second, 48 MB of memory), so the upload screen (2.78) can load it on a phone when a seller asks for it, in a worker of its own.
2. **One model in between.** Every reader turns its file into words, headings, lists, tables, notes and pictures; both writers know nothing else. Two formats out of seven kinds, not fourteen ways. And nothing of a file gets into a book by accident: no script, no macro, no hidden part, no picture that loads from outside.

| file | taken over | not |
|---|---|---|
| text (UTF-8, UTF-16, old Windows) | paragraphs; short lines stay lines (poems) | |
| Markdown, HTML | headings, lists, tables, notes, pictures, links | scripts, styles, buttons, menus, hidden parts; SVG, video, pages inside the page – reported |
| DOCX, ODT | the same, footnotes, text boxes | page layout, headers, comments, deleted text, lists of page numbers; drawings and diagrams – reported; formulas become plain text – reported |
| PDF with text | paragraphs, headings, pictures, put together from where the letters stand | the layout, larger drawings made of lines, the repeating of a line in the margin, words that run up the page – all reported |
| PDF without readable text | the page as a picture (200 dots an inch) – reported page by page | |
| JPEG, PNG, GIF, WebP | drawn anew, upright, at most 2,339 dots | camera, place, time |

   `pages = true` in the list keeps the pages of a PDF as they look.
3. **The PDF is set by Typst** (Apache-2.0), a typesetter in Rust: line and page breaks, every script it has a font for, right to left, marks for screen readers. The seller's words reach it as data for one fixed template, never as Typst text. Lines are not divided and not stretched: divided words would cost the text print of rule 28 its matches (tested: e-book, A4, Letter and the plain text are recognised as one work).
4. **The seller's list** (`books.toml`) says which files make which book, in which order; `*` stands for any letters, 2 comes before 10, a pattern does not take a file twice. So one folder becomes several books: first the introductions and first lessons, then the next. `capita-book list` writes a first one.
5. **The same book gives the same files**, byte by byte (if the list names the day of the edition; else it is today's): a file made again is the file that was registered.
6. **Files of strangers.** Each file is read in a process of its own that can open no file and no connection, with 2 minutes and 4 GB; a book is set in another one with 15 minutes. A file made to harm ends its process and is named in the report; the others make the book. Limits: 100 MB and 3 million letters a file, 5 million letters (some 2,500 pages) and 3,000 files a book – many small pieces, like the cells of a table, count as letters too – 3,000 pages a PDF, 128 MB for one unpacked piece, 512 MB for a picture. Nothing a stranger wrote can steer the seller's screen: signs that steer or have no shape are replaced in every report. Links on the disk are not followed. Windows limits time only, macOS time and files, not memory.
7. **A file with macros is refused. So is somebody's personal copy** (the mark of ADR 0019, in a PDF or in the words of any other file; an EPUB is no material at all): making it into a new book would wash the mark off. A PDF too damaged to look for a mark is refused too. Whoever wants to take a mark out by hand still can; this tool is no help with it.
8. **Losses are told** (`report.txt`, and as data for a screen): files left out and why, pages that stay pictures, missing pictures, what the table above calls reported, letters no font has, hosts that links lead to. Not told is what no reader sees on a page: scripts, comments, hidden parts. With more than one letter in a hundred without a font no PDF is made.

9. **A workspace and a lock file of its own** (`tools/book/Cargo.toml`). The typesetter and the readers bring some 160 packages and newer versions of two that the chain and the secret ballot use as well: in the common lock file they would have changed the bytes of the shipped ballot module. A tool for books must not touch either.

## What this does not do
- No recognition of letters in scans (OCR). Such pages can be read, not enlarged like text, not searched, and have no text print: a stolen scan is found by its exact file only.
- Fonts come for Latin, Greek and Cyrillic. Others need a folder with fonts (`--fonts`, e.g. Noto); the EPUB needs none, a phone has its own.
- Text from a PDF is put together by rules and can be wrong in tables and unusual layouts. It has to be read once.
- Old DOC and RTF: save as DOCX or ODT first.
- E-book and PDFs are separate files, for each carries the buyer's mark by itself. That they are sold as one is the package of task 2.77.
- True size for patterns and sheet music is task 2.80.

## Checked with
Tests of every kind of file; 1,463 single files of a real collection, on one computer (nothing of them is in this repository): 37 books in two minutes, 99.8 to 99.9 of a hundred words of the PDFs looked at arrived, no number missing; marks put in and read back, prints compared (`capita-marks`, `capita-prints`); broken and hostile bytes, deep nesting, a ZIP bomb (`tools/hostile`); the W3C's EPUBCheck in CI.

## Alternatives
- *On a host:* convenient for a phone, but strangers' unfinished work on somebody's server, computing time nobody pays, one more place to attack.
- *LibreOffice, Pandoc, a browser:* good at it, but hundreds of megabytes the seller must install, and none runs in the app.
- *An own typesetter on top of a PDF library:* smaller, but every script and every table would be ours to get right. Two outside opinions (small models, asked without the project) named the same: Typst, fed with data.
- *Pages of a PDF taken over as they are into the printed book:* keeps layout, but not a book any more, and nothing for the phone. `pages = true` where a seller wants it.
