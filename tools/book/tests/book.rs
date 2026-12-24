// SPDX-License-Identifier: AGPL-3.0-only
//! The program from a folder to finished books, and the processes it reads
//! in.
#![allow(clippy::unwrap_used, clippy::indexing_slicing)]

#[path = "../../../crates/capita-books/tests/samples/mod.rs"]
mod samples;

use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

fn folder(name: &str, files: &[(String, Vec<u8>)], list: &str) -> PathBuf {
    let base = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = std::fs::remove_dir_all(&base);
    for (name, bytes) in files {
        let path = base.join("files").join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, bytes).unwrap();
    }
    std::fs::write(base.join("books.toml"), list).unwrap();
    base
}

fn make(base: &Path) -> Output {
    Command::new(env!("CARGO_BIN_EXE_capita-book"))
        .arg("make")
        .args([
            base.join("files"),
            base.join("books.toml"),
            base.join("out"),
        ])
        .output()
        .unwrap()
}

/// The checker of the W3C, where it is installed; CI says it must be.
fn epubcheck(file: &Path) {
    match Command::new("epubcheck").arg(file).output() {
        Ok(out) => assert!(
            out.status.success(),
            "{}\n{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        ),
        Err(_) => {
            assert!(
                std::env::var_os("CAPITA_EPUBCHECK").is_none(),
                "epubcheck is missing"
            );
            println!("no epubcheck here: skipped");
        }
    }
}

#[test]
fn a_folder_becomes_books() {
    let base = folder("course", &samples::course(), samples::LIST);
    // a link out of the folder is not followed
    #[cfg(unix)]
    std::os::unix::fs::symlink("/etc/hostname", base.join("files/baking/lesson 99.txt")).unwrap();
    let out = make(&base);
    let told = String::from_utf8_lossy(&out.stdout).into_owned();
    assert!(
        out.status.success(),
        "{told}{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(told.contains("in no book:\n  notes.css"), "{told}");
    assert!(told.contains("left out, a link or something else: baking/lesson 99.txt"));
    let whole = std::fs::read_to_string(base.join("out/capita-book-report.txt")).unwrap();
    assert!(whole.contains("notes.css") && whole.contains("lesson 99"));
    for name in ["first-steps", "all-lessons"] {
        let of = |end: &str| base.join("out").join(name).join(format!("{name}{end}"));
        for end in ["-a4.pdf", "-letter.pdf"] {
            assert!(std::fs::read(of(end)).unwrap().starts_with(b"%PDF-"));
        }
        assert!(base.join("out").join(name).join("report.txt").is_file());
        epubcheck(&of(".epub"));
    }
}

/// One harmful file is named in the report; the others make the book.
#[test]
fn a_bad_file_does_not_stop_the_book() {
    let mut files = samples::course();
    files.push(("baking/lesson 11.docx".into(), samples::docx(true)));
    files.push(("baking/lesson 12.pdf".into(), b"%PDF-1.7 nothing".to_vec()));
    let base = folder("bad", &files, samples::LIST);
    let out = make(&base);
    let told = String::from_utf8_lossy(&out.stdout).into_owned();
    assert_eq!(out.status.code(), Some(2), "{told}");
    assert!(
        told.contains("lesson 11.docx: NOT IN THE BOOK: it carries macros"),
        "{told}"
    );
    assert!(told.contains("lesson 12.pdf: NOT IN THE BOOK"), "{told}");
    epubcheck(&base.join("out/all-lessons/all-lessons.epub"));
}

/// Names and addresses cannot write on the seller's screen as they like,
/// and books made before are no material for new ones.
#[test]
fn reports_are_plain_and_books_no_material() {
    let page = "# One\n\nWords.\n\n<img src=\"%1b]0;evil%07%0aFAKE LINE%e2%80%ae.png\">\n";
    let list = "author=\"A\"\nlanguage=\"en\"\n[[book]]\ntitle=\"T\"\nchapters=[\"*\"]";
    let base = folder("plain", &[("a.md".into(), page.into())], list);
    let files = base.join("files");
    std::fs::copy(base.join("books.toml"), files.join("books.toml")).unwrap();
    for _ in 0..2 {
        let out = Command::new(env!("CARGO_BIN_EXE_capita-book"))
            .arg("make")
            .args([&files, &files.join("books.toml"), &files.join("out")])
            .output()
            .unwrap();
        let told = String::from_utf8(out.stdout).unwrap();
        assert!(out.status.success(), "{told}");
        assert!(
            told.contains("1 chapters") && told.contains("FAKE LINE"),
            "{told}"
        );
        assert!(!told.lines().any(|l| l.starts_with("FAKE")), "{told}");
        assert!(!told.contains(['\u{1b}', '\u{7}', '\u{202e}']), "{told}");
    }
    let itself = Command::new(env!("CARGO_BIN_EXE_capita-book"))
        .arg("make")
        .args([&files, &files.join("books.toml"), &files])
        .output()
        .unwrap();
    assert!(!itself.status.success());
}

/// The kernel says what the reading process may do.
#[cfg(target_os = "linux")]
#[test]
fn the_reading_process_is_shut_in() {
    let mut child = Command::new(env!("CARGO_BIN_EXE_capita-book"))
        .arg("work-on-one-thing")
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .spawn()
        .unwrap();
    let place = format!("/proc/{}/limits", child.id());
    let shut = |limits: &str| {
        let most = |what: &str| {
            let line = limits.lines().find_map(|l| l.strip_prefix(what));
            line.and_then(|l| l.split_whitespace().nth(1).map(str::to_owned))
        };
        [
            "Max open files",
            "Max file size",
            "Max core file size",
            "Max address space",
        ]
        .map(most)
    };
    let wanted = ["3", "0", "0", "4294967296"].map(|n| Some(n.to_owned()));
    let mut seen = Default::default();
    for _ in 0..500 {
        seen = shut(&std::fs::read_to_string(&place).unwrap());
        if seen == wanted {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    child.kill().unwrap();
    child.wait().unwrap();
    assert_eq!(seen, wanted);
}

/// The reading process answers nonsense with an end, not with a wait.
#[test]
fn the_reading_process_ends() {
    let mut child = Command::new(env!("CARGO_BIN_EXE_capita-book"))
        .arg("work-on-one-thing")
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let mut to = child.stdin.take().unwrap();
    let _ = std::io::Write::write_all(&mut to, &[0xff; 64]);
    drop(to);
    assert!(!child.wait().unwrap().success());
}
