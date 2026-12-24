// SPDX-License-Identifier: AGPL-3.0-only
//! Files of every kind become books, and the books still work with the
//! marks (ADR 0019) and the prints (ADR 0058) of the market.
#![allow(clippy::unwrap_used, clippy::panic, clippy::indexing_slicing)]

mod samples;

use capita_books::bind::{bind, Read};
use capita_books::list::{counted, first, List};
use capita_books::model::{words, Block, Book, Chapter, Finding, Part, Run, Shown};
use capita_books::read::read;
use capita_books::{epub::epub, print::pdf, Paper};
use capita_goods::registry::{Match, Print};
use capita_marks::payload::Payload;
use capita_prints::Prints;
use samples::*;
use std::collections::BTreeMap;
use std::io::Read as _;

fn part(name: &str, bytes: &[u8]) -> Part {
    read(name, bytes, false).unwrap_or_else(|why| panic!("{name}: {why}"))
}

fn text(part: &Part) -> String {
    serde_json::to_string(&part.blocks).unwrap()
}

/// The books of the sample list, and what their seller is told.
fn books() -> Vec<(Book, Vec<(String, Finding)>)> {
    let files = course();
    let names: Vec<String> = files.iter().map(|(n, _)| n.clone()).collect();
    let list = List::read(LIST).unwrap();
    let plan = list.plan(&names).unwrap();
    let parts: BTreeMap<String, Read> = files
        .iter()
        .map(|(n, b)| (n.clone(), read(n, b, false)))
        .collect();
    list.book
        .iter()
        .zip(&plan.books)
        .map(|(b, places)| bind(&list, b, places, &parts, "2026-01-01").unwrap())
        .collect()
}

#[test]
fn markdown_keeps_its_shape() {
    let p = part("baking/introduction.md", MARKDOWN.as_bytes());
    assert_eq!(p.title.as_deref(), Some("Bread for beginners"));
    let json = text(&p);
    assert!(
        !json.contains("alert") && !json.contains("nobody"),
        "{json}"
    );
    assert!(matches!(&p.blocks[1], Block::Heading { level: 2, .. }));
    let Block::Paragraph { runs } = &p.blocks[0] else {
        panic!("{json}")
    };
    assert!(runs.iter().any(|r| r.text == "four" && r.dress.bold));
    assert!(runs
        .iter()
        .any(|r| words(&r.note) == "Time is the cheapest thing in the kitchen."));
    let Block::List {
        from: Some(1),
        items,
    } = &p.blocks[2]
    else {
        panic!("{json}")
    };
    assert_eq!(items.len(), 3);
    assert!(matches!(&items[1][1], Block::List { from: None, items } if items.len() == 2));
    assert!(matches!(&p.blocks[3], Block::Table { header: true, rows } if rows.len() == 3));
    assert!(matches!(&p.blocks[4], Block::Quote { .. }));
    assert!(
        matches!(&p.blocks[5], Block::Picture { picture: Shown::File(f), alt }
        if f == "baking/pictures/oven.jpg" && alt == "The oven of the village")
    );
    assert!(matches!(&p.blocks[6], Block::Code { text } if text == "flour + water = dough"));
}

#[test]
fn a_web_page_gives_words_and_nothing_else() {
    let p = part("baking/lesson 2.html", HTML.as_bytes());
    let json = text(&p);
    assert_eq!(p.title.as_deref(), Some("Kneading"));
    for never in [
        "steal",
        "evil",
        "secret",
        "Home",
        "iframe",
        "color",
        "javascript",
    ] {
        assert!(!json.contains(never), "{never} in {json}");
    }
    assert!(json.contains("enough & good") && json.contains("Resting"));
    // the outside picture is not fetched, and the seller is told
    assert!(p
        .findings
        .iter()
        .any(|f| matches!(f, Finding::PictureMissing { name, .. } if name.contains("count.gif"))));
}

#[test]
fn plain_text_knows_a_poem_from_a_broken_line() {
    let p = part("x.txt", TEXT.as_bytes());
    assert_eq!(p.title.as_deref(), Some("The evening loaf"));
    let Block::Paragraph { runs } = &p.blocks[0] else {
        panic!()
    };
    assert!(!runs[0].text.contains('\n') && runs[0].text.contains("any more and because"));
    assert_eq!(
        p.blocks[1],
        Block::Paragraph {
            runs: vec![Run::plain("flour\nwater\nsalt")]
        }
    );
    // what old Windows programs wrote
    let p = part("alt.txt", b"Gr\xfc\xdfe aus K\xf6ln, sagte sie.");
    assert_eq!(
        text(&p),
        text(&part("neu.txt", "Grüße aus Köln, sagte sie.".as_bytes()))
    );
}

#[test]
fn letters_of_word_and_libreoffice() {
    let p = part("knots/introduction.docx", &docx(false));
    let json = text(&p);
    assert_eq!(p.title.as_deref(), Some("Rope and patience"));
    assert!(
        json.contains("So the sailors say.") && !json.contains("deleted"),
        "{json}"
    );
    assert!(
        json.contains(r#""text":"that can be undone","bold":true"#),
        "{json}"
    );
    assert!(json.contains("https://example.org/harbour"));
    let Block::List {
        from: Some(1),
        items,
    } = &p.blocks[2]
    else {
        panic!("{json}")
    };
    assert_eq!(items.len(), 2);
    assert!(matches!(&items[0][1], Block::List { from: None, items } if items.len() == 2));
    assert!(p.blocks.iter().any(|b| matches!(b, Block::Table { .. })));
    assert_eq!(p.pictures.len(), 1);

    let p = part("knots/lesson 1.odt", &odt(false));
    let json = text(&p);
    assert_eq!(p.title.as_deref(), Some("The bowline"));
    assert!(
        json.contains("The tree is the rope.") && !json.contains("old words"),
        "{json}"
    );
    assert!(
        json.contains(r#""text":"round the tree","bold":true"#),
        "{json}"
    );
    assert!(p
        .blocks
        .iter()
        .any(|b| matches!(b, Block::List { from: Some(1), items } if items.len() == 2)));
    assert!(p
        .blocks
        .iter()
        .any(|b| matches!(b, Block::Picture { alt, .. } if alt == "Another pattern")));
}

#[test]
fn what_is_refused_says_why() {
    let refused = |name: &str, bytes: &[u8]| read(name, bytes, false).unwrap_err();
    assert!(refused("a.docx", &docx(true)).contains("macros"));
    assert!(refused("a.odt", &odt(true)).contains("macros"));
    assert!(refused("a.txt", b"  \n ").contains("empty"));
    assert!(refused("a.doc", &[0xd0, 0xcf, 0x11, 0xe0, 0, 0]).contains("DOCX"));
    assert!(refused("a.css", b"p{}").contains(".css"));
    assert!(refused("a.bin", &[1, 0, 2, 0]).contains("not a kind of file"));
}

#[test]
fn photos_lose_their_notes() {
    // an EXIF piece with a place, as a phone writes it
    let mut jpeg = photo(300, 200);
    let note = b"Exif\0\0MM\0*\0\0\0\x08\0\0SECRET PLACE 52.5N 13.4E";
    let len = u16::try_from(note.len() + 2).unwrap().to_be_bytes();
    let piece = [&[0xff, 0xe1], &len[..], &note[..]].concat();
    jpeg.splice(2..2, piece);
    let p = part("photo.jpg", &jpeg);
    let clean = &p.pictures[0];
    assert!(!clean.bytes.windows(6).any(|w| w == b"SECRET"));
    assert_eq!((clean.width, clean.height, clean.png), (300, 200, false));
}

#[test]
fn a_list_makes_two_books_in_the_order_people_count() {
    let books = books();
    let titles = |b: &Book| {
        b.chapters
            .iter()
            .map(|c| c.title.clone())
            .collect::<Vec<_>>()
    };
    let (one, told) = &books[0];
    assert_eq!(titles(one), ["Bread for beginners", "Rope and patience"]);
    assert_eq!(one.cover, Some(0));
    assert!(told
        .iter()
        .any(|(_, f)| matches!(f, Finding::LinksOutside { hosts } if hosts == &["example.org"])));
    // the second lesson is in the other book: no link that leads nowhere
    assert!(!serde_json::to_string(&one.chapters)
        .unwrap()
        .contains("lesson 2"));
    let (two, _) = &books[1];
    // the drawing joins the chapter before it
    assert_eq!(
        titles(two),
        ["Kneading", "The evening loaf", "The first knot"]
    );
    assert!(matches!(
        two.chapters[2].blocks.last(),
        Some(Block::Picture { .. })
    ));

    let mut names = vec!["b 10".to_owned(), "b 9".into(), "a".into(), "B 1".into()];
    names.sort_by(|a, b| counted(a, b));
    assert_eq!(names, ["a", "B 1", "b 9", "b 10"]);
    // the first list is a list
    let list = first(&names, 3).replace("\"\"", "\"en\"");
    assert_eq!(
        List::read(&list).unwrap().plan(&names).unwrap().books[0].len(),
        3
    );
}

#[test]
fn a_list_with_a_mistake_says_which() {
    let names = vec!["a.txt".to_owned()];
    let plan = |chapters: &str| {
        let list =
            format!("[[book]]\ntitle=\"T\"\nauthor=\"A\"\nlanguage=\"en\"\nchapters=[{chapters}]");
        List::read(&list).and_then(|l| l.plan(&names)).unwrap_err()
    };
    assert!(plan("\"b.txt\"").contains("no file fits b.txt"));
    assert!(plan("\"*.md\"").contains("no file fits *.md"));
    assert!(List::read("[[book]]\ntitle=\"T\"\nchapters=[]")
        .unwrap_err()
        .contains("no author"));
}

/// Everything an e-book has to keep, as far as this test can tell; CI has
/// the checker of the W3C look too (`tools/book`).
#[test]
fn the_e_book_is_sound() {
    for (book, _) in books() {
        let file = epub(&book).unwrap();
        assert_eq!(file, epub(&book).unwrap(), "the same book, the same file");
        assert_eq!(&file[30..58], b"mimetypeapplication/epub+zip");
        let mut zip = zip::ZipArchive::new(std::io::Cursor::new(&file)).unwrap();
        let names: Vec<String> = (0..zip.len())
            .map(|i| zip.by_index(i).unwrap().name().unwrap().into_owned())
            .collect();
        let mut opf = String::new();
        zip.by_name("book/book.opf")
            .unwrap()
            .read_to_string(&mut opf)
            .unwrap();
        for name in names
            .iter()
            .filter(|n| n.starts_with("book/") && *n != "book/book.opf")
        {
            let short = name.strip_prefix("book/").unwrap();
            assert!(
                opf.contains(&format!("href=\"{short}\"")),
                "{name} is not listed"
            );
        }
        for name in names
            .iter()
            .filter(|n| n.ends_with("html") || n.ends_with("opf") || n.ends_with("ncx"))
        {
            let mut text = String::new();
            zip.by_name(name)
                .unwrap()
                .read_to_string(&mut text)
                .unwrap();
            let options = roxmltree::ParsingOptions {
                allow_dtd: true,
                ..Default::default()
            };
            let doc = roxmltree::Document::parse_with_options(&text, options).unwrap();
            assert!(!text.contains("<script") && !text.contains("onload"));
            for n in doc.descendants() {
                for a in ["src", "href"] {
                    let to = n.attribute(a).unwrap_or("#");
                    let (to, id) = to.split_once('#').unwrap_or((to, ""));
                    let outside = to.starts_with("https://");
                    assert!(
                        to.is_empty() || outside || names.contains(&format!("book/{to}")),
                        "{name}: {to}"
                    );
                    assert!(
                        id.is_empty() || doc.descendants().any(|d| d.attribute("id") == Some(id))
                    );
                }
            }
        }
    }
}

/// The marks of a sale go in, are read back, and the book is known again.
#[test]
fn marks_and_prints_work_on_both_forms() {
    let long: Vec<String> = (0..40)
        .map(|i| format!("Paragraph {i} tells of the {} baker who sold {} loaves before noon, and of the {} children waiting at door {}.",
            ["old", "young", "tired", "merry"][i % 4], i * 7 + 3, i % 9 + 2, i * 13 % 101))
        .collect();
    let parts: BTreeMap<String, Read> = [(
        "tale.txt".to_owned(),
        read("tale.txt", long.join("\n\n").as_bytes(), false),
    )]
    .into();
    let list = List::read(
        "author=\"A. Name\"\nlanguage=\"en\"\n[[book]]\ntitle=\"Tales\"\nchapters=[\"tale.txt\"]",
    )
    .unwrap();
    let plan = list.plan(&["tale.txt".into()]).unwrap();
    let (tales, _) = bind(&list, &list.book[0], &plan.books[0], &parts, "2026-12-24").unwrap();
    let rules = capita_rules::alpha::goods().unwrap();
    let payload = Payload::for_sale(
        b"a secret of the market service, 32+ bytes long",
        "SALE-1",
        0,
    )
    .unwrap();
    let forms = |b: &Book| {
        [
            epub(b).unwrap(),
            pdf(b, Paper::A4, &[]).unwrap().0,
            pdf(b, Paper::Letter, &[]).unwrap().0,
        ]
    };
    let mut all: Vec<Vec<u8>> = forms(&tales).to_vec();
    for (book, _) in books() {
        for file in forms(&book) {
            let copy = capita_marks::personalise(&file, &payload).unwrap();
            let found = capita_marks::read(&copy).unwrap();
            assert_eq!((found.payload, found.mixed), (Some(payload), false));
            assert!(found.found.len() > 2, "more than one layer");
            let before = Prints::of(&file).unwrap();
            assert!(
                matches!(Prints::of(&copy).unwrap().matches(&before, &rules), Some(Match::Similar(s)) if s.ppm() > 900_000)
            );
        }
    }
    // a text sold as a file, the e-book, A4 and Letter: one work
    all.push(long.join("\n\n").into_bytes());
    let prints: Vec<Prints> = all.iter().map(|f| Prints::of(f).unwrap()).collect();
    for a in &prints {
        for b in &prints {
            assert!(a.matches(b, &rules).is_some());
        }
    }
    let other = Prints::of(&epub(&books()[0].0).unwrap()).unwrap();
    assert!(prints[0].matches(&other, &rules).is_none());

    // a marked copy is no material for a new book, whatever its form
    for file in &all {
        let copy = capita_marks::personalise(file, &payload).unwrap();
        let name = if copy.starts_with(b"%PDF") {
            "x.pdf"
        } else {
            "x.txt"
        };
        assert!(read(name, &copy, false).is_err(), "washed the mark off");
    }
}

#[test]
fn a_pdf_with_text_becomes_text_again() {
    let (book, _) = &books()[0];
    let (file, gone) = pdf(book, Paper::A4, &[]).unwrap();
    assert_eq!(gone, "");
    let p = part("old book.pdf", &file);
    let json = text(&p);
    assert!(
        json.contains("You may sit down") || json.contains("you may sit down"),
        "{json}"
    );
    assert!(
        p.blocks
            .iter()
            .any(|b| matches!(b, Block::Heading { runs, .. } if words(runs) == "What you need")),
        "{json}"
    );
    assert!(
        json.contains("Whoever hurries eats stones, said the baker of the village."),
        "{json}"
    );
    assert!(!p.pictures.is_empty());
    assert!(p
        .findings
        .iter()
        .any(|f| matches!(f, Finding::TextFromPages { .. })));
    // the same file with its pages kept
    let kept = read("old book.pdf", &file, true).unwrap();
    assert!(kept.blocks.iter().all(|b| matches!(b, Block::Page { .. })));
}

/// A PDF of an old program: lines, a divided word, a picture, then a scan.
#[test]
fn an_old_pdf_becomes_paragraphs() {
    let p = part("old.pdf", include_bytes!("samples/page.pdf"));
    assert_eq!(p.title.as_deref(), Some("The old harbour"));
    let Block::Paragraph { runs } = &p.blocks[0] else {
        panic!("{:?}", p.blocks)
    };
    assert_eq!(words(runs), "The boats came in late that evening, and the men who had waited on the pier since noon went home without a word, because the sea had been kind.");
    assert!(matches!(p.blocks[1], Block::Picture { .. }));
    assert!(matches!(p.blocks[2], Block::Page { .. }));
    assert!(p.findings.contains(&Finding::PagesAsPictures {
        pages: vec![2],
        of: 2
    }));
}

#[test]
fn scans_stay_pages_and_the_seller_is_told() {
    let scan = Book {
        title: "x".into(),
        author: "x".into(),
        language: "en".into(),
        date: "2026-12-24".into(),
        ..Book::default()
    };
    // a book whose chapters are nothing but pictures of pages
    let part_of = part("page.jpg", &photo(800, 1100));
    let page = Block::Page {
        picture: Shown::Here(0),
        alt: String::new(),
    };
    let chapters = vec![Chapter {
        title: "Pages".into(),
        blocks: vec![page.clone(), page],
    }];
    let (file, _) = pdf(
        &Book {
            chapters,
            pictures: part_of.pictures,
            ..scan
        },
        Paper::A4,
        &[],
    )
    .unwrap();
    let p = part("scan.pdf", &file);
    let pages = p.findings.iter().find_map(|f| match f {
        Finding::PagesAsPictures { pages, .. } => Some(pages.len()),
        _ => None,
    });
    assert_eq!(pages, Some(2), "{:?}", p.findings);
    assert_eq!(
        p.blocks
            .iter()
            .filter(|b| matches!(b, Block::Page { .. }))
            .count(),
        2
    );
}

#[test]
fn letters_without_a_font_are_told() {
    let mut book = books().remove(0).0;
    book.chapters[0].title.push('語');
    let (_, gone) = pdf(&book, Paper::A4, &[]).unwrap();
    assert_eq!(gone, "語");
    book.chapters[0].blocks.push(Block::Paragraph {
        runs: vec![Run::plain("語".repeat(500))],
    });
    assert!(pdf(&book, Paper::A4, &[])
        .unwrap_err()
        .0
        .contains("no font"));
}
