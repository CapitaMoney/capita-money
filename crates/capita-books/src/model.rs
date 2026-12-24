// Capita Money – capita-books
// Copyright (C) 2026 Capita Money contributors
// SPDX-License-Identifier: AGPL-3.0-only

//! What a book is made of, whatever its files were.
//!
//! Every reader turns its file into these few pieces, both writers know
//! nothing else. So nothing of a stranger's file gets into a book except
//! words, their simple dress and pictures drawn anew: no script, no macro,
//! no hidden note, no address that loads by itself.

use serde::{Deserialize, Serialize};

/// Words that look alike.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Run {
    /// The words.
    pub text: String,
    /// How they look and where they lead.
    #[serde(flatten)]
    pub dress: Dress,
    /// A footnote that hangs here instead of words.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub note: Vec<Run>,
}

/// How words look and where they lead.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Dress {
    /// Heavy.
    pub bold: bool,
    /// Slanted.
    pub italic: bool,
    /// Typewriter.
    pub code: bool,
    /// Small and high: 1st.
    pub raised: bool,
    /// Small and low: H₂O.
    pub lowered: bool,
    /// Where a tap leads: `https://…`, or `#3` for the chapter with that
    /// number. Before the book is put together also the name of a file.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub to: Option<String>,
}

/// One piece of a chapter.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "is", rename_all = "kebab-case")]
pub enum Block {
    /// A heading inside a chapter: 2 is the greatest (1 is the chapter's).
    Heading {
        /// 2 to 6.
        level: u8,
        /// Its words.
        runs: Vec<Run>,
    },
    /// A paragraph; `\n` in it is a new line.
    Paragraph {
        /// Its words.
        runs: Vec<Run>,
    },
    /// A list.
    List {
        /// The first number; `None` for dots.
        from: Option<u32>,
        /// Its items.
        items: Vec<Vec<Block>>,
    },
    /// Somebody else's words.
    Quote {
        /// What is quoted.
        blocks: Vec<Block>,
    },
    /// Text whose spaces count.
    Code {
        /// The text.
        text: String,
    },
    /// A table; every row has as many cells as the first.
    Table {
        /// The first row names the columns.
        header: bool,
        /// Rows of cells.
        rows: Vec<Vec<Vec<Run>>>,
    },
    /// A picture in the text.
    Picture {
        /// Which.
        picture: Shown,
        /// What it shows, for those who cannot see it.
        alt: String,
    },
    /// A page that stays as it looked: a scan.
    Page {
        /// Its picture.
        picture: Shown,
        /// What it is.
        alt: String,
    },
    /// A line between two parts.
    Rule,
}

/// Which picture is shown.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Shown {
    /// The picture with this place in the list that comes with the text.
    Here(usize),
    /// Another file of the seller, by its name.
    File(String),
}

/// A picture drawn anew: size, colours and nothing else.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Picture {
    /// The file; carried apart from the text.
    #[serde(skip)]
    pub bytes: Vec<u8>,
    /// PNG; else JPEG.
    pub png: bool,
    /// Dots across.
    pub width: u32,
    /// Dots down.
    pub height: u32,
}

/// What one file gives.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Part {
    /// The title it gives itself.
    pub title: Option<String>,
    /// The title is the first line of a plain text, perhaps "Dear Anna!":
    /// it must not get lost if the seller names the chapter otherwise.
    #[serde(default)]
    pub title_is_line: bool,
    /// Its text.
    pub blocks: Vec<Block>,
    /// The pictures inside it.
    pub pictures: Vec<Picture>,
    /// What the seller should know.
    pub findings: Vec<Finding>,
}

/// A chapter.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Chapter {
    /// Its title.
    pub title: String,
    /// Its text.
    pub blocks: Vec<Block>,
}

/// A book, ready to be written.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Book {
    /// Its title.
    pub title: String,
    /// A second line, or empty.
    pub subtitle: String,
    /// Who wrote it.
    pub author: String,
    /// The language, as in `de` or `pt-BR`.
    pub language: String,
    /// A line at the foot of the title page: edition, rights. Or empty.
    pub imprint: String,
    /// The day of this edition, `2026-12-24`.
    pub date: String,
    /// The word over the table of contents.
    pub contents: String,
    /// Written from right to left.
    pub from_right: bool,
    /// Place of the cover in `pictures`.
    pub cover: Option<usize>,
    /// The chapters in the seller's order.
    pub chapters: Vec<Chapter>,
    /// All pictures.
    pub pictures: Vec<Picture>,
}

/// What a seller should know about a file. The words are for the command
/// line; a screen translates the kind.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "is", rename_all = "kebab-case")]
pub enum Finding {
    /// The file is not in the book.
    LeftOut {
        /// Why.
        why: String,
    },
    /// Pages without readable text are in the book as pictures.
    PagesAsPictures {
        /// Their numbers.
        pages: Vec<u32>,
        /// Pages of the file.
        of: u32,
    },
    /// Text was taken from pages; how these were laid out is gone.
    TextFromPages {
        /// Number of pages.
        pages: u32,
    },
    /// Drawings made of lines on these pages were not taken over.
    DrawingsMissing {
        /// Their numbers.
        pages: Vec<u32>,
    },
    /// A picture is missing.
    PictureMissing {
        /// Its name or address.
        name: String,
        /// Why.
        why: String,
    },
    /// Links lead to these places outside the book.
    LinksOutside {
        /// Their hosts.
        hosts: Vec<String>,
    },
    /// Formulas became plain text.
    FormulasAsText {
        /// How many.
        count: u32,
    },
    /// Something in the file has no place in the book.
    NotTaken {
        /// What it is.
        what: Lost,
        /// The pages it stands on, if the file has any.
        pages: Vec<u32>,
    },
    /// Lines that repeat in the margin of the pages stand there only once.
    HeadsLeftOut {
        /// Some of them.
        lines: Vec<String>,
    },
    /// So many more pictures are missing.
    MoreMissing {
        /// How many.
        count: u32,
    },
}

/// What a book has no place for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Lost {
    /// A drawing or a diagram.
    Drawing,
    /// Letters nobody can tell.
    Letters,
    /// Words that run up or down the page.
    Sideways,
    /// Pictures smaller than a hundredth of the page, or too many of them.
    SmallPictures,
    /// Another document that the file only points to.
    Inside,
}

impl std::fmt::Display for Finding {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let list = |pages: &[u32]| {
            pages
                .iter()
                .map(u32::to_string)
                .collect::<Vec<_>>()
                .join(", ")
        };
        match self {
            Self::LeftOut { why } => write!(f, "NOT IN THE BOOK: {why}"),
            Self::PagesAsPictures { pages, of } => write!(
                f,
                "{} of {of} pages have no readable text and stay pictures: page {}",
                pages.len(),
                list(pages)
            ),
            Self::TextFromPages { pages } => write!(
                f,
                "text taken from its pages ({pages}), without their layout – read it once; `pages = true` in the list keeps the pages as they look"
            ),
            Self::DrawingsMissing { pages } => write!(
                f,
                "drawings were not taken over: page {}; `pages = true` in the list keeps the pages as they look",
                list(pages)
            ),
            Self::PictureMissing { name, why } => write!(f, "picture missing: {name}: {why}"),
            Self::LinksOutside { hosts } => {
                write!(f, "links lead outside the book: {}", hosts.join(", "))
            }
            Self::FormulasAsText { count } => {
                write!(f, "{count} formulas became plain text – check them")
            }
            Self::NotTaken { what, pages } => {
                let what = match what {
                    Lost::Drawing => "a drawing or diagram",
                    Lost::Letters => "letters without a meaning, often signs of a special font",
                    Lost::Sideways => "words that run up or down the page",
                    Lost::SmallPictures => "very small or very many pictures",
                    Lost::Inside => "another document inside this one",
                };
                write!(f, "not taken over: {what}")?;
                if pages.is_empty() {
                    Ok(())
                } else {
                    write!(f, ": page {}", list(pages))
                }
            }
            Self::HeadsLeftOut { lines } => write!(
                f,
                "written only once, for it repeats in the margin of the pages: {}",
                lines.join(" | ")
            ),
            Self::MoreMissing { count } => write!(f, "{count} more pictures are missing"),
        }
    }
}

impl Run {
    /// Words without any dress.
    #[must_use]
    pub fn plain(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            ..Self::default()
        }
    }
}

/// The words of `runs` alone.
#[must_use]
pub fn words(runs: &[Run]) -> String {
    let all: String = runs.iter().map(|r| r.text.as_str()).collect();
    all.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Hands over every word in `blocks`, one paragraph after the other: the
/// text, its notes, code and the words for pictures.
pub fn letters(blocks: &[Block], hear: &mut dyn FnMut(&str)) {
    fn said(runs: &[Run], hear: &mut dyn FnMut(&str)) {
        hear(&runs.iter().map(|r| r.text.as_str()).collect::<String>());
        for r in runs.iter().filter(|r| !r.note.is_empty()) {
            said(&r.note, hear);
        }
    }
    for block in blocks {
        match block {
            Block::Heading { runs, .. } | Block::Paragraph { runs } => said(runs, hear),
            Block::List { items, .. } => items.iter().for_each(|i| letters(i, hear)),
            Block::Quote { blocks } => letters(blocks, hear),
            Block::Table { rows, .. } => rows.iter().flatten().for_each(|c| said(c, hear)),
            Block::Code { text } => hear(text),
            Block::Picture { alt, .. } | Block::Page { alt, .. } => hear(alt),
            Block::Rule => {}
        }
    }
}

/// What one paragraph, cell or change of dress weighs, in letters: it takes
/// time and memory even if it is empty.
const PIECE: usize = 20;

/// How much `blocks` ask of whoever sets them: their letters, and something
/// for each piece.
#[must_use]
pub fn weight(blocks: &[Block]) -> usize {
    fn of(runs: &[Run]) -> usize {
        runs.iter().fold(PIECE, |sum, r| {
            let note = if r.note.is_empty() { 0 } else { of(&r.note) };
            sum.saturating_add(r.text.chars().count())
                .saturating_add(PIECE)
                .saturating_add(note)
        })
    }
    blocks.iter().fold(0, |sum: usize, block| {
        sum.saturating_add(match block {
            Block::Heading { runs, .. } | Block::Paragraph { runs } => of(runs),
            Block::List { items, .. } => items.iter().fold(PIECE, |n, i| {
                n.saturating_add(weight(i)).saturating_add(PIECE)
            }),
            Block::Quote { blocks } => weight(blocks).saturating_add(PIECE),
            Block::Table { rows, .. } => rows
                .iter()
                .flatten()
                .fold(PIECE, |n, cell| n.saturating_add(of(cell))),
            Block::Code { text }
            | Block::Picture { alt: text, .. }
            | Block::Page { alt: text, .. } => text.chars().count().saturating_add(PIECE),
            Block::Rule => PIECE,
        })
    })
}

/// Everything in `blocks` that can be changed in place: each list of words
/// and each picture.
pub fn visit(
    blocks: &mut [Block],
    words: &mut dyn FnMut(&mut Vec<Run>),
    picture: &mut dyn FnMut(&mut Shown),
) {
    for block in blocks {
        match block {
            Block::Heading { runs, .. } | Block::Paragraph { runs } => words(runs),
            Block::List { items, .. } => {
                for item in items {
                    visit(item, words, picture);
                }
            }
            Block::Quote { blocks } => visit(blocks, words, picture),
            Block::Table { rows, .. } => rows.iter_mut().flatten().for_each(&mut *words),
            Block::Picture { picture: p, .. } | Block::Page { picture: p, .. } => picture(p),
            Block::Code { .. } | Block::Rule => {}
        }
    }
}
