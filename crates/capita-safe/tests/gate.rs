// SPDX-License-Identifier: AGPL-3.0-only
//! The whole question: files that are what they say, and files that are not.
//! What stands here for something harmful does nothing at all.
#![allow(
    clippy::unwrap_used,
    clippy::arithmetic_side_effects,
    clippy::indexing_slicing
)]

mod samples;

use capita_hostile::{feed, rounds};
use capita_safe::forbidden::{hash, HashList, NoList};
use capita_safe::gate::{look, nameless, pass, What};
use capita_safe::zipped::{zip, Piece};
use lopdf::{dictionary, Dictionary, Document, Object, ObjectId, Stream};
use samples::{archive, docx, film, odt, packed, xlsx, Shape};

fn code(name: &str, bytes: &[u8]) -> &'static str {
    look(name, bytes).map_or_else(|no| no.code, |_| "good")
}

/// Smallest pictures, by hand: only their frame is real.
fn jpeg() -> Vec<u8> {
    let mut out = b"\xff\xd8\xff\xe0\0\x07JFIF\0".to_vec();
    out.extend(b"\xff\xda\0\x04\x01\x02dots\xff\0dots\xff\xd0dots\xff\xd9");
    out
}

fn png() -> Vec<u8> {
    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    for (name, inside) in [
        (b"IHDR", &[1u8; 13][..]),
        (b"IDAT", b"dots"),
        (b"IEND", b""),
    ] {
        out.extend(u32::try_from(inside.len()).unwrap().to_be_bytes());
        out.extend(name);
        out.extend(inside);
        out.extend([0; 4]);
    }
    out
}

fn gif() -> Vec<u8> {
    let mut out = b"GIF89a\x01\0\x01\0\x80\0\0".to_vec();
    out.extend([0; 6]);
    out.extend(b"\x21\xf9\x04\0\0\0\0\0");
    out.extend(b"\x2c\0\0\0\0\x01\0\x01\0\0\x02\x02\x4c\x01\0\x3b");
    out
}

fn riff(kind: &[u8; 4], piece: &[u8; 4]) -> Vec<u8> {
    let mut out = b"RIFF\x10\0\0\0".to_vec();
    out.extend(kind);
    out.extend(piece);
    out.extend(b"\x04\0\0\0dots");
    out
}

fn flac() -> Vec<u8> {
    [&b"fLaC\x80\0\0\x22"[..], &[0; 34], b"\xff\xf8dots"].concat()
}

/// 20 frames without a sound.
fn mp3() -> Vec<u8> {
    let mut one = b"\xff\xfb\x90\0".to_vec();
    one.resize(417, 0);
    one.repeat(20)
}

fn stl() -> Vec<u8> {
    let mut out = vec![b' '; 80];
    out.extend(2u32.to_le_bytes());
    out.resize(184, 0);
    out
}

const PAGE: &str = "<?xml version=\"1.0\"?><!DOCTYPE html><html xmlns=\"http://www.w3.org/1999/xhtml\"><head><title>a</title><link href=\"a.css\" rel=\"stylesheet\"/></head><body><p>Good&nbsp;day <a href=\"https://example.org/x\">x</a></p>BODY</body></html>";

fn epub_with(body: &str, more: &[(&str, &str)]) -> Vec<u8> {
    let page = PAGE.replace("BODY", body);
    let mut pieces = vec![
        ("mimetype", "application/epub+zip"),
        ("META-INF/container.xml", "<container xmlns=\"urn:oasis:names:tc:opendocument:xmlns:container\"><rootfiles><rootfile full-path=\"a.opf\"/></rootfiles></container>"),
        ("a.opf", "<package xmlns=\"http://www.idpf.org/2007/opf\"><manifest><item id=\"a\" href=\"a.xhtml\" media-type=\"application/xhtml+xml\"/></manifest></package>"),
        ("a.xhtml", &page),
        ("a.css", "p { margin: 0 } q::before { content: '\\201c' } @font-face { src: url(a.ttf) }"),
    ];
    pieces.extend(more);
    archive(&pieces)
}

fn pdf_with(page_has: Dictionary, root_has: Dictionary) -> Vec<u8> {
    let mut doc = Document::with_version("1.7");
    doc.reference_table.cross_reference_type = lopdf::xref::XrefType::CrossReferenceTable;
    let pages = doc.new_object_id();
    let draw = doc.add_object(Stream::new(dictionary! {}, b"0 0 10 10 re S".to_vec()));
    let mut page = dictionary! { "Type" => "Page", "Parent" => pages, "Contents" => draw };
    page.extend(&page_has);
    let page = doc.add_object(page);
    let kids = dictionary! {
        "Type" => "Pages", "Count" => 1, "Kids" => vec![page.into()],
        "MediaBox" => vec![0.into(), 0.into(), 100.into(), 100.into()],
    };
    doc.set_object(pages, kids);
    let mut root = dictionary! { "Type" => "Catalog", "Pages" => pages };
    root.extend(&root_has);
    let root = doc.add_object(root);
    doc.trailer.set("Root", root);
    let mut out = Vec::new();
    doc.save_to(&mut out).unwrap();
    out
}

fn link(act: Dictionary) -> Dictionary {
    let link = dictionary! {
        "Type" => "Annot", "Subtype" => "Link", "Rect" => vec![0.into(), 0.into(), 9.into(), 9.into()], "A" => act,
    };
    dictionary! { "Annots" => vec![Object::Dictionary(link)] }
}

const SCORE: &str = "<score-partwise version=\"4.0\"><part-list><score-part id=\"P1\"><part-name>Flute</part-name></score-part></part-list><part id=\"P1\"><measure number=\"1\"><note><rest/></note></measure></part></score-partwise>";
const DRAWING: &str = "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"10\" height=\"10\"><rect width=\"5\" height=\"5\"/></svg>";

/// The way the maker of drawings writes it.
fn drawing(text: &str) -> Vec<u8> {
    capita_safe::svg::clean(text.as_bytes(), &mut |p| Ok(p.to_vec()))
        .unwrap()
        .bytes
}

fn score_of(text: &str) -> Vec<u8> {
    capita_safe::music::clean(text.as_bytes()).unwrap().bytes
}

fn made(film: &[u8]) -> Vec<u8> {
    capita_safe::film::Film::read(film)
        .unwrap()
        .write()
        .unwrap()
}

/// Bytes put in the place of others, and the list of pieces made right.
fn renamed(pdf: &[u8], names: &[(&str, &str)]) -> Vec<u8> {
    // one sign for each byte, so that nothing is lost
    let mut text: String = pdf.iter().map(|b| char::from(*b)).collect();
    for (from, to) in names {
        text = text.replace(from, to);
    }
    let table = text.rfind("\nxref").unwrap() + 1;
    // places are counted in bytes of the file, not of these letters
    let place = |at: usize| text[..at].chars().count();
    let old: Vec<String> = text[table..].lines().map(Into::into).collect();
    let mut out = text[..table].to_owned();
    let mut number = 0usize;
    for line in &old {
        if line.trim_end().ends_with(" n") {
            number += 1;
            let at = place(text.find(&format!("\n{number} 0 obj")).unwrap() + 1);
            out.push_str(&format!("{at:010} 00000 n \n"));
        } else if line.parse::<usize>().is_ok() {
            out.push_str(&format!("{}\n", place(table)));
        } else {
            out.push_str(line);
            out.push('\n');
        }
    }
    out.chars()
        .map(|c| u8::try_from(u32::from(c)).unwrap())
        .collect()
}

fn model(target: &str, more: &[(&str, &str)]) -> Vec<u8> {
    let list = format!(
        "<Relationships><Relationship Target=\"{target}\" Type=\"3dmodel\"/></Relationships>"
    );
    let mut pieces = vec![
        ("_rels/.rels", list.as_str()),
        ("3D/a.model", "<model><resources/></model>"),
    ];
    pieces.extend(more);
    archive(&pieces)
}

fn all() -> Vec<(&'static str, Vec<u8>, What)> {
    use capita_safe::office::Kind;
    let written = score_of(SCORE);
    let score = archive(&[
        (
            "META-INF/container.xml",
            "<container><rootfiles><rootfile full-path=\"a.musicxml\"/></rootfiles></container>",
        ),
        ("a.musicxml", std::str::from_utf8(&written).unwrap()),
    ]);
    let voice = Shape {
        video: false,
        ..Shape::default()
    };
    vec![
        ("a.jpg", jpeg(), What::Jpeg),
        ("A.JPEG", jpeg(), What::Jpeg),
        ("a.png", png(), What::Png),
        ("a.gif", gif(), What::Gif),
        ("a.webp", riff(b"WEBP", b"VP8 "), What::Webp),
        ("a.wav", riff(b"WAVE", b"data"), What::Wav),
        ("a.flac", flac(), What::Flac),
        ("a.mp3", mp3(), What::Mp3),
        ("a.mp4", made(&film(&Shape::default())), What::Mp4),
        ("a.m4a", made(&film(&voice)), What::M4a),
        ("a.stl", stl(), What::Stl),
        (
            "a.stl",
            b"solid a\nfacet normal 0 0 1\nouter loop\nvertex 0 0 0\nendloop\nendfacet\nendsolid a"
                .to_vec(),
            What::Stl,
        ),
        ("a.3mf", model("/3D/a.model", &[]), What::ThreeMf),
        ("a.svg", drawing(DRAWING), What::Svg),
        ("a.musicxml", score_of(SCORE), What::MusicXml),
        ("a.mxl", score, What::Mxl),
        ("a.csv", b"a,b\n1,-2\n".to_vec(), What::Csv),
        (
            "a.vtt",
            b"WEBVTT\n\n00:01.000 --> 00:02.000\nHi\n".to_vec(),
            What::Subtitles,
        ),
        ("a.txt", "Grüße\n".into(), What::Text),
        ("a.pdf", pdf_with(dictionary! {}, dictionary! {}), What::Pdf),
        ("a.epub", epub_with("", &[]), What::Epub),
        ("a.docx", packed(&docx("", "")), What::Office(Kind::Docx)),
        (
            "a.xlsx",
            packed(&xlsx("<f>1+1</f>")),
            What::Office(Kind::Xlsx),
        ),
        ("a.odt", packed(&odt("")), What::Office(Kind::Odt)),
    ]
}

#[test]
fn good_files_pass_under_their_own_name_only() {
    for (name, bytes, what) in all() {
        let seen = look(name, &bytes)
            .map_err(|no| format!("{name}: {no:?}"))
            .unwrap();
        assert_eq!(seen.what, what, "{name}");
        assert_eq!(seen.hashes[0], hash(&bytes));
        let alone = nameless(&bytes).unwrap().what;
        assert!(
            alone == what || (what == What::Csv && alone == What::Text),
            "{name}"
        );
        for (other, _, kind) in all() {
            // letters are letters: any of them may be called text or a table
            let letters =
                std::str::from_utf8(&bytes).is_ok() && matches!(kind, What::Csv | What::Text);
            if kind != what && !letters {
                assert_ne!(code(other, &bytes), "good", "{name} as {other}");
            }
        }
        assert_ne!(code("a", &bytes), "good", "{name} without an ending");
        assert_ne!(code("a.exe", &bytes), "good");
    }
    let seen = look("a.epub", &epub_with("", &[])).unwrap();
    assert!(seen.hosts.contains("example.org"));
}

/// One file, two programs, two meanings.
#[test]
fn files_with_two_faces() {
    let stranger = archive(&[("a.html", "x")]);
    for (name, good, _) in all() {
        // an archive behind it: a browser opens the one, a packer the other
        let behind = [good.as_slice(), &stranger].concat();
        assert_ne!(code(name, &behind), "good", "{name} with an archive behind");
    }
    for name in ["a.jpg", "a.png", "a.gif", "a.wav"] {
        let good = all().into_iter().find(|a| a.0 == name).unwrap().1;
        let more = [good.as_slice(), b"<html>something</html>"].concat();
        assert_eq!(code(name, &more), "stowaway", "{name}");
    }
    // a PDF in the comment of a picture
    let mut both = jpeg();
    both.splice(2..2, *b"\xff\xfe\0\x0a%PDF-1.7");
    assert_eq!(code("a.jpg", &both), "two-faced");
    // something in front of, between and behind the pieces of an archive
    let good = epub_with("", &[]);
    let front = [b"PK\x03\x04something", good.as_slice()].concat();
    assert_ne!(code("a.epub", &front), "good");
    let first = good
        .windows(4)
        .skip(1)
        .position(|w| w == b"PK\x03\x04")
        .unwrap()
        + 1;
    let mut between = good.clone();
    between.splice(first..first, *b"something");
    assert_ne!(code("a.epub", &between), "good");
    // a piece that has one name in the list and another at its place
    let mut names = good.clone();
    let at = names.windows(5).position(|w| w == b"a.css").unwrap();
    names[at + 4] = b'x';
    assert_ne!(code("a.epub", &names), "good");
    // a note behind the list
    let mut note = good;
    let end = note.len();
    note[end - 2] = 4;
    note.extend(b"note");
    assert_eq!(code("a.epub", &note), "two-faced");
}

#[test]
fn e_books_that_act() {
    for (body, name) in [
        ("<script>x()</script>", "script"),
        ("<h:script xmlns:h=\"http://www.w3.org/1999/xhtml\"/>", "script"),
        ("<p onclick=\"x()\">a</p>", "script"),
        ("<iframe src=\"a.xhtml\"/>", "script"),
        ("<form action=\"https://x.example\"/>", "script"),
        ("<svg xmlns=\"http://www.w3.org/2000/svg\"><animate attributeName=\"xlink:href\"/></svg>", "script"),
        ("<a href=\"javascript:x()\">a</a>", "odd-link"),
        ("<a href=\"java&Tab;script:x()\">a</a>", "damaged"),
        ("<a href=\"&#106;avascript:x()\">a</a>", "odd-link"),
        ("<a href=\"file:///etc/passwd\">a</a>", "odd-link"),
        ("<img src=\"https://x.example/a.png\"/>", "outside"),
        ("<img src=\"//x.example/a.png\"/>", "outside"),
        ("<img srcset=\"a.png, https://x.example/a.png 2x\"/>", "outside"),
        ("<video poster=\"http://x.example/a.png\"/>", "outside"),
        ("<p style=\"background: url(https://x.example/a.png)\"/>", "outside"),
        ("<p style=\"background: u\\72l(https://x.example/a.png)\"/>", "outside"),
        ("<style>@import 'https://x.example/a.css';</style>", "outside"),
        ("<style>@im/* */port url(//x.example/a.css);</style>", "outside"),
        ("<style>@import/**/url(//x.example/a.css);</style>", "outside"),
        ("<style><![CDATA[p{background:url(http://x.example/a)}]]></style>", "script"),
        ("<meta http-equiv=\"refresh\" content=\"0;url=https://x.example\"/>", "script"),
        ("<link href=\"https://x.example/a.css\"/>", "outside"),
        ("<img src=\"a.png\"/>", "good"),
    ] {
        assert_eq!(code("a.epub", &epub_with(body, &[])), name, "{body}");
    }
    for (name, text, no) in [
        ("a.js", "x()", "unknown-part"),
        ("a.exe", "MZ", "unknown-part"),
        ("META-INF/encryption.xml", "<encryption/>", "locked"),
        (
            "b.css",
            "p { background: url( \"https://x.example/a.png\" ) }",
            "outside",
        ),
        (
            "b.svg",
            "<svg xmlns=\"http://www.w3.org/2000/svg\"><script/></svg>",
            "drawing",
        ),
        ("b.png", "MZ", "damaged"),
        ("b.ttf", "MZ", "unknown-part"),
        (
            "b.xhtml",
            "<!DOCTYPE a [<!ENTITY b \"c\">]><html/>",
            "types",
        ),
    ] {
        assert_eq!(
            code("a.epub", &epub_with("", &[(name, text)])),
            no,
            "{name}"
        );
    }
}

#[test]
fn pdfs_that_act() {
    let text = Object::string_literal;
    let script = dictionary! { "S" => "JavaScript", "JS" => text("x()") };
    let program = dictionary! { "S" => "Launch", "F" => text("calc") };
    let web = dictionary! { "S" => "URI", "URI" => text("https://example.org") };
    let none = Dictionary::new;
    let file = dictionary! { "Names" => dictionary! { "EmbeddedFiles" => dictionary! {} } };
    let film =
        dictionary! { "Annots" => vec![Object::Dictionary(dictionary! { "Subtype" => "Screen" })] };
    for (page, root, no) in [
        (link(web.clone()), none(), "good"),
        (
            link(dictionary! { "S" => "GoTo", "D" => text("a") }),
            none(),
            "good",
        ),
        (link(script.clone()), none(), "starts-programs"),
        (link(program.clone()), none(), "starts-programs"),
        (
            link(dictionary! { "S" => "SubmitForm", "F" => text("https://x.example") }),
            none(),
            "starts-programs",
        ),
        (
            link(dictionary! { "S" => "GoToR", "F" => text("a.pdf") }),
            none(),
            "outside",
        ),
        (
            link(dictionary! { "S" => "URI", "URI" => text("file:///etc/passwd") }),
            none(),
            "odd-link",
        ),
        (
            link(
                dictionary! { "S" => "URI", "URI" => text("https://a.example"), "Next" => program.clone() },
            ),
            none(),
            "starts-programs",
        ),
        (
            none(),
            dictionary! { "OpenAction" => script.clone() },
            "starts-programs",
        ),
        (none(), dictionary! { "OpenAction" => web }, "outside"),
        (
            none(),
            dictionary! { "Names" => dictionary! { "JavaScript" => script } },
            "starts-programs",
        ),
        (
            dictionary! { "AA" => dictionary! { "O" => program } },
            none(),
            "starts-programs",
        ),
        (none(), file, "starts-programs"),
        (film, none(), "starts-programs"),
        (
            none(),
            dictionary! { "AcroForm" => dictionary! { "XFA" => text("x") } },
            "starts-programs",
        ),
    ] {
        let bytes = pdf_with(page.clone(), root.clone());
        assert_eq!(code("a.pdf", &bytes), no, "{page:?} {root:?}");
        // the same with names written as numbers
        let hidden = renamed(
            &bytes,
            &[
                ("/JavaScript", "/J#61vaScript"),
                ("/JS", "/#4aS"),
                ("/Launch", "/L#61unch"),
            ],
        );
        assert_eq!(code("a.pdf", &hidden), "two-faced");
        let plain = capita_safe::pdf::written(&hidden).unwrap();
        assert_eq!(code("a.pdf", &plain), no, "hidden: {page:?} {root:?}");
    }
}

#[test]
fn forbidden_files_are_found_inside_others() {
    // a harmless picture that is on the list for this test
    let picture = png();
    let list = HashList::read(
        &hash(&picture)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<String>(),
    )
    .unwrap();
    assert_eq!(
        pass("a.png", &picture, &list).unwrap_err().code,
        "forbidden"
    );
    // whatever it is called, and whatever else is wrong
    assert_eq!(
        pass("a.exe", &picture, &list).unwrap_err().code,
        "forbidden"
    );
    assert!(pass("a.png", &picture, &NoList).is_ok());
    let mut pieces: Vec<Piece> =
        capita_safe::zipped::unzip(&epub_with("", &[]), &capita_safe::zipped::USUAL).unwrap();
    pieces.push(Piece {
        name: "b.png".into(),
        bytes: picture,
    });
    let book = zip(&pieces).unwrap();
    assert!(pass("a.epub", &book, &NoList).is_ok());
    assert_eq!(pass("a.epub", &book, &list).unwrap_err().code, "forbidden");
}

#[test]
fn no_file_breaks_the_gate() {
    let good = all();
    let bytes: Vec<Vec<u8>> = good.iter().map(|g| g.1.clone()).collect();
    let mut turn = 0usize;
    feed("gate", &bytes, rounds(12_000), |bytes| {
        turn += 1;
        let _ = nameless(bytes);
        let _ = look(good[turn % good.len()].0, bytes);
        if let Some((name, _, _)) = good
            .iter()
            .find(|g| bytes.starts_with(&g.1[..g.1.len().min(12)]))
        {
            let _ = look(name, bytes);
        }
    });
}

/// Two readings of one file, as a review of the makers found them.
#[test]
fn e_books_that_say_one_thing_and_do_another() {
    for (body, name) in [
        ("<style>@import url(http://x);<b/></style>", "script"),
        (
            "<style>a{content:'/*';background:url(http://x);b:'*/'}</style>",
            "outside",
        ),
        ("<style>@import/* */'http://x';</style>", "outside"),
        (
            "<style>a{b:image-set('a.png' 1x)}c{b:image-set('http:x' 1x)}</style>",
            "outside",
        ),
        (
            "<style>a{b:image-set('a.png' type('image/png'))}</style>",
            "outside",
        ),
        (
            "<style>/* from http://x.example */ @namespace e 'http://y'; p{color:red}</style>",
            "good",
        ),
        ("<p xml:base=\"http://x/\"/>", "outside"),
        ("<rect fill=\"URL(http://x)\"/>", "outside"),
    ] {
        assert_eq!(code("a.epub", &epub_with(body, &[])), name, "{body}");
    }
    let item = |href: &str, kind: &str| {
        format!(
            "<package><manifest><item href=\"{href}\" media-type=\"{kind}\"/></manifest></package>"
        )
    };
    for (href, kind, name) in [
        ("a.txt", "application/xhtml+xml", "unknown-part"),
        ("a%2Ehtml", "application/xhtml+xml", "unknown-part"),
        ("a.xhtml#b", "application/xhtml+xml", "good"),
        ("a.html", "application/xhtml+xml", "unknown-part"),
        ("a.svg", "image/svg+xml", "good"),
        ("a.txt", "text/css", "unknown-part"),
        ("a.js", "text/javascript", "script"),
        ("a.png", "image/png", "good"),
    ] {
        let list = item(href, kind);
        let book = epub_with("", &[("b.opf", &list)]);
        assert_eq!(code("a.epub", &book), name, "{list}");
    }
}

#[test]
fn names_in_a_pdf_are_free_and_drawings_end() {
    let empty = || Stream::new(dictionary! {}, b"0 0 1 1 re f".to_vec());
    let font = |letters: Object| {
        dictionary! { "Resources" => dictionary! { "Font" => dictionary! {
            "JS" => dictionary! { "Type" => "Font", "Subtype" => "Type3", "CharProcs" => letters },
        } } }
    };
    let make = |page: &dyn Fn(&mut Document) -> Dictionary| {
        let mut doc = Document::load_mem(&pdf_with(dictionary! {}, dictionary! {})).unwrap();
        let more = page(&mut doc);
        let id = doc.page_iter().next().unwrap();
        let old = doc.get_object_mut(id).unwrap().as_dict_mut().unwrap();
        for (key, value) in more {
            old.set(key, value);
        }
        let mut out = Vec::new();
        doc.save_to(&mut out).unwrap();
        out
    };
    let near = make(&|doc| {
        let letter = doc.add_object(empty());
        font(dictionary! { "AA" => letter }.into())
    });
    assert_eq!(code("a.pdf", &near), "good");
    let far = make(&|doc| {
        let letter = doc.add_object(empty());
        let letters = doc.add_object(dictionary! { "AA" => letter });
        font(letters.into())
    });
    assert_eq!(code("a.pdf", &far), "good");
    // a list of names that is used as a page's acts as well
    let both = make(&|doc| {
        let act = doc
            .add_object(dictionary! { "S" => "JavaScript", "JS" => Object::string_literal("x") });
        let list = doc.add_object(dictionary! { "AA" => act });
        let mut page = font(list.into());
        page.set("PieceInfo", list);
        page
    });
    assert_eq!(code("a.pdf", &both), "starts-programs");
    let circle = make(&|doc| {
        let id = doc.new_object_id();
        let names = dictionary! { "XObject" => dictionary! { "F" => id } };
        let form = dictionary! { "Subtype" => "Form", "Resources" => names.clone() };
        doc.set_object(id, Stream::new(form, b"/F Do".to_vec()));
        dictionary! { "Resources" => names }
    });
    assert_eq!(code("a.pdf", &circle), "bomb");
}

/// What a second look at the whole found: two programs, two readings.
#[test]
fn drawings_and_scores_are_what_is_written_here() {
    let svg = |inside: &str| {
        format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"10\" height=\"10\">{inside}</svg>"
        )
    };
    for bad in [
        svg("<h:script xmlns:h=\"http://www.w3.org/1999/xhtml\">x()</h:script>"),
        svg("<metadata><script>x()</script></metadata>"),
        svg("<g xmlns:s=\"http://www.w3.org/2000/svg\"><s:script/></g>"),
        format!("<?xml-stylesheet href=\"http://x\"?>{}", svg("")),
        format!("<!--><script>x()</script>-->{}", svg("")),
        format!(
            "<!-- <!DOCTYPE --> <!DOCTYPE a [<!ENTITY b \"c\">]>{}",
            svg("")
        ),
    ] {
        assert_ne!(code("a.svg", bad.as_bytes()), "good", "{bad}");
        // what our own maker writes from it is harmless and passes
        if let Ok(clean) = capita_safe::svg::clean(bad.as_bytes(), &mut |p| Ok(p.to_vec())) {
            assert_eq!(code("a.svg", &clean.bytes), "good", "{bad}");
            assert!(!String::from_utf8_lossy(&clean.bytes).contains("script"));
        }
    }
    let page = "<img xmlns=\"http://www.w3.org/1999/xhtml\" src=\"x\" onerror=\"x()\"/>";
    let score = SCORE.replace("<note>", &format!("{page}<note>"));
    assert_eq!(code("a.musicxml", score.as_bytes()), "music");
}

#[test]
fn addresses_and_styles_with_two_readings() {
    for body in [
        "<img src=\"http&colon;&sol;&sol;x.example/a\"/>",
        "<img src=\" //x.example/a\"/>",
        "<img src=\"/&#9;/x.example/a\"/>",
        "<img src=\"/&#10;/x.example/a\"/>",
        "<img src=\"\\\\x.example/a\"/>",
        "<a href=\"https://good.example\\@bad.example/\">a</a>",
        "<a href=\"https://good.example@bad.example/\">a</a>",
        "<a href=\"https:///bad.example/\">a</a>",
        "<style>@import \"http://x\" supports(background: url(a))</style>",
        "<style>a{b:'@import/* */'} @import 'http://x';</style>",
        "<style>a{b:image-set(\"a;b\" 9x, \"http://x\")}</style>",
        "<style>a{b:url('a\"b' );c:url(\"http://x\")}</style>",
        "<style>a{b:URL(//x)}</style>",
        "<style>a{b:\\55 rl(//x)}</style>",
        "<!-- a --><p>b</p>",
        "<p><![CDATA[<script>]]></p>",
    ] {
        assert_ne!(code("a.epub", &epub_with(body, &[])), "good", "{body}");
    }
    let wide: Vec<u8> = "\u{feff}@import 'http://x';"
        .encode_utf16()
        .flat_map(u16::to_le_bytes)
        .collect();
    let mut pieces =
        capita_safe::zipped::unzip(&epub_with("", &[]), &capita_safe::zipped::USUAL).unwrap();
    pieces.push(Piece {
        name: "b.css".into(),
        bytes: wide,
    });
    assert_ne!(code("a.epub", &zip(&pieces).unwrap()), "good");
    // a name of a letter costs nothing, however many there are
    let many = "&amp;".repeat(400_000);
    let begun = std::time::Instant::now();
    assert_eq!(code("a.epub", &epub_with(&many, &[])), "good");
    assert!(begun.elapsed().as_secs() < 10);
}

#[test]
fn a_pdf_has_one_meaning() {
    let good = pdf_with(dictionary! {}, dictionary! {});
    assert_eq!(code("a.pdf", &good), "good");
    let twice = [good.as_slice(), b"\n", &good].concat();
    assert_ne!(code("a.pdf", &twice), "good");
    // a piece this program cannot read
    let broken = renamed(
        &good,
        &[("/Subtype", "/Sub"), ("<</Length 14>>", "<</Length 14>")],
    );
    assert_ne!(code("a.pdf", &broken), "good");
    assert_ne!(
        code(
            "a.pdf",
            &renamed(&good, &[("/Type/Catalog", "/Type/O#62jStm/X/Catalog")])
        ),
        "good"
    );
    let text = Object::string_literal;
    let program = || dictionary! { "S" => "Launch", "F" => text("calc") };
    let web = |next: Object| dictionary! { "S" => "URI", "URI" => text("https://a.example"), "Next" => next };
    for next in [
        Object::Array(vec![program().into()]),
        Object::Array(vec![web(program().into()).into()]),
    ] {
        assert_eq!(
            code("a.pdf", &pdf_with(link(web(next)), dictionary! {})),
            "starts-programs"
        );
    }
    // an order nobody seems to use
    assert_eq!(
        code(
            "a.pdf",
            &pdf_with(
                dictionary! { "Xy" => vec![Object::from(program())] },
                dictionary! {}
            )
        ),
        "starts-programs"
    );
}

#[test]
fn cells_and_titles() {
    for (text, no) in [
        ("sep=x\nax=1+1\n", "calculates"),
        ("\u{feff}SEP=;\na;b\n", "calculates"),
        ("a;b\n\"c, =1+1\";d\n", "calculates"),
        ("+ (plus);- (minus)\n-e (m.);-5\n", "good"),
        ("a;+HYPERLINK (1)\n", "calculates"),
    ] {
        assert_eq!(code("a.csv", text.as_bytes()), no, "{text}");
    }
    let tagged = |frame: &[u8]| {
        let mut out = b"ID3\x03\0\0\0\0\0".to_vec();
        out.push(u8::try_from(frame.len()).unwrap());
        [out, frame.to_vec(), mp3()].concat()
    };
    assert_eq!(code("a.mp3", &tagged(b"TIT2\0\0\0\x02\0\0\0a")), "good");
    assert_eq!(
        code("a.mp3", &tagged(b"APIC\0\0\0\x02\0\0\0a")),
        "two-faced"
    );
    let cover = [
        &b"fLaC\x06\0\0\x02ab\x80\0\0\x22"[..],
        &[0; 34],
        b"\xff\xf8dots",
    ]
    .concat();
    assert_eq!(code("a.flac", &cover), "two-faced");
    // a film as another program wrote it holds more than the film
    assert_eq!(code("a.mp4", &film(&Shape::default())), "film");
}

/// Forbidden pieces, whatever they are called and wherever they lie.
#[test]
fn forbidden_pieces_deep_inside() {
    let photo = jpeg();
    let hex: String = hash(&photo).iter().map(|b| format!("{b:02x}")).collect();
    let list = HashList::read(&hex).unwrap();
    let pdf = {
        let mut doc = Document::load_mem(&pdf_with(dictionary! {}, dictionary! {})).unwrap();
        let photo = Stream::new(
            dictionary! { "Subtype" => "Image", "Filter" => "DCTDecode" },
            photo.clone(),
        );
        doc.add_object(photo);
        let mut out = Vec::new();
        doc.save_to(&mut out).unwrap();
        out
    };
    let mut pieces =
        capita_safe::zipped::unzip(&packed(&docx("", "")), &capita_safe::zipped::USUAL).unwrap();
    pieces.push(Piece {
        name: "word/media/a.jpe".into(),
        bytes: photo,
    });
    let letter = zip(&pieces).unwrap();
    for (name, bytes) in [("a.pdf", pdf), ("a.docx", letter)] {
        assert_eq!(code(name, &bytes), "good", "{name}");
        assert_eq!(
            pass(name, &bytes, &list).unwrap_err().code,
            "forbidden",
            "{name}"
        );
    }
}

/// What a third review found: programs that read another way than the check.
#[test]
fn no_second_way_to_read_a_pdf() {
    let good = pdf_with(dictionary! {}, dictionary! {});
    let text = |from: &str, to: &str| {
        let all: String = good.iter().map(|b| char::from(*b)).collect();
        assert!(all.contains(from), "{from}");
        all.replacen(from, to, 1).into_bytes()
    };
    // an older list this program passes over, and a list counted wrong
    for bytes in [
        text("trailer\n<<", "trailer\n<</Prev 9.0"),
        text("trailer\n<<", "trailer\n<</Prev 9 0 R"),
        text("\nxref\n0 ", "\nxref\n1 "),
        text("%PDF-1.7\n", "%PDF-1.7\n%a remark\n"),
    ] {
        assert_ne!(code("a.pdf", &bytes), "good");
    }
    let older = pdf_with(
        dictionary! { "PieceInfo" => Object::Reference((1, 3)) },
        dictionary! {},
    );
    assert_eq!(code("a.pdf", &older), "two-faced");
}

/// Drawings that are few but long, or shown by a road that is easy to miss.
#[test]
fn what_repeats_is_counted_with_its_length() {
    let made = |orders: &str, form: &str, more: &dyn Fn(ObjectId) -> Dictionary| {
        let mut doc = Document::load_mem(&pdf_with(dictionary! {}, dictionary! {})).unwrap();
        let name = dictionary! { "Subtype" => "Form", "XStep" => 1, "YStep" => 1 };
        let form = doc.add_object(Stream::new(name, form.as_bytes().to_vec()));
        let orders = doc.add_object(Stream::new(dictionary! {}, orders.as_bytes().to_vec()));
        let page = doc.page_iter().next().unwrap();
        let page = doc.get_object_mut(page).unwrap().as_dict_mut().unwrap();
        page.set("Contents", orders);
        // the page has none of its own: it takes them from the list of pages
        let pages = page.get(b"Parent").unwrap().as_reference().unwrap();
        let pages = doc.get_object_mut(pages).unwrap().as_dict_mut().unwrap();
        pages.set("Resources", more(form));
        let mut out = Vec::new();
        doc.save_to(&mut out).unwrap();
        code("a.pdf", &out)
    };
    let shape = |f| dictionary! { "XObject" => dictionary! { "F" => f } };
    let pattern = |f| dictionary! { "Pattern" => dictionary! { "F" => f } };
    let letter = |f| {
        dictionary! { "Font" => dictionary! { "F" => dictionary! {
            "Subtype" => "Type3", "CharProcs" => dictionary! { "a" => f },
        } } }
    };
    let long = "0 0 1 1 re f ".repeat(30_000);
    assert_eq!(made(&"/F Do ".repeat(300), "0 0 1 1 re f", &shape), "good");
    assert_eq!(made(&"/F Do ".repeat(3_000), &long, &shape), "bomb");
    let words = format!("/F 1 Tf ({}) Tj", "a".repeat(3_000));
    assert_eq!(made(&words, "0 0 1 1 re f", &letter), "good");
    assert_eq!(made(&words, &long, &letter), "bomb");
    assert_eq!(made("/F scn", &long, &pattern), "bomb");
}

#[test]
fn e_books_load_nothing_by_other_words() {
    for bad in [
        "<svg><rect mask=\"image-set('http://x' 1x)\"/></svg>",
        "<svg><rect mask=\"\\75rl(http://x)\"/></svg>",
        "<svg><rect fill=\"\\75 rl(http://x)\"/></svg>",
        "<svg><set attributeName=\"mask\" to=\"\\75rl(http://x)\"/></svg>",
        "<p style=\"background:url(data:image/png,\">x</p>",
        "<p><link rel=\"stylesheet\" charset=\"iso-2022-jp\" href=\"a.css\"/></p>",
        "<p><link rel=\"stylesheet\" href=\"a.txt\"/></p>",
        "<p><?xml version=\"1.0\"?></p>",
    ] {
        assert_ne!(code("a.epub", &epub_with(bad, &[])), "good", "{bad}");
    }
    let sheet = "@im\u{1b}(Bport \"http://x\";";
    assert_ne!(code("a.epub", &epub_with("", &[("b.css", sheet)])), "good");
    let odd = PAGE.replace(
        "?><!DOCTYPE",
        " standalone=\"><script>x()</script>\"?><!DOCTYPE",
    );
    let odd = odd.replace("BODY", "");
    assert_ne!(code("a.epub", &epub_with("", &[("b.xhtml", &odd)])), "good");
    // a shape inside a page that shows itself more often than anybody can draw
    let mut grown = "<svg><g id=\"a0\"><rect/></g>".to_owned();
    for n in 1..30 {
        let before = format!("<use href=\"#a{}\"/>", n - 1);
        grown.push_str(&format!("<g id=\"a{n}\">{before}{before}</g>"));
    }
    assert_eq!(code("a.epub", &epub_with(&(grown + "</svg>"), &[])), "bomb");
    // long and never closed: refused at once
    let open = "p{background:url(data:image/}".repeat(100_000);
    let begun = std::time::Instant::now();
    assert_ne!(code("a.epub", &epub_with("", &[("b.css", &open)])), "good");
    assert!(begun.elapsed().as_secs() < 5);
}

#[test]
fn a_piece_says_what_the_list_says() {
    let good = epub_with("", &[]);
    assert_eq!(code("a.epub", &good), "good");
    let first = good.windows(4).position(|w| w == b"PK\x03\x04").unwrap();
    // locked, how it is packed, its sum, its sizes
    for at in [6, 7, 8, 14, 18, 22] {
        let mut other = good.clone();
        other[first + at] ^= 1;
        assert_eq!(code("a.epub", &other), "two-faced", "{at}");
    }
    let mut picture = png();
    picture.extend(b"PK\x05\x06\0\0\0\0\x01\0\x01\0\x30\0\0\0\x09\0\0\0\0\0");
    assert_ne!(code("a.png", &picture), "good");
}

#[test]
fn cells_that_calculate_and_cells_that_do_not() {
    for bad in [
        "a;+cmd|' /C x'!A0,b\n",
        "a;-cmd|' /C x'!A0,b\n",
        "a;@SUM(A1),b\n",
        "a,+HYPERLINK (\"x\")\n",
        "a|=1+1,b\n",
        "ID;P,b\n",
    ] {
        assert_ne!(code("a.csv", bad.as_bytes()), "good", "{bad}");
    }
    for good in [
        "a := 5,b\n",
        "a |= b,c\n",
        "-ung (f.),b\n",
        "+49 (0)30 1234,b\n",
        "ID;Name\n1;2\n",
    ] {
        assert_eq!(code("a.csv", good.as_bytes()), "good", "{good}");
    }
}
