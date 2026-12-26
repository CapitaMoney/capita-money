// SPDX-License-Identifier: AGPL-3.0-only
//! One good of each kind from the file of a seller to the files of a buyer.
#![allow(
    clippy::unwrap_used,
    clippy::arithmetic_side_effects,
    clippy::float_arithmetic,
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    clippy::cast_sign_loss,
    clippy::indexing_slicing
)]

#[path = "../../capita-safe/tests/samples/mod.rs"]
mod samples;

use capita_formats::inside::inside;
use capita_formats::{audiobook, listening, make, Beside, Good, Kind, Role, Rules, Said};
use capita_hostile::{feed, rounds};
use capita_safe::zipped::{unzip, zip, Piece, USUAL};
use image::{DynamicImage, GenericImageView, ImageFormat, Rgb, RgbImage};
use lopdf::{dictionary, Document, Object, Stream};
use samples::{docx, packed, xlsx};
use std::io::Cursor;

fn rules() -> Rules {
    let text = include_str!("../../../rules/alpha.toml");
    Rules::read(&capita_rulefile::RuleSet::from_toml(text).unwrap()).unwrap()
}

fn done(name: &str, bytes: &[u8]) -> Good {
    let good = make(name, bytes, &Beside::default(), &[], &rules()).unwrap();
    all_pass(&good);
    good
}

/// What is made here passes the check every host and phone does.
fn all_pass(good: &Good) {
    for f in &good.files {
        let name = format!("x.{}", f.ending);
        let seen = capita_safe::gate::look(&name, &f.bytes);
        assert!(seen.is_ok(), "{:?} {name}: {seen:?}", f.role);
    }
}

fn refused(name: &str, bytes: &[u8]) -> String {
    make(name, bytes, &Beside::default(), &[], &rules())
        .unwrap_err()
        .code
        .into_owned()
}

fn file(good: &Good, role: Role) -> &[u8] {
    &good.files.iter().find(|f| f.role == role).unwrap().bytes
}

fn roles(good: &Good) -> Vec<Role> {
    good.files.iter().map(|f| f.role.clone()).collect()
}

fn says(all: &[Said], code: &str) -> bool {
    all.iter().any(|s| s.code == code)
}

fn holds(bytes: &[u8], what: &str) -> bool {
    bytes.windows(what.len()).any(|w| w == what.as_bytes())
}

/// What a review found going through, or getting lost without a word.
#[test]
fn letters_and_tables_by_other_ways() {
    let mut letter = docx("<w:p w:rsidP=\"1\" xmlns:q=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\" q:rsidR=\"2\"/>", "<Relationship Id=\"rId7\" Type=\"http://schemas.microsoft.com/office/2011/relationships/people\" Target=\"people.xml\"/>");
    letter.push(("word/people.xml", "<w15:people xmlns:w15=\"urn:p\"><w15:person w15:author=\"Secret Anna\"><w15:presenceInfo w15:userId=\"S::secret\"/></w15:person></w15:people>".into()));
    let good = done("a.docx", &packed(&letter));
    for p in unzip(file(&good, Role::Work), &USUAL).unwrap() {
        for word in ["Secret", "people", "rsid"] {
            assert!(!holds(&p.bytes, word), "{word} in {}", p.name);
        }
    }
    let good = done("a.xlsx", &packed(&xlsx("<x refreshedBy=\"Secret Anna\"/>")));
    let table = unzip(file(&good, Role::Work), &USUAL).unwrap();
    assert!(!table.iter().any(|p| holds(&p.bytes, "Secret")));

    for bad in [
        "x,\"a;=1+cmd|' /C MARKER'!A0\"\n",
        "x,\"a\n=1+1\"\n",
        "x,\"a;\"\"=1+1\"\"\"\n",
        "x,a;+SUM(1)\n",
    ] {
        assert_eq!(refused("a.csv", bad.as_bytes()), "calculates", "{bad}");
    }
    assert_eq!(refused("a.csv", b"sep=,\nsep=|\na|=1\n"), "calculates");
    let plain = done("a.csv", b"size,\"M; 38 (small), -5\"\nb,c\n");
    assert!(holds(file(&plain, Role::Work), "38 (small)"));
}

/// A tone as WAV, with a note of its maker behind the sound.
fn wav(rate: u32, channels: u16, seconds: f32, tone: f32) -> Vec<u8> {
    let mut data = Vec::new();
    for n in 0..(rate as f32 * seconds) as u32 {
        let v = (n as f32 / rate as f32 * tone * std::f32::consts::TAU).sin() * 12_000.0;
        for _ in 0..channels {
            data.extend((v as i16).to_le_bytes());
        }
    }
    let note = b"INFOIART\x0c\0\0\0Secret Anna\0";
    let mut out = b"RIFF".to_vec();
    out.extend((36 + data.len() as u32 + 8 + note.len() as u32).to_le_bytes());
    out.extend(b"WAVEfmt \x10\0\0\0\x01\0");
    out.extend(channels.to_le_bytes());
    out.extend(rate.to_le_bytes());
    out.extend((rate * u32::from(channels) * 2).to_le_bytes());
    out.extend((channels * 2).to_le_bytes());
    out.extend(b"\x10\0data");
    out.extend((data.len() as u32).to_le_bytes());
    out.extend(data);
    out.extend(b"LIST");
    out.extend((note.len() as u32).to_le_bytes());
    out.extend(note);
    out
}

#[test]
fn a_listening_copy_is_the_same_sound_and_at_most_half_as_exact() {
    let song = |rules: &Rules, channels| {
        let from = wav(44_100, channels, 20.0, 440.0);
        let good = make("song.wav", &from, &Beside::default(), &[], rules).unwrap();
        file(&good, Role::Work).to_vec()
    };
    let work = song(&rules(), 2);
    let good = listening(&work, &rules()).unwrap();
    assert_eq!(roles(&good), [Role::Listening]);
    let copy = file(&good, Role::Listening);
    // 96 of 192 kbit/s, 20 seconds
    assert!((235_000..250_000).contains(&copy.len()), "{}", copy.len());
    capita_safe::gate::pass("song.mp3", copy, &capita_safe::forbidden::NoList).unwrap();
    let print = |b: &[u8]| capita_prints::Prints::of(b).unwrap().sound.unwrap();
    let alike = print(copy).similarity(&print(&work));
    assert!(alike > capita_core::types::Share::from_ppm(900_000).unwrap());
    // the same copy again: it is locked with the same key after a break
    assert_eq!(
        file(&listening(&work, &rules()).unwrap(), Role::Listening),
        copy
    );
    // one channel, and a work that is hardly better than the rule
    assert!(
        file(
            &listening(&song(&rules(), 1), &rules()).unwrap(),
            Role::Listening
        )
        .len()
            < 130_000
    );
    let poor = Rules {
        kbps: 96,
        ..rules()
    };
    let copy = listening(&song(&poor, 2), &rules()).unwrap();
    assert!(file(&copy, Role::Listening).len() < 130_000);
    // no copy of a copy without end, and of nothing else
    let mut last = work;
    let code = loop {
        match listening(&last, &rules()) {
            Ok(good) => last = file(&good, Role::Listening).to_vec(),
            Err(e) => break e.code,
        }
    };
    assert_eq!(code, "weak-sound");
    assert_eq!(
        listening(&wav(8_000, 1, 2.0, 440.0), &rules())
            .unwrap_err()
            .code,
        "other-sound"
    );
    let closed = Rules {
        kinds: Vec::new(),
        ..rules()
    };
    assert_eq!(listening(&last, &closed).unwrap_err().code, "closed");
}

#[test]
fn a_recording_becomes_mp3_taste_and_original() {
    let from = wav(44_100, 2, 95.0, 440.0);
    let beside = Beside {
        title: Some("Größe".into()),
        author: Some("Anna".into()),
        taste_from: 10,
        ..Beside::default()
    };
    let good = make("01 song.wav", &from, &beside, &[], &rules()).unwrap();
    assert_eq!(good.kind, Kind::Sound);
    assert_eq!(roles(&good), [Role::Work, Role::Taste, Role::Original]);
    let work = file(&good, Role::Work);
    // 192 kbit/s
    let kb = work.len() / 1_000;
    assert!((2_270..2_300).contains(&kb), "{kb} KB");
    assert!(file(&good, Role::Taste).len() < work.len() / 3 + 5_000);
    for f in &good.files {
        assert!(!holds(&f.bytes, "Secret"), "{:?}", f.role);
    }
    // the same tone comes out
    let print = |b: &[u8]| capita_prints::Prints::of(b).unwrap().sound.unwrap();
    let alike = print(work).similarity(&print(&from));
    assert!(alike > capita_core::types::Share::from_ppm(900_000).unwrap());
    // what is ready stays ready, bit by bit behind the title
    let again = make("01 song.mp3", work, &beside, &[], &rules()).unwrap();
    assert_eq!(file(&again, Role::Work), work);
    assert_eq!(roles(&again), [Role::Work, Role::Taste]);
}

#[test]
fn lessons_become_one_audiobook() {
    let sounds: Vec<Vec<u8>> = [300.0, 400.0, 500.0]
        .iter()
        .map(|t| wav(22_050, 1, 40.0, *t))
        .collect();
    let parts: Vec<(String, &[u8])> = ["One", "Two", "Three"]
        .iter()
        .zip(&sounds)
        .map(|(n, s)| ((*n).to_owned(), s.as_slice()))
        .collect();
    let beside = Beside {
        title: Some("Course".into()),
        ..Beside::default()
    };
    let good = audiobook(&parts, &beside, &rules()).unwrap();
    all_pass(&good);
    assert_eq!(good.files[0].role, Role::Work);
    let work = file(&good, Role::Work);
    assert!(holds(work, "CHAP") && holds(work, "CTOC"));
    // What a player shows of it.
    let shown = inside(work).unwrap();
    assert_eq!(
        (shown.ending.as_str(), shown.title.as_deref()),
        ("mp3", Some("Course"))
    );
    let titles: Vec<&str> = shown.chapters.iter().map(|c| c.title.as_str()).collect();
    assert_eq!(titles, ["One", "Two", "Three"]);
    let at: Vec<u32> = shown.chapters.iter().map(|c| c.at / 1_000).collect();
    assert_eq!(at, [0, 40, 80]);
    // too large for one file: cut between the chapters
    let mut small = rules();
    small.file_bytes = 200_000 + u32::try_from(work.len()).unwrap() / 2;
    let good = audiobook(&parts, &beside, &small).unwrap();
    let shown: Vec<Role> = roles(&good).into_iter().take(3).collect();
    assert_eq!(shown, [Role::Part(1), Role::Part(2), Role::Part(3)]);
    let other = wav(44_100, 1, 5.0, 300.0);
    let mixed = [parts[0].clone(), ("Odd".to_owned(), other.as_slice())];
    let no = audiobook(&mixed, &beside, &rules()).unwrap_err();
    assert_eq!(no.code, "chapters-differ");
    assert!(no.words.contains("Odd"));
}

/// The tag of a stranger: lengths that lead nowhere, letters without end.
#[test]
fn a_player_reads_no_further_than_the_notes_go() {
    let sound = file(&done("a.wav", &wav(22_050, 1, 1.0, 300.0)), Role::Work).to_vec();
    let from = 10
        + sound[6..10]
            .iter()
            .fold(0usize, |n, b| (n << 7) | usize::from(*b));
    let frame = |name: &[u8], size: u32, inside: &[u8]| {
        [name, &size.to_be_bytes(), &[0, 0], inside].concat()
    };
    let with = |body: Vec<u8>| {
        let n = body.len();
        let long = [21, 14, 7, 0].map(|s| u8::try_from((n >> s) & 0x7f).unwrap());
        [b"ID3\x03\0\0".as_slice(), &long, &body, &sound[from..]].concat()
    };
    let title = |t: &[u8]| frame(b"TIT2", u32::try_from(t.len()).unwrap(), t);
    let shown = |body: Vec<u8>| inside(&with(body));
    assert_eq!(
        shown(title(b"\0Caf\xe9\0more")).unwrap().title.as_deref(),
        Some("Caf\u{e9}")
    );
    let long = [b"\0".as_slice(), &[b'x'; 9_000]].concat();
    assert_eq!(shown(title(&long)).unwrap().title.unwrap().len(), 250);
    // one byte of a letter, an order without letters, nothing at all
    for t in [&b"\x01\xff\xfeA"[..], b"\x01\xff", b"\x01", b"", b"\x07abc"] {
        assert_eq!(shown(title(t)).unwrap().title, None);
    }
    for c in [
        &b"no end"[..],
        b"c0\0",
        b"c0\0\0\0\0\x05",
        b"c0\0\0\0\0\x05\0\0\0\x09",
    ] {
        let body = frame(b"CHAP", u32::try_from(c.len()).unwrap(), c);
        let got = shown(body).unwrap().chapters;
        assert!(got.iter().all(|c| c.title.is_empty()), "{got:?}");
    }
    assert!(shown(frame(b"TIT2", u32::MAX, b"\0a")).is_err());
}

#[test]
fn a_table_is_told_from_a_text() {
    let kind = |b: &[u8]| inside(b).unwrap().ending;
    assert_eq!(kind(b"name,price\nTea,3\n"), "csv");
    assert_eq!(kind(b"Dear Ada,\nit is raining, and I read.\n"), "txt");
}

fn photo(wide: u32, high: u32) -> DynamicImage {
    DynamicImage::ImageRgb8(RgbImage::from_fn(wide, high, |x, y| {
        // the upper left is red, the rest changes softly
        if x < wide / 2 && y < high / 2 {
            Rgb([230, 20, 20])
        } else {
            Rgb([(x * 255 / wide) as u8, (y * 255 / high) as u8, 120])
        }
    }))
}

fn drawn(picture: &DynamicImage, format: ImageFormat) -> Vec<u8> {
    let mut out = Cursor::new(Vec::new());
    picture.write_to(&mut out, format).unwrap();
    out.into_inner()
}

/// The JPEG of a phone: turned, with the place it was taken at.
fn phone_photo() -> Vec<u8> {
    let jpeg = drawn(&photo(3_000, 2_000), ImageFormat::Jpeg);
    // one entry: 0x0112, turned by 90 degrees; then the name of the place
    let mut exif =
        b"Exif\0\0MM\0*\0\0\0\x08\0\x01\x01\x12\0\x03\0\0\0\x01\0\x06\0\0\0\0\0\0".to_vec();
    exif.extend(b"Secret place 48.1 11.5");
    let mut out = jpeg[..2].to_vec();
    out.extend([0xff, 0xe1]);
    out.extend((exif.len() as u16 + 2).to_be_bytes());
    out.extend(exif);
    out.extend(&jpeg[2..]);
    // something hidden behind the picture
    out.extend(b"Secret zip");
    out
}

#[test]
fn a_photo_without_its_place_in_several_sizes() {
    let good = done("a.jpg", &phone_photo());
    assert_eq!(
        roles(&good),
        [
            Role::Work,
            Role::Size(1_080),
            Role::Size(2_560),
            Role::Preview
        ]
    );
    assert!(says(&good.notes, "notes-removed"));
    let size = |role| {
        image::load_from_memory(file(&good, role))
            .unwrap()
            .dimensions()
    };
    assert_eq!(size(Role::Work), (2_000, 3_000), "upright");
    assert_eq!(size(Role::Size(1_080)), (720, 1_080));
    assert_eq!(size(Role::Preview), (320, 480));
    let work = image::load_from_memory(file(&good, Role::Work)).unwrap();
    let red = work.get_pixel(1_900, 100);
    assert!(red.0[0] > 200 && red.0[1] < 60, "turned the right way");
    for f in &good.files {
        assert!(!holds(&f.bytes, "Secret") && !holds(&f.bytes, "Exif"));
    }
}

#[test]
fn drawings_stay_sharp_and_small_ones_are_not_given_away() {
    let good = done("a.png", &drawn(&photo(300, 200), ImageFormat::Png));
    assert_eq!(roles(&good), [Role::Work, Role::Preview]);
    let work = image::load_from_memory(file(&good, Role::Work)).unwrap();
    assert_eq!(work.to_rgb8(), photo(300, 200).to_rgb8(), "dot by dot");
    let small = image::load_from_memory(file(&good, Role::Preview)).unwrap();
    assert_eq!(small.dimensions(), (150, 100));
    assert!(says(&good.notes, "small-picture"));
}

/// A PDF with one page of this size and everything a page should not have.
fn pdf(wide: f32, high: f32, draw: &str) -> Vec<u8> {
    let mut doc = Document::with_version("1.7");
    let pages = doc.new_object_id();
    let page = doc.new_object_id();
    let draw = doc.add_object(Stream::new(dictionary! {}, draw.as_bytes().to_vec()));
    let script = doc.add_object(dictionary! {
        "Type" => "Action", "S" => "JavaScript", "JS" => Object::string_literal("app.alert('Secret')"),
    });
    let link = |act: lopdf::Dictionary| {
        Object::Dictionary(dictionary! {
            "Type" => "Annot", "Subtype" => "Link", "Rect" => vec![10.into(), 10.into(), 50.into(), 50.into()], "A" => act,
        })
    };
    let inner = link(dictionary! { "S" => "GoTo", "D" => vec![page.into(), "Fit".into()] });
    let outer = link(
        dictionary! { "S" => "URI", "URI" => Object::string_literal("http://secret.example") },
    );
    let field = dictionary! { "Type" => "Annot", "Subtype" => "Widget" };
    doc.set_object(
        page,
        dictionary! {
            "Type" => "Page", "Parent" => pages, "Contents" => draw,
            "Resources" => dictionary! { "ExtGState" => dictionary! { "G" => dictionary! { "Metadata" => script, "ca" => 1 } } },
            "AA" => dictionary! { "O" => script },
            "Annots" => vec![inner, outer, Object::Dictionary(field)],
        },
    );
    doc.set_object(
        pages,
        dictionary! {
            "Type" => "Pages", "Count" => 1, "Kids" => vec![page.into()],
            "MediaBox" => vec![0.into(), 0.into(), wide.into(), high.into()],
        },
    );
    let root = doc.add_object(dictionary! {
        "Type" => "Catalog", "Pages" => pages, "OpenAction" => script,
        "Names" => dictionary! { "JavaScript" => dictionary! { "Names" => vec![Object::string_literal("a"), script.into()] } },
    });
    doc.trailer.set("Root", root);
    let info = doc.add_object(dictionary! { "Author" => Object::string_literal("Secret Anna") });
    doc.trailer.set("Info", info);
    let mut out = Vec::new();
    doc.save_to(&mut out).unwrap();
    out
}

/// Sizes of the pages in points, rounded; and that nothing in the file
/// starts, leads out or tells.
fn sheets(bytes: &[u8]) -> Vec<(i64, i64)> {
    let doc = Document::load_mem(bytes).unwrap();
    for object in doc.objects.values() {
        let dict = match object {
            Object::Dictionary(d) => d,
            Object::Stream(s) => &s.dict,
            _ => continue,
        };
        for key in [
            "JS",
            "AA",
            "A",
            "URI",
            "OpenAction",
            "Metadata",
            "Author",
            "Names",
        ] {
            assert!(!dict.has(key.as_bytes()), "{key}");
        }
    }
    assert!(!holds(bytes, "Secret") && !holds(bytes, "secret"));
    sizes(bytes)
}

fn sizes(bytes: &[u8]) -> Vec<(i64, i64)> {
    let doc = Document::load_mem(bytes).unwrap();
    doc.page_iter()
        .map(|p| {
            let page = doc.get_dictionary(p).unwrap();
            let all = page.get(b"MediaBox").unwrap().as_array().unwrap();
            let at = |n: usize| all[n].as_float().unwrap().round() as i64;
            (at(2), at(3))
        })
        .collect()
}

#[test]
fn a_page_for_both_papers() {
    // A4, drawn 20 mm from the edges
    let good = done("a.pdf", &pdf(595.0, 842.0, "60 60 475 700 re S"));
    assert_eq!(good.kind, Kind::Things);
    assert_eq!(roles(&good), [Role::Work, Role::Letter]);
    assert_eq!(sheets(file(&good, Role::Work)), [(595, 842)]);
    assert_eq!(sheets(file(&good, Role::Letter)), [(612, 792)]);
    assert!(says(&good.notes, "links") && says(&good.notes, "fields"));
    // drawn to the edge: Letter would lose something
    let good = done("a.pdf", &pdf(595.0, 842.0, "2 2 590 838 re S"));
    assert_eq!(roles(&good), [Role::Work]);
    assert!(says(&good.notes, "other-paper"));
    // the size matters: a sheet with lines to measure first, on both
    let beside = Beside {
        true_size: true,
        ..Beside::default()
    };
    let page = pdf(595.0, 842.0, "60 60 475 700 re S");
    let good = make("a.pdf", &page, &beside, &[], &rules()).unwrap();
    all_pass(&good);
    assert_eq!(roles(&good), [Role::Work, Role::A4, Role::Letter]);
    assert_eq!(sheets(file(&good, Role::A4)).len(), 2);
}

#[test]
fn a_pattern_in_true_size_on_sheets() {
    // 1000 × 700 mm
    let good = done(
        "dress.pdf",
        &pdf(2_834.65, 1_984.25, "100 100 2600 1700 re S"),
    );
    assert_eq!(roles(&good), [Role::A4, Role::Letter, Role::OnePiece]);
    let a4 = sheets(file(&good, Role::A4));
    // 190 × 277 mm of each sheet, 10 mm over each other: a plan, 6 × 3 or 4 × 4
    assert_eq!(a4.len(), 17, "{a4:?}");
    assert!(a4.iter().all(|s| *s == (842, 595)));
    assert_eq!(sheets(file(&good, Role::OnePiece)), [(2_835, 1_984)]);
}

#[test]
fn pdfs_that_are_refused() {
    assert_eq!(refused("a.pdf", &pdf(595.0, 842.0, "")), "empty");
    let page = pdf(595.0, 842.0, "BT ET 60 60 475 700 re S");
    let mark = capita_marks::payload::Mark::for_sale(&[7; 32], "a sale", 0).unwrap();
    let sold = capita_marks::personalise(&page, &mark).unwrap();
    assert_eq!(refused("a.pdf", &sold), "sold-copy");
    // 300 MB of spaces in a few hundred KB
    let mut doc = Document::load_mem(&page).unwrap();
    let mut bomb = Stream::new(dictionary! {}, vec![b' '; 300 * 1024 * 1024]);
    bomb.compress().unwrap();
    let bomb = doc.add_object(bomb);
    let first = doc.page_iter().next().unwrap();
    doc.get_dictionary_mut(first).unwrap().set("Contents", bomb);
    let mut out = Vec::new();
    doc.save_to(&mut out).unwrap();
    assert!(out.len() < 2_000_000);
    assert_eq!(refused("a.pdf", &out), "bomb");
}

const CUBE: [[usize; 4]; 6] = [
    [0, 1, 3, 2],
    [4, 6, 7, 5],
    [0, 4, 5, 1],
    [2, 3, 7, 6],
    [0, 2, 6, 4],
    [1, 5, 7, 3],
];

/// The corners of a box of 20 × 30 × 40, and its triangles.
fn solid() -> (Vec<[f32; 3]>, Vec<[usize; 3]>) {
    let corners = (0..8)
        .map(|n| {
            [
                (n >> 2 & 1) as f32 * 20.0,
                (n >> 1 & 1) as f32 * 30.0,
                (n & 1) as f32 * 40.0,
            ]
        })
        .collect();
    let triangles = CUBE
        .iter()
        .flat_map(|[a, b, c, d]| [[*a, *b, *c], [*a, *c, *d]])
        .collect();
    (corners, triangles)
}

fn stl(triangles: usize) -> Vec<u8> {
    let (corners, all) = solid();
    let mut out = b"Secret Anna on ANNAS-PC".to_vec();
    out.resize(80, b' ');
    out.extend((triangles as u32).to_le_bytes());
    for t in all.iter().take(triangles) {
        out.extend([0; 12]);
        for c in t {
            corners[*c].iter().for_each(|v| out.extend(v.to_le_bytes()));
        }
        out.extend([0xaa, 0xbb]);
    }
    out
}

fn model(beside: &str) -> Vec<u8> {
    let (corners, triangles) = solid();
    let v: String = corners
        .iter()
        .map(|[x, y, z]| format!("<vertex x=\"{x}\" y=\"{y}\" z=\"{z}\"/>"))
        .collect();
    let t: String = triangles
        .iter()
        .map(|[a, b, c]| format!("<triangle v1=\"{a}\" v2=\"{b}\" v3=\"{c}\" pid=\"5\" p1=\"0\"/>"))
        .collect();
    let model = format!("<model unit=\"inch\" xmlns=\"http://schemas.microsoft.com/3dmanufacturing/core/2015/02\" xmlns:q=\"secret\"><metadata name=\"Designer\">Secret Anna</metadata><metadata name=\"Title\">Box</metadata><resources><basematerials id=\"5\"><base name=\"red\" displaycolor=\"#FF0000\"/></basematerials><object id=\"1\" type=\"model\"><mesh><vertices>{v}</vertices><triangles>{t}</triangles></mesh></object><object id=\"2\"><components><component objectid=\"1\"/><component objectid=\"1\" transform=\"1 0 0 0 1 0 0 0 1 100 0 0\"/></components></object></resources><build><item objectid=\"2\"/></build>{beside}</model>");
    samples::archive(&[
        ("[Content_Types].xml", "<Types/>"),
        ("_rels/.rels", "<Relationships><Relationship Target=\"/3D/3dmodel.model\" Type=\"http://schemas.microsoft.com/3dmanufacturing/2013/01/3dmodel\"/></Relationships>"),
        ("3D/3dmodel.model", &model),
        ("Metadata/plate_1.gcode", "G28 ; Secret"),
    ])
}

#[test]
fn models_for_the_printer() {
    let good = done("box.stl", &stl(12));
    assert_eq!(good.facts[0].words, "20.0 × 30.0 × 40.0 mm");
    assert!(good.notes.is_empty(), "{:?}", good.notes);
    let work = file(&good, Role::Work);
    assert!(!holds(work, "Secret"));
    assert_eq!(file(&done("box.stl", work), Role::Work), work);
    let open = done("box.stl", &stl(11));
    assert!(says(&open.notes, "holes"));

    let good = done("box.3mf", &model(""));
    // in inches: two boxes, the second one 100 further
    assert_eq!(good.facts[0].words, "3048.0 × 762.0 × 1016.0 mm");
    assert_eq!(good.facts[1].words, "24 triangles");
    let work = file(&good, Role::Work);
    let pieces = unzip(work, &USUAL).unwrap();
    assert_eq!(pieces.len(), 3);
    let text = String::from_utf8(pieces[2].bytes.clone()).unwrap();
    assert!(text.contains("#FF0000") && text.contains(">Box<") && !text.contains("Secret"));
    assert_eq!(file(&done("box.3mf", work), Role::Work), work);
    // a part made of itself
    let round = zip(&unzip(&model(""), &USUAL)
        .unwrap()
        .into_iter()
        .map(|p| Piece {
            bytes: String::from_utf8(p.bytes)
                .unwrap()
                .replace("objectid=\"1\"/>", "objectid=\"2\"/>")
                .into_bytes(),
            ..p
        })
        .collect::<Vec<_>>())
    .unwrap();
    assert_eq!(refused("box.3mf", &round), "damaged");
}

#[test]
fn letters_and_tables() {
    for (name, pieces) in [
        ("a.docx", samples::docx("", "")),
        ("a.odt", samples::odt("")),
        ("a.xlsx", samples::xlsx("<f>1+1</f><v>2</v>")),
    ] {
        let good = done(name, &samples::packed(&pieces));
        assert_eq!(good.kind, Kind::Practical);
        let work = file(&good, Role::Work);
        let text: String = unzip(work, &USUAL)
            .unwrap()
            .iter()
            .map(|p| String::from_utf8_lossy(&p.bytes).into_owned())
            .collect();
        assert!(!text.contains("Secret") && !text.contains("rsid"), "{name}");
        assert!(text.contains("Dear reader") || text.contains("1+1"));
        assert_eq!(file(&done(name, work), Role::Work), work, "{name}");
    }
    let good = done(
        "a.csv",
        "front;back\n\"a; \"\"b\"\"\";-5\nHaus;house\n".as_bytes(),
    );
    let csv = String::from_utf8(file(&good, Role::Work).to_vec()).unwrap();
    assert_eq!(
        csv,
        "\u{feff}front,back\r\n\"a; \"\"b\"\"\",-5\r\nHaus,house\r\n"
    );
    for bad in [
        "a,=1+1",
        "a,\"  =cmd|x\"",
        "a,@SUM(1)",
        "a,-1+cmd|'/c calc'!A1",
    ] {
        assert_eq!(refused("a.csv", bad.as_bytes()), "calculates", "{bad}");
    }
}

#[test]
fn a_lesson_with_subtitles() {
    let film = samples::film(&samples::Shape::default());
    let beside = Beside {
        subtitles: vec!["en".into()],
        ..Beside::default()
    };
    let srt = "1\n00:00:00,100 --> 00:00:00,900\nHello\n";
    let good = make("a.mov", &film, &beside, &[srt.as_bytes()], &rules()).unwrap();
    assert_eq!(good.kind, Kind::Video);
    all_pass(&good);
    assert_eq!(roles(&good), [Role::Work, Role::Subtitles("en".into())]);
    assert!(holds(file(&good, Role::Work), "Hello"));
    assert!(!holds(file(&good, Role::Work), "secret"));
    assert!(file(&good, Role::Subtitles("en".into())).starts_with(b"WEBVTT"));
    let shown = inside(file(&good, Role::Work)).unwrap();
    assert_eq!(shown.ending, "mp4");
    assert_eq!(shown.subtitles[0].lang, "en");
    assert_eq!(
        shown.subtitles[0].vtt.as_bytes(),
        file(&good, Role::Subtitles("en".into()))
    );
    let no = |language: &str, words: &str| {
        let beside = Beside {
            subtitles: vec![language.into()],
            ..Beside::default()
        };
        make("a.mov", &film, &beside, &[words.as_bytes()], &rules())
            .unwrap_err()
            .code
    };
    assert_eq!(no("../en", srt), "language");
    assert_eq!(no("en", "Hello"), "subtitles");
    let sound = samples::film(&samples::Shape {
        video: false,
        ..samples::Shape::default()
    });
    assert_eq!(done("a.m4a", &sound).kind, Kind::Sound);
}

#[test]
fn what_is_not_taken_and_why() {
    let gif = drawn(&photo(10, 10), ImageFormat::Gif);
    for (name, bytes, code) in [
        ("a.exe", &b"MZ\x90\0"[..], "program"),
        ("song.mp3", b"\x7fELF", "program"),
        ("a.sh", b"#!/bin/sh\nrm -rf /", "program"),
        ("a.py", b"print(1)", "program"),
        ("a.doc", &[0xd0, 0xcf, 0x11, 0xe0, 0xa1], "old-office"),
        ("a.rar", b"Rar!\x1a", "archive"),
        ("a.gcode", b"G28\nG1 X1", "printer-code"),
        ("a.html", b"<html><script>", "writing"),
        ("a.html", b"<html><svg><script/></svg>", "writing"),
        ("a.mkv", &[0x1a, 0x45, 0xdf, 0xa3], "other-film"),
        ("a.tif", b"II*\0", "other-picture"),
        ("a.heic", b"\0\0\0\x18ftypheic\0\0\0\0", "other-picture"),
        ("a.srt", b"1\n00:00:01,000 --> 00:00:02,000\nx", "subtitles"),
        ("a.xyz", b"hello", "unknown"),
        ("a.csv", b"  \n", "empty"),
        ("a", b"", "empty"),
        ("a.stl", b"solid x\nendsolid x", "unknown"),
    ] {
        assert_eq!(refused(name, bytes), code, "{name}");
    }
    assert_eq!(done("a.gif", &gif).kind, Kind::Pictures);
    let jar = samples::archive(&[("META-INF/MANIFEST.MF", "x"), ("a.class", "x")]);
    assert_eq!(refused("a.zip", &jar), "program");
    let epub = samples::archive(&[("mimetype", "application/epub+zip")]);
    assert_eq!(refused("a.epub", &epub), "book");
    // a kind that is switched off
    let mut closed = rules();
    closed.kinds.retain(|k| *k != Kind::Pictures);
    let no = make("a.gif", &gif, &Beside::default(), &[], &closed);
    assert_eq!(no.unwrap_err().code, "closed");
    // larger than the market takes
    let mut small = rules();
    small.file_bytes = 10;
    let no = make("a.gif", &gif, &Beside::default(), &[], &small);
    assert_eq!(no.unwrap_err().code, "too-large");
}

fn strangers(name: &str, good: &[Vec<u8>], times: u32) {
    let rules = rules();
    feed(name, good, rounds(times), |bytes| {
        let beside = Beside::default();
        if let Ok(good) = make(name, bytes, &beside, &[], &rules) {
            assert!(!good.files.is_empty());
        }
    });
}

#[test]
fn hostile_sound() {
    let mp3 = done("a.wav", &wav(22_050, 1, 1.0, 440.0));
    let mp3 = file(&mp3, Role::Work).to_vec();
    strangers("a.mp3", &[wav(8_000, 1, 1.0, 440.0), mp3], 150);
}

#[test]
fn hostile_pictures() {
    let small = photo(40, 30);
    let good = [
        drawn(&small, ImageFormat::Jpeg),
        drawn(&small, ImageFormat::Png),
        drawn(&small, ImageFormat::Gif),
        drawn(&small, ImageFormat::WebP),
    ];
    strangers("a.png", &good, 400);
}

#[test]
fn hostile_sheets() {
    let good = [pdf(200.0, 100.0, "/G gs 10 10 50 50 re S")];
    strangers("a.pdf", &good, 250);
}

#[test]
fn hostile_things() {
    let words = "solid x\nfacet normal 0 0 1\nouter loop\nvertex 0 0 0\nvertex 1 0 0\nvertex 0 1 0\nendloop\nendfacet\nendsolid";
    strangers("a.stl", &[stl(12), words.into()], 1_000);
    strangers("a.3mf", &[model("")], 200);
    // behind the packing
    let model = unzip(&model(""), &USUAL).unwrap();
    let rules = rules();
    feed("model", &[model[2].bytes.clone()], rounds(800), |bytes| {
        let mut pieces = model.clone();
        pieces[2].bytes = bytes.to_vec();
        let _ = make(
            "a.3mf",
            &zip(&pieces).unwrap(),
            &Beside::default(),
            &[],
            &rules,
        );
    });
}

#[test]
fn hostile_papers_and_films() {
    let good = [
        samples::packed(&samples::docx("", "")),
        samples::packed(&samples::odt("")),
        samples::packed(&samples::xlsx("")),
        b"a,b\n\"c\",d\n".to_vec(),
    ];
    strangers("a.csv", &good, 800);
    strangers("a.mp4", &[samples::film(&samples::Shape::default())], 1_000);
}

/// A page with a letter and a photo that are both called `A`, a remark, and
/// a page with nothing on it.
#[test]
fn names_in_a_page_are_free() {
    let mut doc = Document::with_version("1.4");
    let photo = phone_photo();
    let size = image::load_from_memory(&photo).unwrap();
    let image = doc.add_object(Stream::new(
        dictionary! {
            "Type" => "XObject", "Subtype" => "Image", "Filter" => "DCTDecode",
            "Width" => i64::from(size.width()), "Height" => i64::from(size.height()),
            "ColorSpace" => "DeviceRGB", "BitsPerComponent" => 8,
        },
        photo,
    ));
    let letter = doc.add_object(Stream::new(
        dictionary! {},
        b"1000 0 0 0 1000 1000 d1 0 0 1000 1000 re f".to_vec(),
    ));
    let font = doc.add_object(dictionary! {
        "Type" => "Font", "Subtype" => "Type3", "FontBBox" => vec![0.into(), 0.into(), 1000.into(), 1000.into()],
        "FontMatrix" => vec![Object::Real(0.001), 0.into(), 0.into(), Object::Real(0.001), 0.into(), 0.into()],
        "CharProcs" => dictionary! { "A" => letter },
        "Encoding" => dictionary! { "Differences" => vec![65.into(), "A".into()] },
        "FirstChar" => 65, "LastChar" => 65, "Widths" => vec![1000.into()],
    });
    let names = doc.add_object(dictionary! { "A" => image });
    let tree = doc.new_object_id();
    let mut kids: Vec<Object> = Vec::new();
    for orders in [
        "% Secret Anna\nq 100 0 0 100 100 300 cm /A Do Q BT /A 40 Tf 300 300 Td (A) Tj ET",
        "",
        "0 0 0 rg 200 200 20 20 re f",
    ] {
        let orders = doc.add_object(Stream::new(dictionary! {}, orders.as_bytes().to_vec()));
        let page = doc.add_object(dictionary! {
            "Type" => "Page", "Parent" => tree, "Contents" => orders,
            "MediaBox" => vec![0.into(), 0.into(), 595.into(), 842.into()],
            "Resources" => dictionary! {
                "XObject" => names, "Font" => dictionary! { "A" => font },
            },
        });
        kids.push(page.into());
    }
    doc.set_object(
        tree,
        dictionary! { "Type" => "Pages", "Count" => 3, "Kids" => kids },
    );
    let root = doc.add_object(dictionary! { "Type" => "Catalog", "Pages" => tree });
    doc.trailer.set("Root", root);
    let mut bytes = Vec::new();
    doc.save_to(&mut bytes).unwrap();

    let good = done("a.pdf", &bytes);
    // the empty page stays, in every size
    for f in &good.files {
        assert_eq!(sizes(&f.bytes).len(), 3, "{:?}", f.role);
    }
    let new = Document::load_mem(file(&good, Role::Work)).unwrap();
    let streams: Vec<&Stream> = new
        .objects
        .values()
        .filter_map(|o| o.as_stream().ok())
        .collect();
    let photo = streams
        .iter()
        .find(|s| s.dict.has(b"BitsPerComponent"))
        .unwrap();
    assert!(!holds(&photo.content, "Exif") && !holds(&photo.content, "Secret"));
    assert!(image::load_from_memory(&photo.content).is_ok());
    let plain = |s: &Stream| s.decompressed_content().unwrap_or_default();
    assert!(
        streams.iter().any(|s| holds(&plain(s), "1000 1000 d1")),
        "the letter A"
    );
    assert!(!streams.iter().any(|s| holds(&plain(s), "Secret")));
}

#[test]
fn models_that_are_more_than_their_shape() {
    let with = |name: &str, text: &str, from: &str, to: &str| {
        let mut pieces = unzip(&model(""), &USUAL).unwrap();
        for p in &mut pieces {
            let old = String::from_utf8(p.bytes.clone()).unwrap();
            if p.name.ends_with(".model") {
                p.bytes = old.replacen(from, to, 1).into_bytes();
            }
        }
        if !name.is_empty() {
            pieces.push(Piece {
                name: name.into(),
                bytes: text.as_bytes().to_vec(),
            });
        }
        zip(&pieces).unwrap()
    };
    for (name, text) in [
        ("Metadata/model_settings.config", "<config><object id=\"1\"><part id=\"1\" subtype=\"negative_part\"/></object></config>"),
        ("Metadata/Slic3r_PE_model.config", "<config><metadata type=\"volume\" key=\"volume_type\" value=\"ParameterModifier\"/></config>"),
        ("Metadata/Slic3r_PE_model.config", "<config><metadata type=\"volume\" key=\"modifier\" value=\"1\"/></config>"),
    ] {
        assert_eq!(refused("a.3mf", &with(name, text, "", "")), "cut-outs", "{text}");
    }
    let plain = "<config><part subtype=\"normal_part\"/></config>";
    let good = done(
        "a.3mf",
        &with(
            "Metadata/model_settings.config",
            plain,
            "<triangle ",
            "<triangle paint_color=\"4\" ",
        ),
    );
    assert!(says(&good.notes, "settings") && says(&good.notes, "paint"));
    let needs = "<model xmlns:b=\"http://schemas.microsoft.com/3dmanufacturing/beamlattice/2017/02\" requiredextensions=\"b\" ";
    assert_eq!(
        refused("a.3mf", &with("", "", "<model ", needs)),
        "extension"
    );
}
