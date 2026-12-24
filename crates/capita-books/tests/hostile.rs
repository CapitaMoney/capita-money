// SPDX-License-Identifier: AGPL-3.0-only
//! Broken and hostile files end in an answer, never in a crash or a long
//! silence (ADR 0081).
#![allow(clippy::unwrap_used)]

mod samples;

use capita_books::list::List;
use capita_books::read::read;
use capita_hostile::{feed, rounds};
use samples::*;

fn each(kind: &str, good: &[Vec<u8>], usual: u32) {
    feed(kind, good, rounds(usual), |bytes| {
        let _ = read(&format!("a.{kind}"), bytes, false);
    });
}

#[test]
fn letters() {
    each(
        "html",
        &[HTML.as_bytes().to_vec(), MARKDOWN.as_bytes().to_vec()],
        1_500,
    );
    each(
        "md",
        &[MARKDOWN.as_bytes().to_vec(), HTML.as_bytes().to_vec()],
        1_500,
    );
    each("txt", &[TEXT.as_bytes().to_vec()], 500);
    feed("list", &[LIST.as_bytes().to_vec()], rounds(500), |bytes| {
        if let Ok(list) = List::read(&String::from_utf8_lossy(bytes)) {
            let _ = list.plan(&["a/introduction.md".into(), "b".into()]);
        }
    });
}

#[test]
fn archives() {
    each("docx", &[docx(false), odt(false)], 1_000);
    // the XML itself, past the archive's check sums
    let inside = |name: &str, file: &[u8]| {
        let mut zip = zip::ZipArchive::new(std::io::Cursor::new(file)).unwrap();
        let mut out = Vec::new();
        std::io::Read::read_to_end(&mut zip.by_name(name).unwrap(), &mut out).unwrap();
        out
    };
    let word = inside("word/document.xml", &docx(false));
    let writer = inside("content.xml", &odt(false));
    feed(
        "word",
        std::slice::from_ref(&word),
        rounds(1_000),
        |bytes| {
            let _ = read("a.docx", &archive(&[("word/document.xml", bytes)]), false);
        },
    );
    feed("writer", &[writer, word], rounds(1_000), |bytes| {
        let mime = b"application/vnd.oasis.opendocument.text".as_slice();
        let _ = read(
            "a.odt",
            &archive(&[("mimetype", mime), ("content.xml", bytes)]),
            false,
        );
    });
}

#[test]
fn pages_and_pictures() {
    let pdf = include_bytes!("samples/page.pdf").to_vec();
    each("pdf", &[pdf], 250);
    each("jpg", &[photo(60, 40), drawing()], 300);
}

/// Shapes a dice does not find: things inside things, without end.
#[test]
fn deep_and_wide() {
    let deep =
        |open: &str, close: &str, n: usize| [open.repeat(n), "x".into(), close.repeat(n)].concat();
    let page = |body: String| body.into_bytes();
    let shapes = [
        ("a.html", page(deep("<div>", "</div>", 20_000))),
        ("a.html", page(deep("<ul><li>", "</li></ul>", 8_000))),
        ("a.html", page(deep("<blockquote>", "</blockquote>", 5_000))),
        (
            "a.html",
            page(deep("<table><tr><td>", "</td></tr></table>", 3_000)),
        ),
        ("a.html", page("<b><i><a href=x>".repeat(4_000))),
        ("a.md", page(deep("> ", "", 30_000))),
        // closed by a wrong name, behind a comment that is none, beside a table
        ("a.html", page("<div></span>".repeat(60_000))),
        ("a.html", page(format!("<!-->{}", "<div>".repeat(60_000)))),
        ("a.html", page("<table><div>".repeat(20_000))),
        // open letters are opened again in each paragraph
        (
            "a.html",
            page(
                (0..900).map(|i| format!("<b id={i}>")).collect::<String>()
                    + &"<p>x".repeat(60_000),
            ),
        ),
        ("a.md", page("[".repeat(60_000))),
        ("a.md", page("[^1]: [^1]\n\n[^1]".repeat(3_000))),
        ("a.txt", page("a\n".repeat(30_000))),
    ];
    for (name, bytes) in shapes {
        feed("deep", &[bytes], 0, |bytes| {
            let part = read(name, bytes, false);
            // what comes out can be sent and set: nothing lies too deep in it
            if let Ok(part) = part {
                let json = serde_json::to_vec(&part).unwrap();
                let back: capita_books::model::Part = serde_json::from_slice(&json).unwrap();
                assert_eq!(back.blocks, part.blocks);
            }
        });
    }
    for tag in ["w:p", "w:tbl", "w:r"] {
        let xml = deep(&format!("<{tag}>"), &format!("</{tag}>"), 5_000);
        let xml = format!("<w:document xmlns:w=\"w\"><w:body>{xml}</w:body></w:document>");
        feed("deep", &[xml.into_bytes()], 0, |bytes| {
            let _ = read("a.docx", &archive(&[("word/document.xml", bytes)]), false);
        });
    }
}

/// A small file that unpacks to a large one is refused, not unpacked.
#[test]
fn bombs() {
    let zeros = vec![b' '; 140 * 1024 * 1024];
    let bomb = archive(&[("word/document.xml", &zeros)]);
    assert!(bomb.len() < 1024 * 1024);
    assert!(read("a.docx", &bomb, false)
        .unwrap_err()
        .contains("too large"));
}
