// Capita Money – capita-books
// Copyright (C) 2026 Capita Money contributors
// SPDX-License-Identifier: AGPL-3.0-only
//! The e-book: EPUB 3, with a table of contents for old readers too.
//!
//! One file per chapter, one plain style sheet, no script, no font, nothing
//! from outside. The reader's own settings (size, font, night) all work.

use crate::model::{Block, Book, Run, Shown};
use crate::{ident, MakeError};
use std::fmt::Write as _;
use std::io::{Cursor, Write as _};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, DateTime, ZipWriter};

const STYLE: &str = "\
body{margin:0 4%;line-height:1.45}\n\
h1,h2,h3,h4,h5,h6{line-height:1.2;text-align:start;hyphens:none;break-after:avoid}\n\
h1{font-size:1.5em;margin:1em 0}\n\
p{margin:0 0 .8em}\n\
img{max-width:100%;max-height:95vh}\n\
figure{margin:1em 0;text-align:center;break-inside:avoid}\n\
table{border-collapse:collapse;margin:1em 0;font-size:.9em}\n\
td,th{border:1px solid #888;padding:.3em .5em;vertical-align:top;text-align:start}\n\
pre{white-space:pre-wrap;font-size:.9em}\n\
blockquote{margin:1em 1.5em}\n\
aside{font-size:.85em;margin-top:1em}\n\
hr{width:30%}\n\
.title{text-align:center;margin-top:25%}\n\
.title h1{font-size:2em;text-align:center}\n\
.imprint{margin-top:4em;font-size:.85em}\n\
.cover{margin:0;text-align:center}\n\
nav ol{list-style:none;padding:0}\n\
nav li{margin:.5em 0}\n";

fn safe(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            // letters XML does not know
            '\u{fffe}' | '\u{ffff}' => {}
            c if c.is_control() && c != '\n' => {}
            c => out.push(c),
        }
    }
    out
}

fn picture_name(book: &Book, n: usize) -> String {
    let png = book.pictures.get(n).is_some_and(|p| p.png);
    format!("p{n}.{}", if png { "png" } else { "jpg" })
}

/// Writes one chapter.
struct Page<'a> {
    book: &'a Book,
    out: String,
    notes: Vec<Vec<Run>>,
}

impl Page<'_> {
    /// Adds text to a `String`, which cannot fail.
    fn add(&mut self, args: std::fmt::Arguments<'_>) {
        let _ = self.out.write_fmt(args);
    }

    fn runs(&mut self, runs: &[Run]) {
        for r in runs {
            if !r.note.is_empty() {
                self.notes.push(r.note.clone());
                let n = self.notes.len();
                self.add(format_args!(
                    "<sup><a epub:type=\"noteref\" role=\"doc-noteref\" id=\"r{n}\" href=\"#n{n}\">{n}</a></sup>"
                ));
                continue;
            }
            let d = &r.dress;
            let mut tags: Vec<(String, &str)> = Vec::new();
            if let Some(to) = &d.to {
                let to = match to.strip_prefix('#') {
                    Some(n) => format!("c{n}.xhtml"),
                    None => safe(to),
                };
                tags.push((format!("a href=\"{to}\""), "a"));
            }
            for (on, tag) in [
                (d.bold, "strong"),
                (d.italic, "em"),
                (d.code, "code"),
                (d.raised, "sup"),
                (d.lowered, "sub"),
            ] {
                if on {
                    tags.push((tag.to_owned(), tag));
                }
            }
            for (open, _) in &tags {
                self.add(format_args!("<{open}>"));
            }
            self.out.push_str(&safe(&r.text).replace('\n', "<br/>\n"));
            for (_, tag) in tags.iter().rev() {
                self.add(format_args!("</{tag}>"));
            }
        }
    }

    fn picture(&mut self, shown: &Shown, alt: &str) {
        if let Shown::Here(n) = shown {
            let name = picture_name(self.book, *n);
            let alt = safe(alt);
            self.add(format_args!(
                "<figure><img src=\"{name}\" alt=\"{alt}\"/></figure>\n"
            ));
        }
    }

    fn blocks(&mut self, blocks: &[Block]) {
        for block in blocks {
            match block {
                Block::Heading { level, runs } => {
                    let level = (*level).clamp(2, 6);
                    self.add(format_args!("<h{level}>"));
                    self.runs(runs);
                    self.add(format_args!("</h{level}>\n"));
                }
                Block::Paragraph { runs } => {
                    self.out.push_str("<p>");
                    self.runs(runs);
                    self.out.push_str("</p>\n");
                }
                Block::List { from, items } => {
                    match from {
                        None => self.out.push_str("<ul>\n"),
                        Some(1) => self.out.push_str("<ol>\n"),
                        Some(n) => self.add(format_args!("<ol start=\"{n}\">\n")),
                    }
                    for item in items {
                        self.out.push_str("<li>");
                        self.blocks(item);
                        self.out.push_str("</li>\n");
                    }
                    self.out
                        .push_str(if from.is_some() { "</ol>\n" } else { "</ul>\n" });
                }
                Block::Quote { blocks } => {
                    self.out.push_str("<blockquote>\n");
                    self.blocks(blocks);
                    self.out.push_str("</blockquote>\n");
                }
                Block::Code { text } => {
                    let text = safe(text);
                    self.add(format_args!("<pre>{text}</pre>\n"));
                }
                Block::Table { header, rows } => {
                    self.out.push_str("<table>\n");
                    for (n, row) in rows.iter().enumerate() {
                        let cell = if *header && n == 0 { "th" } else { "td" };
                        self.out.push_str("<tr>");
                        for runs in row {
                            self.add(format_args!("<{cell}>"));
                            self.runs(runs);
                            self.add(format_args!("</{cell}>"));
                        }
                        self.out.push_str("</tr>\n");
                    }
                    self.out.push_str("</table>\n");
                }
                Block::Picture { picture, alt } | Block::Page { picture, alt } => {
                    self.picture(picture, alt);
                }
                Block::Rule => self.out.push_str("<hr/>\n"),
            }
        }
    }

    fn feet(&mut self) {
        for (n, note) in (1usize..).zip(std::mem::take(&mut self.notes)) {
            self.add(format_args!(
                "<aside epub:type=\"footnote\" role=\"doc-footnote\" id=\"n{n}\"><p><a href=\"#r{n}\">{n}</a> "
            ));
            self.runs(&note);
            self.out.push_str("</p></aside>\n");
        }
    }
}

fn page(book: &Book, title: &str, body: &str) -> String {
    let (title, lang) = (safe(title), safe(&book.language));
    let dir = if book.from_right { "rtl" } else { "ltr" };
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE html>\n\
         <html xmlns=\"http://www.w3.org/1999/xhtml\" xmlns:epub=\"http://www.idpf.org/2007/ops\" lang=\"{lang}\" xml:lang=\"{lang}\" dir=\"{dir}\">\n\
         <head><title>{title}</title><link rel=\"stylesheet\" type=\"text/css\" href=\"style.css\"/></head>\n\
         <body>\n{body}</body>\n</html>\n"
    )
}

/// The package document: what is in the book, in which order.
fn package(book: &Book, id: &str) -> String {
    let mut items = String::new();
    let mut spine = String::new();
    let mut item = |id: &str, file: &str, kind: &str, more: &str| {
        let _ = writeln!(
            items,
            "<item id=\"{id}\" href=\"{file}\" media-type=\"{kind}\"{more}/>"
        );
    };
    const PAGE: &str = "application/xhtml+xml";
    item("style", "style.css", "text/css", "");
    item("ncx", "toc.ncx", "application/x-dtbncx+xml", "");
    item("nav", "nav.xhtml", PAGE, " properties=\"nav\"");
    if book.cover.is_some() {
        item("cover", "cover.xhtml", PAGE, "");
        spine.push_str("<itemref idref=\"cover\"/>\n");
    }
    item("title", "title.xhtml", PAGE, "");
    spine.push_str("<itemref idref=\"title\"/>\n<itemref idref=\"nav\"/>\n");
    for n in 0..book.chapters.len() {
        item(&format!("c{n}"), &format!("c{n}.xhtml"), PAGE, "");
        let _ = writeln!(spine, "<itemref idref=\"c{n}\"/>");
    }
    for (n, p) in book.pictures.iter().enumerate() {
        let kind = if p.png { "image/png" } else { "image/jpeg" };
        let more = if book.cover == Some(n) {
            " properties=\"cover-image\""
        } else {
            ""
        };
        item(&format!("p{n}"), &picture_name(book, n), kind, more);
    }
    let old_cover = book.cover.map_or(String::new(), |n| {
        format!("<meta name=\"cover\" content=\"p{n}\"/>\n")
    });
    let whole = if book.subtitle.is_empty() {
        safe(&book.title)
    } else {
        format!("{} – {}", safe(&book.title), safe(&book.subtitle))
    };
    let rights = if book.imprint.is_empty() {
        String::new()
    } else {
        format!("<dc:rights>{}</dc:rights>\n", safe(&book.imprint))
    };
    let (author, lang, date) = (safe(&book.author), safe(&book.language), &book.date);
    let way = if book.from_right { "rtl" } else { "ltr" };
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
         <package xmlns=\"http://www.idpf.org/2007/opf\" version=\"3.0\" unique-identifier=\"id\" xml:lang=\"{lang}\">\n\
         <metadata xmlns:dc=\"http://purl.org/dc/elements/1.1/\">\n\
         <dc:identifier id=\"id\">urn:uuid:{id}</dc:identifier>\n\
         <dc:title>{whole}</dc:title>\n<dc:creator>{author}</dc:creator>\n\
         <dc:language>{lang}</dc:language>\n<dc:date>{date}</dc:date>\n{rights}\
         <meta property=\"dcterms:modified\">{date}T00:00:00Z</meta>\n{old_cover}\
         </metadata>\n<manifest>\n{items}</manifest>\n\
         <spine toc=\"ncx\" page-progression-direction=\"{way}\">\n{spine}</spine>\n</package>\n"
    )
}

/// The table of contents for readers of 2010.
fn ncx(book: &Book, id: &str) -> String {
    let mut points = String::new();
    for (n, c) in book.chapters.iter().enumerate() {
        let title = safe(&c.title);
        let _ = writeln!(
            points,
            "<navPoint id=\"c{n}\" playOrder=\"{}\"><navLabel><text>{title}</text></navLabel><content src=\"c{n}.xhtml\"/></navPoint>",
            n.saturating_add(1)
        );
    }
    let title = safe(&book.title);
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
         <ncx xmlns=\"http://www.daisy.org/z3986/2005/ncx/\" version=\"2005-1\">\n<head>\
         <meta name=\"dtb:uid\" content=\"urn:uuid:{id}\"/><meta name=\"dtb:depth\" content=\"1\"/>\
         <meta name=\"dtb:totalPageCount\" content=\"0\"/><meta name=\"dtb:maxPageNumber\" content=\"0\"/>\
         </head>\n<docTitle><text>{title}</text></docTitle>\n<navMap>\n{points}</navMap>\n</ncx>\n"
    )
}

/// The book as EPUB. The same book gives the same file, byte by byte.
///
/// # Errors
/// [`MakeError`] if the archive cannot be written.
pub fn epub(book: &Book) -> Result<Vec<u8>, MakeError> {
    let told = |e: zip::result::ZipError| MakeError(format!("the e-book: {e}"));
    let id = ident(book);
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    let plain = SimpleFileOptions::default()
        .last_modified_time(DateTime::default())
        .compression_method(CompressionMethod::Stored);
    let packed = plain.compression_method(CompressionMethod::Deflated);
    let mut put = |name: &str, bytes: &[u8], how: SimpleFileOptions| {
        zip.start_file(name, how).map_err(told)?;
        zip.write_all(bytes).map_err(|e| told(e.into()))
    };
    put("mimetype", b"application/epub+zip", plain)?;
    let container = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
        <container version=\"1.0\" xmlns=\"urn:oasis:names:tc:opendocument:xmlns:container\">\
        <rootfiles><rootfile full-path=\"book/book.opf\" media-type=\"application/oebps-package+xml\"/></rootfiles></container>\n";
    put("META-INF/container.xml", container.as_bytes(), packed)?;
    put("book/book.opf", package(book, &id).as_bytes(), packed)?;
    put("book/toc.ncx", ncx(book, &id).as_bytes(), packed)?;
    put("book/style.css", STYLE.as_bytes(), packed)?;

    if let Some(n) = book.cover {
        let name = picture_name(book, n);
        let body = format!(
            "<section epub:type=\"cover\" class=\"cover\"><img src=\"{name}\" alt=\"{}\"/></section>\n",
            safe(&book.title)
        );
        let cover = page(book, &book.title, &body);
        put("book/cover.xhtml", cover.as_bytes(), packed)?;
    }
    let mut body = format!(
        "<section epub:type=\"titlepage\" class=\"title\">\n<h1>{}</h1>\n",
        safe(&book.title)
    );
    for (class, line) in [
        ("subtitle", &book.subtitle),
        ("author", &book.author),
        ("imprint", &book.imprint),
    ] {
        if !line.is_empty() {
            let _ = writeln!(body, "<p class=\"{class}\">{}</p>", safe(line));
        }
    }
    body.push_str("</section>\n");
    let title = page(book, &book.title, &body);
    put("book/title.xhtml", title.as_bytes(), packed)?;

    let mut body = format!(
        "<nav epub:type=\"toc\" id=\"toc\" role=\"doc-toc\">\n<h1>{}</h1>\n<ol>\n",
        safe(&book.contents)
    );
    for (n, c) in book.chapters.iter().enumerate() {
        let title = safe(&c.title);
        let _ = writeln!(body, "<li><a href=\"c{n}.xhtml\">{title}</a></li>");
    }
    body.push_str("</ol>\n</nav>\n");
    let nav = page(book, &book.contents, &body);
    put("book/nav.xhtml", nav.as_bytes(), packed)?;

    for (n, c) in book.chapters.iter().enumerate() {
        let mut chapter = Page {
            book,
            out: format!("<h1>{}</h1>\n", safe(&c.title)),
            notes: Vec::new(),
        };
        chapter.blocks(&c.blocks);
        chapter.feet();
        let text = page(book, &c.title, &chapter.out);
        put(&format!("book/c{n}.xhtml"), text.as_bytes(), packed)?;
    }
    for (n, p) in book.pictures.iter().enumerate() {
        put(&format!("book/{}", picture_name(book, n)), &p.bytes, plain)?;
    }
    Ok(zip.finish().map_err(told)?.into_inner())
}
