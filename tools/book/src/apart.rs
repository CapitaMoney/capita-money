// SPDX-License-Identifier: AGPL-3.0-only
//! Files of strangers are read in a process of their own (as in
//! `services/works`): it gets one file through a pipe, may open nothing
//! else, neither disk nor network, and has a limit of time and memory. A
//! file made to harm ends that process and is named; the others go on.

use std::io::{Read, Write};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use capita_books::bind::Read as ReadPart;
use capita_books::model::{Book, Part};
use capita_books::{epub, print, read, Paper};
use serde::{Deserialize, Serialize};

/// The argument that makes the program the working process.
pub const WORK: &str = "work-on-one-thing";
/// Longest one file is read.
const READING: Duration = Duration::from_secs(120);
/// Longest a book is set.
const MAKING: Duration = Duration::from_secs(900);
/// Most memory the process may ask for.
#[cfg(unix)]
const MEMORY: u64 = 4 * 1024 * 1024 * 1024;
/// Most one message may hold.
const MESSAGE: u64 = 2 * 1024 * 1024 * 1024;

/// What the working process is asked to do.
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
enum Task {
    /// Read the file that comes along.
    Read { name: String, pages: bool },
    /// Make the e-book; its pictures come along.
    Epub { book: Book },
    /// Make the PDF; its pictures come along, then the fonts.
    Pdf { book: Book, paper: Paper },
}

/// What it answers.
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
enum Answer {
    /// The part; its pictures come along.
    Part(Part),
    /// The file comes along; letters no font had.
    Made(String),
    /// Why not.
    Failed(String),
}

/// A message: its text and the files that come along, each with its length.
fn send(to: &mut dyn Write, text: &impl Serialize, files: &[&[u8]]) -> std::io::Result<()> {
    let text = serde_json::to_vec(text)?;
    for piece in std::iter::once(text.as_slice()).chain(files.iter().copied()) {
        let len = u64::try_from(piece.len()).unwrap_or(u64::MAX);
        to.write_all(&len.to_be_bytes())?;
        to.write_all(piece)?;
    }
    to.flush()
}

/// The pieces of a message; `None` if it is cut off or too large.
fn take(from: &mut dyn Read) -> Option<Vec<Vec<u8>>> {
    let mut out = Vec::new();
    let mut all = 0u64;
    loop {
        let mut len = [0u8; 8];
        match from.read(&mut len[..1]).ok()? {
            0 => return Some(out),
            _ => from.read_exact(len.get_mut(1..)?).ok()?,
        }
        let len = u64::from_be_bytes(len);
        all = all.checked_add(len).filter(|a| *a <= MESSAGE)?;
        let mut piece = Vec::new();
        from.take(len).read_to_end(&mut piece).ok()?;
        if u64::try_from(piece.len()).ok()? != len {
            return None;
        }
        out.push(piece);
    }
}

/// The program that starts itself anew for each task.
pub struct Apart {
    /// The program: this one.
    pub program: PathBuf,
}

impl Apart {
    fn ask(&self, task: &Task, files: &[&[u8]], time: Duration) -> Result<Vec<Vec<u8>>, String> {
        let failed = |e: std::io::Error| format!("no process for it: {e}");
        let mut command = Command::new(&self.program);
        command.arg(WORK).env_clear();
        // Windows starts no program without it
        if let Some(root) = std::env::var_os("SystemRoot") {
            command.env("SystemRoot", root);
        }
        let mut child = command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(failed)?;
        let (stdin, stdout) = (child.stdin.take(), child.stdout.take());
        std::thread::scope(|threads| {
            // Fed and heard at once, or both sides would wait for each other.
            threads.spawn(move || {
                // a process that stops early closes the pipe; its answer counts
                let _ = stdin.map(|mut to| send(&mut to, task, files));
            });
            let hearing = threads.spawn(move || stdout.and_then(|mut from| take(&mut from)));
            let begun = Instant::now();
            let ended = loop {
                match child.try_wait().map_err(failed)? {
                    Some(status) => break status.success(),
                    None if begun.elapsed() > time => {
                        let _ = child.kill();
                        let _ = child.wait();
                        break false;
                    }
                    None => std::thread::sleep(Duration::from_millis(5)),
                }
            };
            let answer = hearing.join().ok().flatten();
            if !ended {
                return Err("it took too long or too much memory".into());
            }
            answer
                .filter(|a| !a.is_empty())
                .ok_or_else(|| "its reader gave no answer".into())
        })
    }

    /// Reads one file.
    pub fn read(&self, name: &str, bytes: &[u8], pages: bool) -> ReadPart {
        let name = name.to_owned();
        let answer = self.ask(&Task::Read { name, pages }, &[bytes], READING)?;
        let mut pieces = answer.into_iter();
        match said(pieces.next())? {
            Answer::Part(mut part) => {
                for p in &mut part.pictures {
                    p.bytes = pieces.next().ok_or("a picture got lost")?;
                }
                Ok(part)
            }
            Answer::Failed(why) => Err(why),
            Answer::Made(_) => Err("its reader gave a wrong answer".into()),
        }
    }

    /// Makes the e-book.
    pub fn epub(&self, book: &Book) -> Result<Vec<u8>, String> {
        let files: Vec<&[u8]> = book.pictures.iter().map(|p| p.bytes.as_slice()).collect();
        let book = book.clone();
        self.make(&Task::Epub { book }, &files)
            .map(|(file, _)| file)
    }

    /// Makes the PDF; says which letters no font had.
    pub fn pdf(
        &self,
        book: &Book,
        paper: Paper,
        fonts: &[Vec<u8>],
    ) -> Result<(Vec<u8>, String), String> {
        let files: Vec<&[u8]> = book
            .pictures
            .iter()
            .map(|p| p.bytes.as_slice())
            .chain(fonts.iter().map(Vec::as_slice))
            .collect();
        let book = book.clone();
        self.make(&Task::Pdf { book, paper }, &files)
    }

    fn make(&self, task: &Task, files: &[&[u8]]) -> Result<(Vec<u8>, String), String> {
        let mut pieces = self.ask(task, files, MAKING)?.into_iter();
        match said(pieces.next())? {
            Answer::Made(gone) => Ok((pieces.next().ok_or("the file got lost")?, gone)),
            Answer::Failed(why) => Err(why),
            Answer::Part(_) => Err("a wrong answer".into()),
        }
    }
}

fn said(piece: Option<Vec<u8>>) -> Result<Answer, String> {
    piece
        .and_then(|p| serde_json::from_slice(&p).ok())
        .ok_or_else(|| "its reader gave no answer".into())
}

/// Takes from this process what a stranger's file could misuse: from here
/// on it can open no file and no connection, and gets no more memory than a
/// book needs. Threads need neither.
#[cfg(unix)]
fn shut() -> Result<(), String> {
    use rustix::process::{setrlimit, Resource, Rlimit};
    let limit = |what, most| {
        let most = Rlimit {
            current: Some(most),
            maximum: Some(most),
        };
        setrlimit(what, most).map_err(|e| e.to_string())
    };
    limit(Resource::Nofile, 3)?;
    limit(Resource::Fsize, 0)?;
    limit(Resource::Core, 0)?;
    // macOS knows no such limit and says so
    let memory = limit(Resource::As, MEMORY);
    if cfg!(target_os = "macos") {
        Ok(())
    } else {
        memory
    }
}

#[cfg(not(unix))]
fn shut() -> Result<(), String> {
    Ok(())
}

/// The working process: one task in, one answer out.
///
/// # Errors
/// If it cannot limit itself, read or write.
pub fn work() -> Result<(), String> {
    shut()?;
    let mut pieces = take(&mut std::io::stdin().lock())
        .ok_or("no task")?
        .into_iter();
    let task: Task =
        serde_json::from_slice(&pieces.next().ok_or("no task")?).map_err(|e| e.to_string())?;
    let mut files: Vec<Vec<u8>> = pieces.collect();
    let mut with_pictures = |mut book: Book| {
        let rest = files.split_off(book.pictures.len().min(files.len()));
        for (p, bytes) in book.pictures.iter_mut().zip(files.drain(..)) {
            p.bytes = bytes;
        }
        (book, rest)
    };
    let mut out = std::io::stdout().lock();
    let made = |made: Result<(Vec<u8>, String), capita_books::MakeError>| match made {
        Ok((file, gone)) => (Answer::Made(gone), vec![file]),
        Err(why) => (Answer::Failed(why.0), Vec::new()),
    };
    let (answer, along) = match task {
        Task::Read { name, pages } => {
            let file = files.first().map(Vec::as_slice).unwrap_or_default();
            match read::read(&name, file, pages) {
                Ok(mut part) => {
                    let along = part
                        .pictures
                        .iter_mut()
                        .map(|p| std::mem::take(&mut p.bytes))
                        .collect();
                    (Answer::Part(part), along)
                }
                Err(why) => (Answer::Failed(why), Vec::new()),
            }
        }
        Task::Epub { book } => {
            let (book, _) = with_pictures(book);
            made(epub::epub(&book).map(|file| (file, String::new())))
        }
        Task::Pdf { book, paper } => {
            let (book, fonts) = with_pictures(book);
            made(print::pdf(&book, paper, &fonts))
        }
    };
    let along: Vec<&[u8]> = along.iter().map(Vec::as_slice).collect();
    send(&mut out, &answer, &along).map_err(|e| e.to_string())
}

#[cfg(all(test, unix))]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    /// A process that never answers is ended in time.
    #[test]
    fn nobody_waits_for_ever() {
        let program = std::env::temp_dir().join(format!("capita-book-{}", std::process::id()));
        std::fs::write(&program, "#!/bin/sh\nexec /bin/sleep 60\n").unwrap();
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o700)).unwrap();
        let apart = Apart {
            program: program.clone(),
        };
        let task = Task::Read {
            name: "x".into(),
            pages: false,
        };
        let begun = Instant::now();
        let answer = apart.ask(&task, &[b"x"], Duration::from_millis(300));
        std::fs::remove_file(program).unwrap();
        assert!(answer.unwrap_err().contains("too long"));
        assert!(begun.elapsed() < Duration::from_secs(20));
    }
}
