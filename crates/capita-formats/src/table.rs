// Capita Money – capita-formats
// Copyright (C) 2026 Capita Money contributors
// SPDX-License-Identifier: AGPL-3.0-only
//! Lists as plain text (CSV): flash cards, word lists, quizzes.
//!
//! A CSV is only letters, but a table program calculates what begins with
//! `=`, and a calculation can start programs or send the table away. So a
//! cell that would be calculated is refused; numbers with a sign are fine.

use crate::{many, Good, Kind, Made, Role, Said};

/// Makes a table of plain text ready: UTF-8, commas, quotes where needed.
pub(crate) fn make(bytes: &[u8]) -> Result<Good, Said> {
    let rows = capita_safe::table::rows(bytes)?;
    if rows.is_empty() {
        return Err(Said::new("empty", "it is empty"));
    }
    let mut out = String::new();
    let mut widest = 0;
    for row in &rows {
        widest = widest.max(row.len());
        for (m, cell) in row.iter().enumerate() {
            if m > 0 {
                out.push(',');
            }
            let clean = cell
                .chars()
                .filter(|c| !c.is_control() || matches!(c, '\n' | '\t'));
            if cell.contains([',', '"', '\n', '\r', ';', '\t']) || cell.trim() != cell {
                out.push('"');
                for c in clean {
                    if c == '"' {
                        out.push('"');
                    }
                    out.push(c);
                }
                out.push('"');
            } else {
                out.extend(clean);
            }
        }
        out.push_str("\r\n");
    }
    let mut good = Good::new(Kind::Practical);
    good.fact(
        "rows",
        format!("{}, {}", many(rows.len(), "row"), many(widest, "column")),
    );
    if rows.iter().any(|r| r.len() != widest) {
        good.note("uneven", "not every row has the same number of cells");
    }
    // the mark at the beginning tells Excel that the letters are UTF-8
    let bytes = [b"\xef\xbb\xbf", out.as_bytes()].concat();
    good.files
        .push(Made::new(Role::Work, "csv", "text/csv", bytes));
    Ok(good)
}
