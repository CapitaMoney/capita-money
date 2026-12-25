// SPDX-License-Identifier: AGPL-3.0-only
//! What a book needs done in a process of its own (`capita-apart`): reading
//! one file, making the e-book, setting the PDF.

use std::time::Duration;

use capita_books::bind::Read as ReadPart;
use capita_books::model::{Book, Part};
use capita_books::{epub, print, read, Paper};
use serde::{Deserialize, Serialize};

/// Longest one file is read.
const READING: Duration = Duration::from_secs(120);
/// Longest a book is set.
const MAKING: Duration = Duration::from_secs(900);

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

/// The program that starts itself anew for each task.
pub struct Apart(pub capita_apart::Apart);

impl Apart {
    fn ask(&self, task: &Task, files: &[&[u8]], time: Duration) -> Result<Vec<Vec<u8>>, String> {
        let task = serde_json::to_vec(task).map_err(|e| e.to_string())?;
        let pieces: Vec<&[u8]> = std::iter::once(task.as_slice())
            .chain(files.iter().copied())
            .collect();
        self.0.ask(&pieces, time)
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

/// The working process: one task in, one answer out.
///
/// # Errors
/// If it cannot limit itself, read or write.
pub fn work() -> Result<(), String> {
    capita_apart::work(|pieces| {
        let (answer, along) = one(pieces).unwrap_or_else(|why| (Answer::Failed(why), Vec::new()));
        let answer = serde_json::to_vec(&answer).unwrap_or_default();
        std::iter::once(answer).chain(along).collect()
    })
}

fn one(pieces: Vec<Vec<u8>>) -> Result<(Answer, Vec<Vec<u8>>), String> {
    let mut pieces = pieces.into_iter();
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
    let made = |made: Result<(Vec<u8>, String), capita_books::MakeError>| match made {
        Ok((file, gone)) => (Answer::Made(gone), vec![file]),
        Err(why) => (Answer::Failed(why.0), Vec::new()),
    };
    Ok(match task {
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
    })
}
