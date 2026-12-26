// SPDX-License-Identifier: AGPL-3.0-only
//! Books and pages as the reader of the app gets them (ADR 0188).
#![allow(clippy::unwrap_used, clippy::panic, clippy::indexing_slicing)]

use capita_formats::book::Book;
use capita_formats::leaf::Leaves;
use capita_formats::reader::{draw, open, Opened};
use capita_formats::{make, Beside, Role, Rules};
use capita_hostile::{feed, rounds};
use capita_safe::zipped::{zip, Piece};
use image::{DynamicImage, ImageFormat, RgbImage};
use lopdf::{dictionary, Document, Object, Stream};
use std::io::Cursor;

const HEAD: &str = "<?xml version=\"1.0\"?><!DOCTYPE html><html xmlns=\"http://www.w3.org/1999/xhtml\" xmlns:epub=\"http://www.idpf.org/2007/ops\"><head><title>t</title><link rel=\"stylesheet\" href=\"a.css\"/></head><body class=\"x\">";

fn page(body: &str) -> String {
    format!("{HEAD}{body}</body></html>")
}

fn dot() -> Vec<u8> {
    let mut out = Cursor::new(Vec::new());
    DynamicImage::ImageRgb8(RgbImage::new(3, 2))
        .write_to(&mut out, ImageFormat::Png)
        .unwrap();
    out.into_inner()
}

/// A book of these pages, `p0.xhtml` and on, with a list of contents.
fn epub(pages: &[&str], list: &str, spine: &str) -> Vec<u8> {
    let all: Vec<(String, String)> = pages
        .iter()
        .enumerate()
        .map(|(n, p)| (format!("OPS/text/p{n}.xhtml"), page(p)))
        .collect();
    let items: String = (0..pages.len())
        .map(|n| {
            format!(
                "<item id=\"i{n}\" href=\"text/p{n}.xhtml\" media-type=\"application/xhtml+xml\"/>"
            )
        })
        .collect();
    let refs: String = (0..pages.len())
        .map(|n| format!("<itemref idref=\"i{n}\"/>"))
        .collect();
    let opf = format!("<package xmlns=\"http://www.idpf.org/2007/opf\" xmlns:dc=\"http://purl.org/dc/elements/1.1/\"><metadata><dc:title>Bread  &amp; salt</dc:title><dc:creator>Ada</dc:creator><dc:language>en</dc:language></metadata><manifest>{items}<item id=\"nav\" href=\"nav.xhtml\" properties=\"nav\" media-type=\"application/xhtml+xml\"/><item id=\"pic\" href=\"img/a%20b.png\" media-type=\"image/png\"/></manifest><spine{spine}>{refs}</spine></package>");
    let nav = page(&format!(
        "<nav epub:type=\"page-list\"><ol><li><a href=\"text/p0.xhtml\">1</a></li></ol></nav><nav epub:type=\"toc\"><h1>Contents</h1><ol>{list}</ol></nav>"
    ));
    let picture = dot();
    let mut pieces: Vec<(&str, &[u8])> = vec![
        ("mimetype", b"application/epub+zip"),
        ("META-INF/container.xml", b"<container xmlns=\"urn:oasis:names:tc:opendocument:xmlns:container\"><rootfiles><rootfile full-path=\"OPS/a.opf\"/></rootfiles></container>"),
        ("OPS/a.opf", opf.as_bytes()),
        ("OPS/nav.xhtml", nav.as_bytes()),
        ("OPS/img/a b.png", &picture),
        ("OPS/text/a.css", b"p { color: red }"),
    ];
    pieces.extend(all.iter().map(|(n, p)| (n.as_str(), p.as_bytes())));
    let piece = |(name, bytes): (&str, &[u8])| Piece {
        name: name.into(),
        bytes: bytes.to_vec(),
    };
    let pieces: Vec<Piece> = pieces.into_iter().map(piece).collect();
    zip(&pieces).unwrap()
}

fn book(bytes: &[u8]) -> Book {
    match open(bytes).unwrap() {
        Opened::Book(book) => *book,
        Opened::Leaves(_) => panic!("not a book"),
    }
}

fn body(html: &str) -> Vec<String> {
    book(&epub(&[html], "", "")).parts
}

#[test]
fn a_book_with_its_contents() {
    let list = "<li><a href=\"text/p0.xhtml\">One</a></li><li><a href=\"text/p1.xhtml#b\">Two <i>and</i>  more</a><ol><li><a href=\"text/p1.xhtml#none\">Inner</a></li><li><a href=\"text/gone.xhtml\">Gone</a></li></ol></li>";
    let made = epub(
        &[
            "<h1>One</h1><p>Good&nbsp;day</p>",
            "<p>a</p><p id=\"b\">b</p>",
        ],
        list,
        " page-progression-direction=\"rtl\"",
    );
    let book = book(&made);
    assert_eq!(book.title.as_deref(), Some("Bread & salt"));
    assert_eq!(book.author.as_deref(), Some("Ada"));
    assert_eq!(book.lang.as_deref(), Some("en"));
    assert!(book.rtl);
    assert_eq!(
        book.parts,
        [
            "<h1>One</h1><p>Good\u{a0}day</p>",
            "<p>a</p><p id=\"m0\">b</p>"
        ]
    );
    let lines: Vec<_> = book
        .contents
        .iter()
        .map(|l| (l.title.as_str(), l.depth, l.part, l.mark))
        .collect();
    assert_eq!(
        lines,
        [
            ("One", 0, 0, None),
            ("Two and more", 0, 1, Some(0)),
            ("Inner", 1, 1, None)
        ]
    );
    assert!(!book.left_out);
}

#[test]
fn nothing_of_a_stranger_but_words() {
    assert_eq!(
        body("<section class=\"x\" style=\"color:red\"><p class=\"y\" title=\"z\">a <a href=\"https://example.org/\">b</a> <span lang=\"de\">c</span></p></section>"),
        ["<div><p>a b c</p></div>"]
    );
    // letters that would be markup stay letters
    assert_eq!(
        body("<p>&lt;script&gt;alert(1)&lt;/script&gt; &amp;lt;</p>"),
        ["<p>&lt;script&gt;alert(1)&lt;/script&gt; &amp;lt;</p>"]
    );
    // out of an attribute leads no way
    let picture = body(
        "<p><img src=\"../img/a%20b.png\" alt=\"&quot; onerror=&quot;x&quot;&gt;&lt;b\"/></p>",
    );
    assert_eq!(
        picture,
        ["<p><img data-n=\"0\" alt=\"&quot; onerror=&quot;x&quot;&gt;&lt;b\"></p>"]
    );
    assert_eq!(
        body("<p lang='en\" onclick=\"x' dir='rtl\" x=\"'>a</p><table><tr><td colspan='2\" x=\"' rowspan='3'>b</td></tr></table>"),
        ["<p>a</p><table><tr><td rowspan=\"3\">b</td></tr></table>"]
    );
    // what is hidden stays hidden
    assert_eq!(body("<p hidden=\"hidden\">a</p><p>b</p>"), ["<p>b</p>"]);
}

/// Every element and attribute that comes out is one of ours.
#[test]
fn only_known_elements_come_out() {
    let names = "p h1 em table tr td ul li svg math mtext mglyph malignmark annotation-xml textarea template noscript plaintext xmp listing select option marquee title details dialog menu font center frameset canvas map area bdo bdi slot portal custom-element";
    let all: String = names
        .split(' ')
        .map(|n| format!("<{n} id=\"q\" title=\"&lt;/{n}&gt;\">w</{n}>"))
        .collect();
    let Ok(Opened::Book(book)) = open(&epub(&[&all], "", "")) else {
        return; // the check refused it whole: as good
    };
    let known = [
        "p", "h1", "em", "table", "tr", "td", "ul", "li", "math", "mtext", "img", "span",
    ];
    for piece in book.parts[0].split('<').skip(1) {
        let name = piece.trim_start_matches('/');
        let name = name.split([' ', '>']).next().unwrap();
        assert!(known.contains(&name), "{name}");
        assert!(!piece.contains("title="), "{piece}");
    }
}

#[test]
fn pictures_and_drawings() {
    let made = epub(
        &[
            "<svg xmlns=\"http://www.w3.org/2000/svg\" xmlns:xlink=\"http://www.w3.org/1999/xlink\" viewBox=\"0 0 3 2\"><title>Cover</title><image width=\"3\" height=\"2\" xlink:href=\"../img/a%20b.png\"/></svg>",
            "<p>x<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 1 1\"><desc>A \"square\"</desc><rect width=\"1\" height=\"1\"/></svg>y</p><p><img src=\"../img/a%20b.png\" alt=\"again\"/><img src=\"gone.png\" alt=\"lost\"/></p>",
        ],
        "",
        "",
    );
    let book = book(&made);
    assert_eq!(book.parts[0], "<img data-n=\"0\" alt=\"Cover\">");
    assert_eq!(
        book.parts[1],
        "<p>x<img data-n=\"1\" alt=\"A &quot;square&quot;\">y</p><p><img data-n=\"0\" alt=\"again\">lost</p>"
    );
    assert_eq!(book.pictures[0].mime, "image/png");
    assert_eq!(book.pictures[0].bytes, dot());
    assert_eq!(book.pictures[1].mime, "image/svg+xml");
    let drawing = String::from_utf8(book.pictures[1].bytes.clone()).unwrap();
    assert!(
        drawing.starts_with("<svg ") && drawing.ends_with("</svg>"),
        "{drawing}"
    );
    assert!(book.left_out);
}

#[test]
fn a_long_chapter_comes_in_pages() {
    let one = format!("<p>{}</p>", "word ".repeat(1_000));
    let long = format!("<section><div>{}</div></section>", one.repeat(40));
    let parts = body(&format!("{long}<p>end</p>"));
    assert_eq!(parts.len(), 4);
    for p in &parts {
        assert_eq!(p.matches("<div>").count(), p.matches("</div>").count());
        assert_eq!(p.matches("<p>").count(), p.matches("</p>").count());
    }
    let words: usize = parts.iter().map(|p| p.matches("word").count()).sum();
    assert_eq!(words, 40_000);
}

/// Small files that would hold up a phone: each page stays small, and no word
/// is lost.
#[test]
fn a_book_that_wants_to_stop_the_app() {
    let count = |html: &str, what: &str| html.matches(what).count();
    // Drawings without end: the first ones, and a word that some are missing.
    let many = book(&epub(&[&"<svg/>".repeat(20_000)], "", ""));
    assert_eq!(many.pictures.len(), 5_000);
    assert!(many.left_out);
    // One row of many cells, then many rows of one.
    let grid = format!(
        "<table><tbody><tr>{}</tr>{}</tbody></table>",
        "<td>a</td>".repeat(20_000),
        "<tr><td>b</td></tr>".repeat(20_000)
    );
    let parts = body(&grid);
    let all = parts.concat();
    assert_eq!(count(&all, "<td>b</td>"), 20_000);
    assert_eq!(count(&all, "<td>a</td>"), 100);
    assert_eq!(count(&all, "a") - count(&all, "table"), 20_000);
    for p in &parts {
        assert!(p.len() < 300_000 && count(p, "<t") < 21_000);
        assert_eq!(count(p, "<table>"), count(p, "</table>"));
        for table in p.split("<table>") {
            assert!(count(table, "<td>") <= 2_100);
        }
    }
    // Wide cells count as many; a table in a table is words.
    let wide = body("<table><tr><td colspan=\"90\">a</td><td colspan=\"20\">b</td><td><table><tr><td>c</td></tr></table></td></tr></table><p>d</p>");
    assert_eq!(
        wide,
        ["<table><tr><td colspan=\"90\">a</td> b    c</tr></table><p>d</p>"]
    );
    let inner = body(
        "<table><tr><td>a<table><tr><td>b</td><td>c</td></tr></table></td><td>d</td></tr></table>",
    );
    assert_eq!(
        inner,
        ["<table><tr><td>a   b c</td><td>d</td></tr></table>"]
    );
    // One paragraph without end, of elements or of letters.
    for one in [
        "<b>x</b>".repeat(200_000),
        "word ".repeat(400_000),
        "x".repeat(2_000_000),
    ] {
        let parts = body(&format!("<div><p>{one}</p></div>"));
        assert!(parts.len() > 3);
        for p in &parts {
            assert!(p.len() < 190_000 && count(p, "<b>") <= 6_002, "{}", p.len());
            assert!(p.starts_with("<div><p>") && p.ends_with("</p></div>"));
        }
        let letter = if one.contains("word") { "word" } else { "x" };
        assert_eq!(count(&parts.concat(), letter), count(&one, letter));
    }
    // Cells that reach down take their columns in every row they reach.
    let deep = "<tr><td colspan=\"60\" rowspan=\"3\">a</td></tr>".repeat(4);
    let deep = body(&format!("<table>{deep}</table>"));
    assert_eq!(count(&deep[0], "<td"), 2, "{deep:?}");
    // A browser opens each of these again in every paragraph.
    let dress: String = (0..100).map(|n| format!("<b lang=\"a{n}\">")).collect();
    let ends = "</b>".repeat(100);
    for p in body(&format!("<p>{dress}{}{ends}</p>", "<p>x</p>".repeat(5_000))) {
        assert!(count(&p, "<p>") < 80);
    }
    // One picture a million times is no million pages; a large drawing has
    // its page for itself, and words in the place of a picture are cut.
    let lines = "<path d=\"M0 0\"/>".repeat(15_000);
    let drawn = format!("<svg>{lines}</svg><p>a</p>").repeat(3);
    assert_eq!(body(&drawn).len(), 4);
    let instead = body(&format!("<p><img alt=\"{}\"/></p>", "x".repeat(900_000)));
    assert!(instead.concat().len() < 2_100);
    // A drawing that shows itself again and again, accents without end, and
    // letters that turn at every step.
    let twice: String = (1..=16)
        .map(|n| {
            let m = n - 1;
            format!("<g id=\"g{n}\"><use href=\"#g{m}\"/><use href=\"#g{m}\"/></g>")
        })
        .collect();
    let again = format!("<svg><path id=\"g0\" d=\"M0 0\"/>{twice}</svg><p>a</p>");
    let again = book(&epub(&[&again], "", ""));
    assert!(again.pictures.is_empty() && again.left_out);
    let accents = body(&format!("<p>e{} b</p>", "\u{301}".repeat(60_000)));
    assert_eq!(accents, [format!("<p>e{} b</p>", "\u{301}".repeat(15))]);
    for p in body(&format!("<p>{}</p>", "a\u{5d0}".repeat(20_000))) {
        assert!(count(&p, "a") < 1_200);
    }
    assert_eq!(
        body("<table><tr><td rowspan=\"0\">a</td></tr></table>"),
        ["<table><tr><td>a</td></tr></table>"]
    );
    // No book has so many pages.
    let pages = "<p>a</p><svg><g/></svg>".repeat(4_000);
    assert!(body(&pages).len() < 10);
}

#[test]
fn what_is_cut_goes_on_as_it_was() {
    // The numbers of a list, its language and its direction.
    let entry = |n: usize| format!("<li>{n} {}</li>", "word ".repeat(2_000));
    let list: String = (1..=100).map(entry).collect();
    let parts = body(&format!(
        "<div dir=\"rtl\" lang=\"he\"><ol start=\"5\">{list}</ol></div>"
    ));
    assert!(parts.len() > 2);
    for p in &parts {
        assert!(
            p.starts_with("<div lang=\"he\" dir=\"rtl\"><ol start=\""),
            "{}",
            &p[..80]
        );
        // The first whole entry has the number it had.
        let (_, rest) = p.split_once("start=\"").unwrap();
        let start: usize = rest.split('"').next().unwrap().parse().unwrap();
        let number = |n| {
            p.split("<li>")
                .nth(n)?
                .split(' ')
                .next()?
                .parse::<usize>()
                .ok()
        };
        let (cut, said) = number(1).map_or_else(|| (1, number(2).unwrap()), |n| (0, n));
        assert_eq!(said + 4, start + cut);
    }
}

fn rules() -> Rules {
    let text = include_str!("../../../rules/alpha.toml");
    Rules::read(&capita_rulefile::RuleSet::from_toml(text).unwrap()).unwrap()
}

/// A PDF on sale: two inches by one, with these orders.
fn pdf(orders: &str) -> Vec<u8> {
    let mut doc = Document::with_version("1.7");
    let pages = doc.new_object_id();
    let draw = doc.add_object(Stream::new(dictionary! {}, orders.as_bytes().to_vec()));
    let font = dictionary! { "Type" => "Font", "Subtype" => "Type1", "BaseFont" => "Helvetica" };
    let page = doc.add_object(dictionary! {
        "Type" => "Page", "Parent" => pages, "Contents" => draw,
        "Resources" => dictionary! { "Font" => dictionary! { "F" => font } },
    });
    doc.set_object(
        pages,
        dictionary! {
            "Type" => "Pages", "Count" => 1, "Kids" => vec![page.into()],
            "MediaBox" => vec![0.into(), 0.into(), 144.into(), Object::Integer(72)],
        },
    );
    let root = doc.add_object(dictionary! { "Type" => "Catalog", "Pages" => pages });
    doc.trailer.set("Root", root);
    let mut out = Vec::new();
    doc.save_to(&mut out).unwrap();
    let good = make("a.pdf", &out, &Beside::default(), &[], &rules()).unwrap();
    good.files
        .into_iter()
        .find(|f| f.role == Role::Work)
        .unwrap()
        .bytes
}

fn leaves(bytes: &[u8]) -> Leaves {
    match open(bytes).unwrap() {
        Opened::Leaves(leaves) => leaves,
        Opened::Book(_) => panic!("not a PDF"),
    }
}

#[test]
fn a_page_in_dots_and_words() {
    let leaves = leaves(&pdf(
        "0 0 0 rg 0 0 72 72 re f BT /F 12 Tf 80 30 Td (Good day) Tj ET",
    ));
    let sizes = leaves.sizes();
    let first = sizes[0];
    let wide = 400;
    let leaf = draw(&leaves, 0, wide).unwrap();
    assert!(leaf.wide.abs_diff(wide) <= 1, "{}", leaf.wide);
    let seen = f64::from(leaf.high) / f64::from(leaf.wide);
    let paper = f64::from(first.high) / f64::from(first.wide);
    assert!((seen - paper).abs() < 0.01);
    assert_eq!(
        leaf.dots.len(),
        usize::try_from(leaf.wide * leaf.high * 4).unwrap()
    );
    assert!(
        leaf.dots.chunks(4).all(|d| d[3] == 255),
        "nothing shines through"
    );
    assert!(leaf.dots.chunks(4).any(|d| d[..3] == [0, 0, 0]));
    assert!(
        leaf.words.as_deref().unwrap().contains("Good day"),
        "{:?}",
        leaf.words
    );
    // more than a phone holds: smaller, the shape stays
    let huge = draw(&leaves, 0, u32::MAX).unwrap();
    assert!(huge.wide <= 8_193 && huge.dots.len() <= 50 * 1024 * 1024);
    assert!(draw(&leaves, sizes.len(), wide).is_err());
}

#[test]
fn a_page_without_words_says_so() {
    let leaves = leaves(&pdf("0 0 72 72 re f"));
    // sheets carry a number and a line to measure: the page itself has none
    let words = draw(&leaves, 0, 100).unwrap().words.unwrap_or_default();
    assert!(!words.contains("Good"), "{words}");
}

#[test]
fn nothing_else_opens() {
    assert!(open(&dot()).is_err());
    assert!(open(b"").is_err());
    // a PDF as it came from somewhere: only what our own maker writes opens
    let mut raw = pdf("0 0 9 9 re f");
    raw.extend_from_slice(b"%more");
    assert!(open(&raw).is_err());
    assert!(open(&epub(&["<script>x</script>"], "", "")).is_err());
    assert!(open(&epub(&["<p onclick=\"x\">a</p>"], "", "")).is_err());
}

#[test]
fn hostile_books_and_pages() {
    let good = [
        epub(
            &["<h1>a</h1><p id=\"b\">b</p>"],
            "<li><a href=\"text/p0.xhtml#b\">B</a></li>",
            "",
        ),
        pdf("BT /F 12 Tf 8 30 Td (Good day) Tj ET"),
    ];
    feed("a.epub", &good, rounds(300), |bytes| match open(bytes) {
        Ok(Opened::Leaves(l)) => drop(draw(&l, 0, 50)),
        Ok(Opened::Book(b)) => assert!(!b.parts.is_empty()),
        Err(_) => {}
    });
}
