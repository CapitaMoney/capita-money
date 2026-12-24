// SPDX-License-Identifier: AGPL-3.0-only
//! Files a seller could have, all written for these tests.
#![allow(dead_code, clippy::unwrap_used, clippy::arithmetic_side_effects)]

use image::{DynamicImage, ImageFormat, Rgb, RgbImage};
use std::io::{Cursor, Write};
use zip::write::SimpleFileOptions;
use zip::ZipWriter;

/// Names and contents of the sample course.
pub fn course() -> Vec<(String, Vec<u8>)> {
    let own = |n: &str, b: &[u8]| (n.to_owned(), b.to_vec());
    vec![
        own("baking/introduction.md", MARKDOWN.as_bytes()),
        own("baking/lesson 2.html", HTML.as_bytes()),
        own("baking/lesson 10.txt", TEXT.as_bytes()),
        own("baking/pictures/oven.jpg", &photo(640, 400)),
        ("knots/introduction.docx".into(), docx(false)),
        ("knots/lesson 1.odt".into(), odt(false)),
        own("knots/lesson 2.png", &drawing()),
        own("notes.css", b"body { color: red }"),
    ]
}

pub const LIST: &str = r#"
author = "Rosa Example"
language = "en"
date = "2026-12-24"
imprint = "First edition. All texts written for a test."

[[book]]
title = "First steps"
subtitle = "The introductions"
cover = "baking/pictures/oven.jpg"
chapters = ["*/introduction.*"]

[[book]]
title = "All lessons"
chapters = ["baking/lesson*", { file = "knots/lesson 1.odt", title = "The first knot" }, "knots/*"]
"#;

pub const MARKDOWN: &str = "---\nauthor: nobody\n---\n# Bread for beginners\n\n\
Bread needs **four** things: flour, water, salt and *time*. The oven does the rest, and you may sit down.[^1]\n\n\
## What you need\n\n1. A bowl\n2. A towel\n   - clean\n   - dry\n3. An oven\n\n\
| Flour | Water |\n|---|---|\n| 500 g | 350 g |\n| 1000 g | 700 g |\n\n\
> Whoever hurries eats stones, said the baker of the village.\n\n\
![The oven of the village](pictures/oven.jpg)\n\n```\nflour + water = dough\n```\n\n\
Go on with [the second lesson](lesson%202.html) or read [more](https://example.org/bread?a=1&b=2).\n\n\
<script>alert('no')</script>\n\n[^1]: Time is the cheapest thing in the kitchen.\n";

pub const HTML: &str = "<!DOCTYPE html><html><head><title>Site of the baker</title>\
<style>p{color:red}</style><script src=\"https://example.org/evil.js\"></script></head>\
<body onload=\"steal()\"><nav><a href=\"/\">Home</a></nav><h2>Kneading</h2>\
<p>Push the dough away, fold it, turn it. Ten minutes are enough &amp; good for the arms.</p>\
<h4>When it sticks</h4><p>Add nothing. Wait. H<sub>2</sub>O needs a while<br>to reach the flour.</p>\
<p style=\"display:none\">secret words nobody should buy</p>\
<img src=\"https://example.org/count.gif\" alt=\"counter\"><img src=\"pictures/missing.jpg\">\
<table><tr><td><h3>Resting</h3><p>Under a towel, one hour.</p></td></tr></table>\
<a href=\"javascript:steal()\">Click</a> <iframe src=\"https://example.org\"></iframe>\
<ul><li>warm<ul><li>not hot</li></ul></li><li>dark</li></ul></body></html>";

pub const TEXT: &str = "The evening loaf\n\n\
The last loaf of the day is the best one, because nobody waits for it any more\n\
and because the oven has forgotten its anger. It may stay in a little longer,\n\
until the crust sings when it meets the cold air of the room.\n\n\
flour\nwater\nsalt\n\nGood night, said the baker, and turned the lamp down.\n";

/// A photo of nothing.
pub fn photo(w: u32, h: u32) -> Vec<u8> {
    let p = RgbImage::from_fn(w, h, |x, y| {
        let c = |n: u32| u8::try_from(n % 256).unwrap();
        Rgb([c(x / 3), c(y / 2), c((x + y) / 5)])
    });
    encoded(p, ImageFormat::Jpeg)
}

/// A drawing of nothing.
pub fn drawing() -> Vec<u8> {
    let p = RgbImage::from_fn(300, 200, |x, y| {
        if (x / 20 + y / 20) % 2 == 0 {
            Rgb([255, 255, 255])
        } else {
            Rgb([20, 60, 120])
        }
    });
    encoded(p, ImageFormat::Png)
}

fn encoded(p: RgbImage, format: ImageFormat) -> Vec<u8> {
    let mut out = Cursor::new(Vec::new());
    DynamicImage::ImageRgb8(p)
        .write_to(&mut out, format)
        .unwrap();
    out.into_inner()
}

pub fn archive(files: &[(&str, &[u8])]) -> Vec<u8> {
    let mut z = ZipWriter::new(Cursor::new(Vec::new()));
    for (name, bytes) in files {
        z.start_file(*name, SimpleFileOptions::default()).unwrap();
        z.write_all(bytes).unwrap();
    }
    z.finish().unwrap().into_inner()
}

/// A letter as Word writes it.
pub fn docx(macros: bool) -> Vec<u8> {
    let w = "xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\" xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\" xmlns:a=\"http://schemas.openxmlformats.org/drawingml/2006/main\" xmlns:wp=\"http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing\"";
    let p = |look: &str, runs: &str| format!("<w:p><w:pPr>{look}</w:pPr>{runs}</w:p>");
    let r = |look: &str, t: &str| {
        format!("<w:r><w:rPr>{look}</w:rPr><w:t xml:space=\"preserve\">{t}</w:t></w:r>")
    };
    let item = |level: u8, t: &str| {
        p(
            &format!("<w:numPr><w:ilvl w:val=\"{level}\"/><w:numId w:val=\"1\"/></w:numPr>"),
            &r("", t),
        )
    };
    let cell = |t: &str| format!("<w:tc>{}</w:tc>", p("", &r("", t)));
    let body = [
        p("<w:pStyle w:val=\"Heading1\"/>", &r("", "Rope and patience")),
        p("", &format!(
            "{}{}{}<w:r><w:footnoteReference w:id=\"2\"/></w:r><w:del><w:r><w:delText>deleted words</w:delText></w:r></w:del>",
            r("", "A knot is a promise "), r("<w:b/>", "that can be undone"), r("<w:b w:val=\"0\"/>", ", unlike most.")
        )),
        p("<w:pStyle w:val=\"Heading2\"/>", &r("", "Three ropes")),
        item(0, "hemp"), item(1, "long"), item(1, "short"), item(0, "silk"),
        format!("<w:tbl><w:tr>{}{}</w:tr><w:tr>{}{}</w:tr></w:tbl>", cell("Rope"), cell("Holds"), cell("hemp"), cell("a boat")),
        p("", "<w:hyperlink r:id=\"r9\"><w:r><w:t>the harbour</w:t></w:r></w:hyperlink><w:r><w:drawing><wp:docPr id=\"1\" descr=\"A blue pattern\"/><a:blip r:embed=\"r7\"/></w:drawing></w:r>"),
    ]
    .concat();
    let body = format!("<w:document {w}><w:body>{body}</w:body></w:document>");
    let style = |id: &str, name: &str| {
        format!(
            "<w:style w:type=\"paragraph\" w:styleId=\"{id}\"><w:name w:val=\"{name}\"/></w:style>"
        )
    };
    let styles = format!(
        "<w:styles {w}>{}{}</w:styles>",
        style("Heading1", "heading 1"),
        style("Heading2", "heading 2")
    );
    let numbers = format!("<w:numbering {w}><w:abstractNum w:abstractNumId=\"0\"><w:lvl w:ilvl=\"0\"><w:start w:val=\"1\"/><w:numFmt w:val=\"decimal\"/></w:lvl><w:lvl w:ilvl=\"1\"><w:numFmt w:val=\"bullet\"/></w:lvl></w:abstractNum><w:num w:numId=\"1\"><w:abstractNumId w:val=\"0\"/></w:num></w:numbering>");
    let notes = format!(
        "<w:footnotes {w}><w:footnote w:id=\"2\">{}</w:footnote></w:footnotes>",
        p("", &r("", "So the sailors say."))
    );
    let links = "<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\"><Relationship Id=\"r7\" Target=\"media/image1.png\"/><Relationship Id=\"r9\" Target=\"https://example.org/harbour\" TargetMode=\"External\"/></Relationships>";
    let picture = drawing();
    let mut files: Vec<(&str, &[u8])> = vec![
        ("[Content_Types].xml", b"<Types/>"),
        ("word/document.xml", body.as_bytes()),
        ("word/styles.xml", styles.as_bytes()),
        ("word/numbering.xml", numbers.as_bytes()),
        ("word/footnotes.xml", notes.as_bytes()),
        ("word/_rels/document.xml.rels", links.as_bytes()),
        ("word/media/image1.png", &picture),
    ];
    if macros {
        files.push(("word/vbaProject.bin", b"harm"));
    }
    archive(&files)
}

/// A letter as LibreOffice writes it.
pub fn odt(macros: bool) -> Vec<u8> {
    let content = "<office:document-content xmlns:office=\"urn:oasis:names:tc:opendocument:xmlns:office:1.0\" xmlns:text=\"urn:oasis:names:tc:opendocument:xmlns:text:1.0\" xmlns:style=\"urn:oasis:names:tc:opendocument:xmlns:style:1.0\" xmlns:fo=\"urn:oasis:names:tc:opendocument:xmlns:xsl-fo-compatible:1.0\" xmlns:table=\"urn:oasis:names:tc:opendocument:xmlns:table:1.0\" xmlns:draw=\"urn:oasis:names:tc:opendocument:xmlns:drawing:1.0\" xmlns:xlink=\"http://www.w3.org/1999/xlink\" xmlns:svg=\"urn:oasis:names:tc:opendocument:xmlns:svg-compatible:1.0\">\
<office:automatic-styles><style:style style:name=\"T1\" style:family=\"text\"><style:text-properties fo:font-weight=\"bold\"/></style:style>\
<text:list-style style:name=\"L1\"><text:list-level-style-number text:level=\"1\" style:num-format=\"1\"/></text:list-style></office:automatic-styles>\
<office:body><office:text><text:tracked-changes><text:p>old words</text:p></text:tracked-changes>\
<text:h text:outline-level=\"1\">The bowline</text:h>\
<text:p>The rabbit comes out of the hole, <text:span text:style-name=\"T1\">round the tree</text:span>, and back<text:s text:c=\"2\"/>again.<text:note><text:note-citation>1</text:note-citation><text:note-body><text:p>The tree is the rope.</text:p></text:note-body></text:note></text:p>\
<text:list text:style-name=\"L1\"><text:list-item><text:p>loop</text:p></text:list-item><text:list-item><text:p>pull</text:p></text:list-item></text:list>\
<table:table><table:table-row><table:table-cell><text:p>Load</text:p></table:table-cell><table:table-cell><text:p>Rope</text:p></table:table-cell></table:table-row><table:table-row><table:table-cell><text:p>boat</text:p></table:table-cell><table:table-cell><text:p>thick</text:p></table:table-cell></table:table-row></table:table>\
<text:p><draw:frame><draw:image xlink:href=\"Pictures/1.png\"/><svg:desc>Another pattern</svg:desc></draw:frame></text:p>\
</office:text></office:body></office:document-content>";
    let picture = drawing();
    let mut files: Vec<(&str, &[u8])> = vec![
        ("mimetype", b"application/vnd.oasis.opendocument.text"),
        ("content.xml", content.as_bytes()),
        ("styles.xml", b"<none/>"),
        ("Pictures/1.png", &picture),
        ("Basic/script-lc.xml", b"<none/>"),
    ];
    if macros {
        files.push(("Basic/Standard/Module1.xml", b"<harm/>"));
    }
    archive(&files)
}
