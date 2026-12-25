// SPDX-License-Identifier: AGPL-3.0-only
//! The program from a folder to finished goods, each file read in a process
//! of its own. Where ffmpeg is installed, its films are tried as well.
#![allow(clippy::unwrap_used, clippy::arithmetic_side_effects)]

#[path = "../../../crates/capita-safe/tests/samples/mod.rs"]
mod samples;

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

fn folder(name: &str, files: &[(&str, Vec<u8>)]) -> PathBuf {
    let base = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = std::fs::remove_dir_all(&base);
    for (name, bytes) in files {
        let path = base.join("in").join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, bytes).unwrap();
    }
    base
}

fn run(args: &[&str], base: &Path) -> (Output, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_capita-files"))
        .args(args)
        .current_dir(base)
        .output()
        .unwrap();
    let told = String::from_utf8(out.stdout.clone()).unwrap();
    (out, told)
}

fn png() -> Vec<u8> {
    let picture = image::RgbImage::from_fn(1_500, 1_000, |x, y| {
        image::Rgb([
            (x % 256).try_into().unwrap(),
            (y % 256).try_into().unwrap(),
            9,
        ])
    });
    let mut out = std::io::Cursor::new(Vec::new());
    picture.write_to(&mut out, image::ImageFormat::Png).unwrap();
    out.into_inner()
}

#[test]
fn a_folder_becomes_goods() {
    let srt = b"1\n00:00:00,100 --> 00:00:00,900\nHello\n".to_vec();
    let base = folder(
        "goods",
        &[
            ("lesson 1.mov", samples::film(&samples::Shape::default())),
            ("lesson 1.en.srt", srt.clone()),
            ("deeper/picture.png", png()),
            ("deeper/lesson 1.odt", samples::packed(&samples::odt(""))),
            ("cards.csv", b"a,b\n".to_vec()),
        ],
    );
    let (out, told) = run(&["make", "in", "out"], &base);
    assert!(out.status.success(), "{told}");
    for file in [
        "lesson-1-2/lesson-1-2.mp4",
        "lesson-1-2/lesson-1-2.en.vtt",
        "lesson-1/lesson-1.odt",
        "picture/picture.png",
        "picture/picture-1080.png",
        "picture/picture-preview.jpg",
        "cards/cards.csv",
    ] {
        assert!(base.join("out").join(file).is_file(), "{file}\n{told}");
    }
    let report = std::fs::read_to_string(base.join("out/report.txt")).unwrap();
    assert_eq!(report, told);

    // looking writes nothing; what is refused is said and counts
    std::fs::write(base.join("in/a.exe"), b"MZ").unwrap();
    std::fs::write(base.join("in/alone.en.srt"), srt).unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink("/etc/hostname", base.join("in/link.csv")).unwrap();
    std::fs::remove_dir_all(base.join("out")).unwrap();
    let (out, told) = run(&["look", "in"], &base);
    assert_eq!(out.status.code(), Some(1));
    assert!(
        told.contains("a.exe\n  NOT TAKEN: it is a program"),
        "{told}"
    );
    assert!(told.contains("subtitles go with their film"), "{told}");
    assert!(!base.join("out").exists());
    #[cfg(unix)]
    assert!(told.contains("left out, a link or something else: link.csv"));

    // never into the folder with the files
    let (out, _) = run(&["make", "in", "in"], &base);
    assert_eq!(out.status.code(), Some(2));
}

/// Films and sound as other programs write them.
#[test]
fn films_of_ffmpeg() {
    let base = folder("ffmpeg", &[("x", Vec::new())]);
    std::fs::remove_file(base.join("in/x")).unwrap();
    let ffmpeg = |args: &str| {
        Command::new("ffmpeg")
            .args(["-v", "error", "-y"])
            .args(args.split(' '))
            .current_dir(&base)
            .output()
    };
    let film = "-f lavfi -i testsrc2=s=320x240:r=25:d=6 -f lavfi -i sine=440:d=6 -c:v libx264 -preset ultrafast -bf 2 -g 25 -pix_fmt yuv420p -c:a aac -metadata location=+48.1+11.5/ in/film.mov";
    match ffmpeg(film) {
        Ok(out) if out.status.success() => {}
        _ => {
            println!("no ffmpeg with H.264 here: skipped");
            return;
        }
    }
    // cut at a place that is no whole picture: an edit list
    ffmpeg("-ss 2.4 -i in/film.mov -t 2 -c copy in/cut.mp4").unwrap();
    ffmpeg("-i in/film.mov -vn -c copy in/voice.m4a").unwrap();
    ffmpeg("-i in/film.mov -vn -b:a 96k in/song.mp3").unwrap();
    ffmpeg("-i in/film.mov -vn in/song.flac").unwrap();
    let (out, told) = run(&["make", "in", "out"], &base);
    assert!(out.status.success(), "{told}");
    // every picture and all sound is the same, at the same time
    for (from, to) in [
        ("in/film.mov", "out/film/film.mp4"),
        ("in/cut.mp4", "out/cut/cut.mp4"),
        ("in/voice.m4a", "out/voice/voice.m4a"),
    ] {
        let seen = |file: &str| {
            let sums = ffmpeg(&format!("-i {file} -map 0:v? -map 0:a -f framemd5 -")).unwrap();
            assert!(
                sums.stderr.is_empty(),
                "{file}: {:?}",
                String::from_utf8(sums.stderr)
            );
            let sums = String::from_utf8(sums.stdout).unwrap();
            let rows = sums.lines().filter(|l| !l.starts_with('#'));
            rows.map(|r| {
                let mut row: Vec<&str> = r.split(',').map(str::trim).collect();
                // noise in AAC is dice that begin with the first piece ever
                // read; what was cut away is not read any more
                if file.contains("cut") && row.first() == Some(&"1") {
                    row.pop();
                }
                row.join(" ")
            })
            .collect::<Vec<_>>()
        };
        let (from, to) = (seen(from), seen(to));
        assert!(from.len() > 40);
        assert_eq!(from, to);
    }
}

#[test]
fn a_book_to_hear() {
    let tone = |n: u32| {
        let samples = (0..22_050 * 3u32).flat_map(|i| {
            let high = (i / (20 + n)).is_multiple_of(2);
            (if high { 6_000i16 } else { -6_000 }).to_le_bytes()
        });
        let data: Vec<u8> = samples.collect();
        let mut out = b"RIFF".to_vec();
        let long = u32::try_from(data.len()).unwrap();
        out.extend((36 + long).to_le_bytes());
        out.extend(b"WAVEfmt \x10\0\0\0\x01\0\x01\0");
        out.extend(22_050u32.to_le_bytes());
        out.extend(44_100u32.to_le_bytes());
        out.extend(b"\x02\0\x10\0data");
        out.extend(long.to_le_bytes());
        out.extend(data);
        out
    };
    let base = folder(
        "hear",
        &[
            ("01 Beginning.wav", tone(1)),
            ("02 End.wav", tone(9)),
            ("notes.txt", b"x".to_vec()),
        ],
    );
    let (out, told) = run(&["audiobook", "in", "out", "--title", "My book"], &base);
    assert!(out.status.success(), "{told}");
    let book = std::fs::read(base.join("out/My-book/My-book.mp3")).unwrap();
    let holds = |what: &[u8]| book.windows(what.len()).any(|w| w == what);
    let title: Vec<u8> = "Beginning"
        .encode_utf16()
        .flat_map(u16::to_le_bytes)
        .collect();
    assert!(holds(&title) && holds(b"CHAP"), "{told}");
    assert!(told.contains("no sound, left out: notes.txt"), "{told}");
}
