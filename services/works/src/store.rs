// SPDX-License-Identifier: AGPL-3.0-only
//! The prints of every work ever compared here: one JSON object per line,
//! appended and synced. No file, no title; whose it is the ledger knows. A
//! later line about the same file of the same seller replaces the earlier.

use std::collections::BTreeMap;
use std::fs::{File, OpenOptions};
use std::io::{BufRead, BufReader, Seek, SeekFrom, Write};
use std::path::Path;
use std::sync::Arc;

use capita_core::types::{AccountId, Duration, Timestamp};
use capita_goods::fingerprint::ContentHash;
use capita_goods::registry::Work;
use capita_prints::Prints;
use serde::{Deserialize, Serialize};

use crate::outside::Hit;

/// One line: a work as it was offered.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Line {
    /// Who offered it.
    pub seller: AccountId,
    /// When.
    pub offered: Timestamp,
    /// When it was compared.
    pub compared: Timestamp,
    /// Its prints.
    pub prints: Prints,
    /// Whether it was found alike: then it comes into the registry only if
    /// a person says so, and until then nobody is held for it.
    #[serde(default)]
    pub held: bool,
    /// What it is like in collections of others, for whoever has to look at
    /// it later (ADR 0162).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub outside: Vec<Hit>,
}

/// The prints, in memory and in a file.
#[derive(Debug)]
pub struct Store {
    lines: Vec<Arc<Line>>,
    /// Where the last line about a file of a seller stands.
    last: BTreeMap<(AccountId, ContentHash), usize>,
    file: Option<File>,
    /// Bytes of the file that are whole lines.
    whole: u64,
}

impl Store {
    /// Without a file: tests.
    #[must_use]
    pub const fn in_memory() -> Self {
        Self {
            lines: Vec::new(),
            last: BTreeMap::new(),
            file: None,
            whole: 0,
        }
    }

    /// Opens the file, creating it if there is none. A last line cut off by
    /// a power cut is dropped: its finding never left the house. Any other
    /// line that cannot be read is an error.
    ///
    /// # Errors
    /// If the file cannot be used.
    pub fn open(path: &Path) -> Result<Self, String> {
        let problem = |e: std::io::Error| format!("{}: {e}", path.display());
        let mut file = OpenOptions::new()
            .create(true)
            .read(true)
            .append(true)
            .open(path)
            .map_err(problem)?;
        let mut lines: Vec<Arc<Line>> = Vec::new();
        let mut whole = 0_u64;
        let mut reader = BufReader::new(&file);
        let mut line = Vec::new();
        loop {
            line.clear();
            let read = reader.read_until(b'\n', &mut line).map_err(problem)?;
            if read == 0 || line.last() != Some(&b'\n') {
                break;
            }
            lines
                .push(Arc::new(serde_json::from_slice(&line).map_err(|e| {
                    format!("{}, byte {whole}: {e}", path.display())
                })?));
            whole = whole.saturating_add(u64::try_from(read).unwrap_or(0));
        }
        file.set_len(whole)
            .and_then(|()| file.seek(SeekFrom::End(0)))
            .map_err(problem)?;
        let keys = lines.iter().enumerate();
        Ok(Self {
            last: keys.map(|(at, l)| ((l.seller, l.item()), at)).collect(),
            lines,
            file: Some(file),
            whole,
        })
    }

    /// Every work compared, in the order it was written; see
    /// [`Self::last`].
    #[must_use]
    pub fn lines(&self) -> &[Arc<Line>] {
        &self.lines
    }

    /// The last line about this file of this seller.
    #[must_use]
    pub fn last(&self, seller: &AccountId, item: &ContentHash) -> Option<&Arc<Line>> {
        self.last
            .get(&(*seller, *item))
            .and_then(|at| self.lines.get(*at))
    }

    /// The last line about each file of this seller.
    pub fn of(&self, seller: AccountId) -> impl Iterator<Item = &Arc<Line>> {
        let from = (seller, ContentHash([0; 32]));
        let to = (seller, ContentHash([0xff; 32]));
        let places = self.last.range(from..=to);
        places.filter_map(|(_, at)| self.lines.get(*at))
    }

    /// Remembers a work, unless the last line about it says the same and is
    /// not older than `fresh`.
    ///
    /// # Errors
    /// If it cannot be written.
    pub fn remember(&mut self, line: Line, fresh: Duration) -> Result<(), String> {
        let known = self.last(&line.seller, &line.item()).is_some_and(|l| {
            let until = l.compared.checked_add(fresh);
            l.held == line.held
                && l.outside == line.outside
                && (l.held || until.is_ok_and(|until| line.compared < until))
        });
        if known {
            return Ok(());
        }
        if let Some(file) = &mut self.file {
            let mut text = serde_json::to_vec(&line).map_err(|e| e.to_string())?;
            text.push(b'\n');
            if let Err(e) = file.write_all(&text).and_then(|()| file.sync_data()) {
                // A full disk: no half line may stand before the next one.
                let _ = file.set_len(self.whole);
                return Err(e.to_string());
            }
            self.whole = self
                .whole
                .saturating_add(u64::try_from(text.len()).unwrap_or(0));
        }
        self.last
            .insert((line.seller, line.item()), self.lines.len());
        self.lines.push(Arc::new(line));
        Ok(())
    }
}

impl Line {
    /// The work as somebody's, since a day.
    #[must_use]
    pub fn work(&self, seller: AccountId, registered: Timestamp, stolen: bool) -> Work<Prints> {
        Work {
            print: self.prints.clone(),
            seller,
            registered,
            stolen,
        }
    }

    /// The hash of its file.
    #[must_use]
    pub const fn item(&self) -> ContentHash {
        self.prints.hash
    }
}
