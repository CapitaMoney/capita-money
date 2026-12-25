// SPDX-License-Identifier: AGPL-3.0-only
//! Tables of plain text (CSV): flash cards, lists of words.
//!
//! A table program calculates what looks like a calculation, and some
//! calculations start programs or carry numbers away.

use crate::{quoted, Refusal};

/// Most cells.
const CELLS: usize = 2_000_000;

/// Cells row by row; quotes as RFC 4180 has them.
fn cells(text: &str, between: char) -> Result<Vec<Vec<String>>, Refusal> {
    let mut rows = Vec::new();
    let mut row: Vec<String> = Vec::new();
    let mut cell = String::new();
    let mut signs = text.chars().peekable();
    let (mut in_quotes, mut cells) = (false, 0usize);
    // the cell began with a quote and it was closed
    let mut closed = false;
    while let Some(c) = signs.next() {
        if in_quotes {
            match c {
                '"' if signs.peek() == Some(&'"') => {
                    signs.next();
                    cell.push('"');
                }
                '"' => (in_quotes, closed) = (false, true),
                c => cell.push(c),
            }
            continue;
        }
        match c {
            '"' if cell.is_empty() && !closed => in_quotes = true,
            c if c == between || c == '\n' || c == '\r' => {
                row.push(std::mem::take(&mut cell));
                closed = false;
                cells = cells.saturating_add(1);
                if cells > CELLS {
                    return Err(Refusal::too_much("cells"));
                }
                if c != between {
                    if c == '\r' && signs.peek() == Some(&'\n') {
                        signs.next();
                    }
                    rows.push(std::mem::take(&mut row));
                }
            }
            c => cell.push(c),
        }
    }
    if in_quotes {
        return Err(Refusal::damaged("a quote that never ends"));
    }
    if !cell.is_empty() || !row.is_empty() || closed {
        row.push(cell);
        rows.push(row);
    }
    rows.retain(|r| r.iter().any(|c| !c.trim().is_empty()));
    Ok(rows)
}

/// `true` if a table program would calculate the cell instead of showing it.
fn calculates(cell: &str) -> bool {
    // programs pass over empty signs before they look
    let bare = cell.trim_start_matches(|c: char| c.is_whitespace() || c.is_control());
    let Some(first) = bare.chars().next() else {
        return false;
    };
    match first {
        '=' | '\u{ff1d}' => true,
        '@' | '+' | '-' | '\u{ff20}' | '\u{ff0b}' | '\u{ff0d}' => {
            bare.contains(['|', '!']) || calls(bare)
        }
        _ => false,
    }
}

/// `true` if a word stands before a bracket: a function. „-e (m.)" and
/// „+ (plus)" are none.
fn calls(cell: &str) -> bool {
    cell.match_indices('(').any(|(at, _)| {
        let before = cell.get(..at).unwrap_or_default().trim_end();
        let word = before
            .chars()
            .rev()
            .take_while(|c| c.is_alphanumeric() || matches!(c, '.' | '_'));
        word.count() > 1
    })
}

/// The same, also if the program parts cells with another sign than this
/// file does: Excel in German takes `;`, and a quote in the middle of a cell
/// means nothing to it.
fn calculates_anywhere(cell: &str) -> bool {
    cell.split([',', ';', '\t', '|', ':', '\n', '\r'])
        .any(|part| calculates(part.trim_start_matches(['"', ' '])))
        || calculates(cell)
}

/// The sign between the cells: the one that parts the first lines most evenly.
fn between(text: &str) -> char {
    let lines: Vec<&str> = text.lines().filter(|l| !l.is_empty()).take(20).collect();
    let score = |sign: char| {
        let each = lines.iter().map(|l| l.matches(sign).count());
        (each.clone().min().unwrap_or(0), each.sum::<usize>())
    };
    [',', ';', '\t']
        .into_iter()
        .max_by_key(|s| score(*s))
        .unwrap_or(',')
}

/// The letters of a plain text: UTF-8, or UTF-16 with its mark.
///
/// # Errors
/// Letters in an old form.
pub fn letters(bytes: &[u8]) -> Result<String, Refusal> {
    let two = |of: fn([u8; 2]) -> u16| {
        let units: Vec<u16> = bytes
            .get(2..)
            .unwrap_or_default()
            .chunks_exact(2)
            .filter_map(|p| p.try_into().ok().map(of))
            .collect();
        String::from_utf16(&units).map_err(Refusal::damaged)
    };
    if bytes.starts_with(&[0xff, 0xfe]) {
        return two(u16::from_le_bytes);
    }
    if bytes.starts_with(&[0xfe, 0xff]) {
        return two(u16::from_be_bytes);
    }
    let bytes = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes);
    std::str::from_utf8(bytes).map(str::to_owned).map_err(|_| {
        Refusal::new(
            "letters",
            "its letters are in an old form; save it as CSV in UTF-8",
        )
    })
}

/// The rows of a table of plain text. None of its cells is calculated by a
/// table program.
///
/// # Errors
/// Letters in an old form, too many cells, a cell that calculates.
pub fn rows(bytes: &[u8]) -> Result<Vec<Vec<String>>, Refusal> {
    let text = letters(bytes)?;
    // Excel's own first line names any sign that parts the cells; then a
    // cell would begin where nobody looks
    let first = text.trim_start_matches(|c: char| !c.is_alphanumeric());
    if first
        .get(..4)
        .is_some_and(|w| w.eq_ignore_ascii_case("sep="))
    {
        return Err(Refusal::new(
            "calculates",
            "its first line (sep=) is meant for Excel alone; take the line out",
        ));
    }
    let rows = cells(&text, between(&text))?;
    for (n, row) in rows.iter().enumerate() {
        for (m, cell) in row.iter().enumerate() {
            if calculates_anywhere(cell) {
                return Err(Refusal::new(
                    "calculates",
                    format!(
                        "row {}, cell {} would be calculated by a table program: {}. Plain text begins with a letter; for a table that calculates, save it as ODS or XLSX",
                        n.saturating_add(1),
                        m.saturating_add(1),
                        quoted(cell)
                    ),
                ));
            }
        }
    }
    Ok(rows)
}
