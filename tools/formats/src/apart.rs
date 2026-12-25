// Capita Money – capita-files
// Copyright (C) 2026 Capita Money contributors
// SPDX-License-Identifier: AGPL-3.0-only
//! Each file is read in a process of its own (`capita-apart`): one made to
//! harm its reader harms a process that can open nothing.

use std::time::Duration;

use capita_formats::{audiobook, make, Beside, Good, Rules, Said};
use serde::{Deserialize, Serialize};

/// Longest one good is worked on: a long recording in WAV takes a while.
const TIME: Duration = Duration::from_secs(900);

/// What the working process is asked to do; the files come along.
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Task {
    /// Make one file ready; its subtitles come behind it.
    Make { name: String, beside: Beside },
    /// Make one audiobook of all files.
    Audiobook { titles: Vec<String>, beside: Beside },
}

/// The program that starts itself anew for each task.
pub struct Apart(pub capita_apart::Apart);

impl Apart {
    /// Works on one good in a process of its own.
    pub fn ask(&self, task: &Task, rules: &Rules, files: &[Vec<u8>]) -> Result<Good, Said> {
        let lost = |why: String| Said {
            code: "no-answer".into(),
            words: why,
        };
        let head = serde_json::to_vec(&(task, rules)).map_err(|e| lost(e.to_string()))?;
        let pieces: Vec<&[u8]> = std::iter::once(head.as_slice())
            .chain(files.iter().map(Vec::as_slice))
            .collect();
        let mut answer = self.0.ask(&pieces, TIME).map_err(lost)?.into_iter();
        let mut good: Good = answer
            .next()
            .and_then(|a| serde_json::from_slice::<Result<Good, Said>>(&a).ok())
            .ok_or_else(|| lost("its reader gave no answer".into()))??;
        // the process that read a stranger's file may be in its hands: what it
        // says becomes the name of a file here
        let named = good.files.iter().all(|f| {
            let plain = |t: &str, most: usize| {
                t.len() <= most && t.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
            };
            plain(&f.ending, 8) && plain(f.role.suffix().trim_start_matches('.'), 60)
        });
        if !named {
            return Err(lost("its reader gave a name that is none".into()));
        }
        for f in &mut good.files {
            f.bytes = answer
                .next()
                .ok_or_else(|| lost("a file got lost".into()))?;
        }
        Ok(good)
    }
}

/// The working process: one task in, one answer out.
///
/// # Errors
/// If it cannot limit itself, read or write.
pub fn work() -> Result<(), String> {
    capita_apart::work(|pieces| {
        let mut good = one(&pieces);
        let files: Vec<Vec<u8>> = good
            .iter_mut()
            .flat_map(|g| &mut g.files)
            .map(|f| std::mem::take(&mut f.bytes))
            .collect();
        let head = serde_json::to_vec(&good).unwrap_or_default();
        std::iter::once(head).chain(files).collect()
    })
}

fn one(pieces: &[Vec<u8>]) -> Result<Good, Said> {
    let wrong = || Said {
        code: "no-answer".into(),
        words: "a task nobody understands".into(),
    };
    let (head, files) = pieces.split_first().ok_or_else(wrong)?;
    let (task, rules): (Task, Rules) = serde_json::from_slice(head).map_err(|_| wrong())?;
    match task {
        Task::Make { name, beside } => {
            let (first, others) = files.split_first().ok_or_else(wrong)?;
            let others: Vec<&[u8]> = others.iter().map(Vec::as_slice).collect();
            make(&name, first, &beside, &others, &rules)
        }
        Task::Audiobook { titles, beside } => {
            let parts: Vec<(String, &[u8])> = titles
                .into_iter()
                .zip(files.iter().map(Vec::as_slice))
                .collect();
            audiobook(&parts, &beside, &rules)
        }
    }
}
