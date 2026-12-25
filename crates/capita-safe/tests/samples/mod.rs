// SPDX-License-Identifier: AGPL-3.0-only
//! Files made here, byte by byte: nothing in them comes from anybody.
#![allow(dead_code, clippy::unwrap_used, clippy::arithmetic_side_effects)]

use capita_safe::boxes::boxed;
use capita_safe::zipped::{zip, Piece};

pub fn archive(pieces: &[(&str, &str)]) -> Vec<u8> {
    zip(&pieces_of(pieces)).unwrap()
}

pub fn pieces_of(pieces: &[(&str, &str)]) -> Vec<Piece> {
    pieces
        .iter()
        .map(|(name, text)| Piece {
            name: (*name).into(),
            bytes: text.as_bytes().to_vec(),
        })
        .collect()
}

const PACKAGE: &str = "http://schemas.openxmlformats.org/package/2006/relationships";
const OFFICE: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";

/// A letter for Word. `body` stands in it, `relations` lead out of it.
pub fn docx(body: &str, relations: &str) -> Vec<(&'static str, String)> {
    vec![
        ("[Content_Types].xml", "<Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\"><Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/><Default Extension=\"xml\" ContentType=\"application/xml\"/><Override PartName=\"/word/document.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml\"/><Override PartName=\"/docProps/core.xml\" ContentType=\"application/vnd.openxmlformats-package.core-properties+xml\"/></Types>".into()),
        ("_rels/.rels", format!("<Relationships xmlns=\"{PACKAGE}\"><Relationship Id=\"rId1\" Type=\"{OFFICE}/officeDocument\" Target=\"word/document.xml\"/><Relationship Id=\"rId2\" Type=\"http://schemas.openxmlformats.org/package/2006/relationships/metadata/core-properties\" Target=\"docProps/core.xml\"/></Relationships>")),
        ("docProps/core.xml", "<cp:coreProperties xmlns:cp=\"c\" xmlns:dc=\"d\"><dc:creator>Secret Anna</dc:creator></cp:coreProperties>".into()),
        ("word/_rels/document.xml.rels", format!("<Relationships xmlns=\"{PACKAGE}\">{relations}</Relationships>")),
        ("word/document.xml", format!("<w:document xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\" xmlns:r=\"{OFFICE}\"><w:body><w:p w:rsidR=\"00AB12CD\"><w:r><w:t>Dear reader</w:t></w:r></w:p>{body}</w:body></w:document>")),
    ]
}

/// A table for Excel with this in its first cell.
pub fn xlsx(cell: &str) -> Vec<(&'static str, String)> {
    let main = "http://schemas.openxmlformats.org/spreadsheetml/2006/main";
    vec![
        ("[Content_Types].xml", "<Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\"><Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/><Default Extension=\"xml\" ContentType=\"application/xml\"/><Override PartName=\"/xl/workbook.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml\"/><Override PartName=\"/xl/worksheets/sheet1.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml\"/></Types>".into()),
        ("_rels/.rels", format!("<Relationships xmlns=\"{PACKAGE}\"><Relationship Id=\"rId1\" Type=\"{OFFICE}/officeDocument\" Target=\"xl/workbook.xml\"/></Relationships>")),
        ("xl/_rels/workbook.xml.rels", format!("<Relationships xmlns=\"{PACKAGE}\"><Relationship Id=\"rId1\" Type=\"{OFFICE}/worksheet\" Target=\"worksheets/sheet1.xml\"/></Relationships>")),
        ("xl/workbook.xml", format!("<workbook xmlns=\"{main}\" xmlns:r=\"{OFFICE}\"><sheets><sheet name=\"One\" sheetId=\"1\" r:id=\"rId1\"/></sheets></workbook>")),
        ("xl/worksheets/sheet1.xml", format!("<worksheet xmlns=\"{main}\"><sheetData><row r=\"1\"><c r=\"A1\">{cell}</c></row></sheetData></worksheet>")),
    ]
}

/// A letter for LibreOffice.
pub fn odt(body: &str) -> Vec<(&'static str, String)> {
    let names = "xmlns:office=\"urn:oasis:names:tc:opendocument:xmlns:office:1.0\" xmlns:text=\"urn:oasis:names:tc:opendocument:xmlns:text:1.0\" xmlns:table=\"urn:oasis:names:tc:opendocument:xmlns:table:1.0\" xmlns:draw=\"urn:oasis:names:tc:opendocument:xmlns:drawing:1.0\" xmlns:script=\"urn:oasis:names:tc:opendocument:xmlns:script:1.0\" xmlns:xlink=\"http://www.w3.org/1999/xlink\" office:version=\"1.3\"";
    vec![
        ("mimetype", "application/vnd.oasis.opendocument.text".into()),
        ("META-INF/manifest.xml", "<manifest:manifest xmlns:manifest=\"urn:oasis:names:tc:opendocument:xmlns:manifest:1.0\" manifest:version=\"1.3\"><manifest:file-entry manifest:full-path=\"/\" manifest:media-type=\"application/vnd.oasis.opendocument.text\"/><manifest:file-entry manifest:full-path=\"content.xml\" manifest:media-type=\"text/xml\"/><manifest:file-entry manifest:full-path=\"meta.xml\" manifest:media-type=\"text/xml\"/></manifest:manifest>".into()),
        ("meta.xml", format!("<office:document-meta {names}><office:meta><creator>Secret Anna</creator></office:meta></office:document-meta>")),
        ("content.xml", format!("<office:document-content {names}><office:body><office:text><text:p>Dear reader</text:p>{body}</office:text></office:body></office:document-content>")),
    ]
}

pub fn packed(pieces: &[(&'static str, String)]) -> Vec<u8> {
    let pieces: Vec<(&str, &str)> = pieces.iter().map(|(n, t)| (*n, t.as_str())).collect();
    archive(&pieces)
}

/// What a film made here should have.
#[derive(Clone)]
pub struct Shape {
    /// The name of its kind of pictures.
    pub pictures: [u8; 4],
    /// Shown from here, so long, in steps of 1/600 s; `None`: all.
    pub edit: Option<(u32, u32)>,
    pub sound: bool,
    /// So many more tracks that name the same sound.
    pub again: usize,
    pub video: bool,
    /// Flags of the place where the pictures lie: 1 = in this file.
    pub here: u8,
    /// A box beside the others.
    pub beside: Vec<u8>,
}

impl Default for Shape {
    fn default() -> Self {
        Self {
            pictures: *b"avc1",
            edit: None,
            sound: true,
            again: 0,
            video: true,
            here: 1,
            beside: Vec::new(),
        }
    }
}

fn full(v: u32) -> [u8; 4] {
    v.to_be_bytes()
}

/// Picture `n` of a film: only the frame around it is real, no picture is
/// in it. Pictures 0 and 5 stand alone.
pub fn picture(n: u8) -> Vec<u8> {
    let kind = if n.is_multiple_of(5) { 0x65 } else { 0x41 };
    let mut unit = vec![kind, 0xaa, 0xf0 | n];
    unit.extend([n; 20]);
    [&full(23), unit.as_slice()].concat()
}

/// Ten pictures and ten pieces of sound, a tenth of a second each, as a
/// phone writes them: with its name, the place, a track of coordinates.
pub fn film(shape: &Shape) -> Vec<u8> {
    let note = [&full(12)[..], &[0x06, 0x05, 9], b"secret a\x80"].concat();
    let pictures: Vec<Vec<u8>> = (0..10u8)
        .map(|n| {
            let before = if n == 0 { note.clone() } else { Vec::new() };
            [before, picture(n)].concat()
        })
        .collect();
    let sounds: Vec<Vec<u8>> = (0..10u8).map(|n| vec![0x20 | n; 30]).collect();
    let places = vec![b"secret 48.1 N 11.5 E".to_vec()];
    let ftyp = boxed(b"ftyp", &[b"qt  \0\0\0\0qt  "]);
    let mut at = u32::try_from(ftyp.len()).unwrap() + 8;
    let mut data = Vec::new();
    let mut lay = |samples: &[Vec<u8>]| {
        let from = at;
        for s in samples {
            data.extend_from_slice(s);
            at += u32::try_from(s.len()).unwrap();
        }
        from
    };
    let (p, s, l) = (lay(&pictures), lay(&sounds), lay(&places));

    let avcc = boxed(
        b"avcC",
        &[&[
            1, 77, 0, 30, 0xff, 0xe1, 0, 4, 0x67, 77, 0, 30, 1, 0, 2, 0x68, 0xee,
        ]],
    );
    let mut visual = vec![0, 0, 0, 0, 0, 0, 0, 1];
    visual.resize(24, 0);
    visual.extend([2, 128, 1, 104]);
    visual.resize(43, 0);
    visual.extend(b"secret camera");
    visual.resize(78, 0);
    let pictures_entry = boxed(&shape.pictures, &[&visual, &avcc]);
    let esds = boxed(
        b"esds",
        &[&[
            0, 0, 0, 0, 3, 25, 0, 1, 0, 4, 17, 0x40, 0x15, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 5, 2,
            0x12, 0x10, 6, 1, 2,
        ]],
    );
    let mut heard = vec![
        0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 2, 0, 16, 0, 0, 0, 0,
    ];
    heard.extend([0xac, 0x44, 0, 0]);
    let sound_entry = boxed(b"mp4a", &[&heard, &esds]);
    let place_entry = boxed(b"mebx", &[&[0; 8]]);

    let mut tracks = Vec::new();
    if shape.video {
        tracks.push(track(
            b"vide",
            &pictures_entry,
            &pictures,
            p,
            60,
            shape,
            true,
        ));
    }
    if shape.sound {
        let sound = track(b"soun", &sound_entry, &sounds, s, 60, shape, false);
        tracks.extend(vec![sound; shape.again + 1]);
    }
    tracks.push(track(b"meta", &place_entry, &places, l, 600, shape, false));
    let mut mvhd = vec![0; 12];
    mvhd.extend(full(600));
    mvhd.extend(full(600));
    mvhd.resize(100, 0);
    let udta = boxed(b"udta", &[&boxed(b"\xa9xyz", &[b"secret +48.1+11.5/"])]);
    let moov = boxed(
        b"moov",
        &[&boxed(b"mvhd", &[&mvhd]), &tracks.concat(), &udta],
    );
    [ftyp, boxed(b"mdat", &[&data]), moov, shape.beside.clone()].concat()
}

fn track(
    kind: &[u8; 4],
    entry: &[u8],
    samples: &[Vec<u8>],
    at: u32,
    step: u32,
    shape: &Shape,
    whole: bool,
) -> Vec<u8> {
    let n = u32::try_from(samples.len()).unwrap();
    let one = full(1);
    let sizes: Vec<u8> = samples
        .iter()
        .flat_map(|s| full(u32::try_from(s.len()).unwrap()))
        .collect();
    let mut stbl = vec![
        boxed(b"stsd", &[&[0; 4], &one, entry]),
        boxed(b"stts", &[&[0; 4], &one, &full(n), &full(step)]),
        boxed(b"stsc", &[&[0; 4], &one, &one, &full(n), &one]),
        boxed(b"stsz", &[&[0; 4], &[0; 4], &full(n), &sizes]),
        boxed(b"stco", &[&[0; 4], &one, &full(at)]),
    ];
    if whole {
        stbl.push(boxed(b"stss", &[&[0; 4], &full(2), &one, &full(6)]));
    }
    let url = boxed(b"url ", &[&[0, 0, 0, shape.here]]);
    let dinf = boxed(b"dinf", &[&boxed(b"dref", &[&[0; 4], &one, &url])]);
    let minf = boxed(b"minf", &[&dinf, &boxed(b"stbl", &[&stbl.concat()])]);
    let mut mdhd = vec![0; 12];
    mdhd.extend(full(600));
    mdhd.extend(full(n * step));
    mdhd.extend([0x15, 0xc7, 0, 0]);
    let hdlr = boxed(b"hdlr", &[&[0; 8], kind, &[0; 12], b"secret handler"]);
    let mdia = boxed(b"mdia", &[&boxed(b"mdhd", &[&mdhd]), &hdlr, &minf]);
    let mut tkhd = vec![0; 40];
    for v in [0x1_0000u32, 0, 0, 0, 0x1_0000, 0, 0, 0, 0x4000_0000] {
        tkhd.extend(full(v));
    }
    tkhd.extend([0; 8]);
    let edts = shape.edit.map(|(from, long)| {
        let elst = boxed(
            b"elst",
            &[&[0; 4], &one, &full(long), &full(from), &[0, 1, 0, 0]],
        );
        boxed(b"edts", &[&elst])
    });
    boxed(
        b"trak",
        &[&boxed(b"tkhd", &[&tkhd]), &edts.unwrap_or_default(), &mdia],
    )
}
