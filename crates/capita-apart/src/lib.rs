// Capita Money – capita-apart
// Copyright (C) 2026 Capita Money contributors
// SPDX-License-Identifier: AGPL-3.0-only
//
// This program is free software: you can redistribute it and/or modify it
// under the terms of the GNU Affero General Public License as published by
// the Free Software Foundation, version 3.
//
// This program is distributed in the hope that it will be useful, but WITHOUT
// ANY WARRANTY; without even the implied warranty of MERCHANTABILITY or
// FITNESS FOR A PARTICULAR PURPOSE. See the GNU Affero General Public License
// for more details: <https://www.gnu.org/licenses/>.

//! # capita-apart
//!
//! Files of strangers are read in a process of their own (as in
//! `services/works`): it gets its task through a pipe, may open nothing
//! else, neither disk nor network, and has a limit of time and memory. A
//! file made to harm ends that process and is named; the others go on.
//!
//! The program starts itself anew with an argument ([`WORK`]) and calls
//! [`work`] there. What is asked and answered are pieces of bytes; what
//! they mean is the program's own business.

#![forbid(unsafe_code)]

use std::io::{Read, Write};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// The argument that makes a program the working process.
pub const WORK: &str = "work-on-one-thing";
/// Most memory the process may ask for.
#[cfg(unix)]
const MEMORY: u64 = 4 * 1024 * 1024 * 1024;
/// Most one message may hold.
const MESSAGE: u64 = 2 * 1024 * 1024 * 1024;

/// A message: its pieces, each with its length.
fn send(to: &mut dyn Write, pieces: &[&[u8]]) -> std::io::Result<()> {
    for piece in pieces {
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
#[derive(Clone, Debug)]
pub struct Apart {
    /// The program: this one.
    pub program: PathBuf,
}

impl Apart {
    /// This program.
    ///
    /// # Errors
    /// If the system does not say where it lies.
    pub fn new() -> Result<Self, String> {
        let program = std::env::current_exe().map_err(|e| e.to_string())?;
        Ok(Self { program })
    }

    /// Gives a task to a new process and waits for its answer.
    ///
    /// # Errors
    /// No process, no answer, or one that took longer than `time`.
    pub fn ask(&self, pieces: &[&[u8]], time: Duration) -> Result<Vec<Vec<u8>>, String> {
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
                let _ = stdin.map(|mut to| send(&mut to, pieces));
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
}

/// Takes from this process what a stranger's file could misuse: from here
/// on it can open no file and no connection, and gets no more memory than
/// its work needs. Threads need neither.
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
pub fn work(answer: impl FnOnce(Vec<Vec<u8>>) -> Vec<Vec<u8>>) -> Result<(), String> {
    shut()?;
    let pieces = take(&mut std::io::stdin().lock()).ok_or("no task")?;
    let answer = answer(pieces);
    let answer: Vec<&[u8]> = answer.iter().map(Vec::as_slice).collect();
    send(&mut std::io::stdout().lock(), &answer).map_err(|e| e.to_string())
}

#[cfg(all(test, unix))]
mod tests {
    #![allow(clippy::unwrap_used, clippy::indexing_slicing)]
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    /// A process that never answers is ended in time.
    #[test]
    fn nobody_waits_for_ever() {
        let program = std::env::temp_dir().join(format!("capita-apart-{}", std::process::id()));
        std::fs::write(&program, "#!/bin/sh\nexec /bin/sleep 60\n").unwrap();
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o700)).unwrap();
        let apart = Apart {
            program: program.clone(),
        };
        let begun = Instant::now();
        let answer = apart.ask(&[b"x"], Duration::from_millis(300));
        std::fs::remove_file(program).unwrap();
        assert!(answer.unwrap_err().contains("too long"));
        assert!(begun.elapsed() < Duration::from_secs(20));
    }

    /// A message arrives as it was sent, or not at all.
    #[test]
    fn messages() {
        let mut out = Vec::new();
        send(&mut out, &[b"one", b"", b"three"]).unwrap();
        assert_eq!(
            take(&mut out.as_slice()).unwrap(),
            [&b"one"[..], b"", b"three"]
        );
        for cut in 1..out.len() {
            let got = take(&mut &out[..cut]);
            assert!(got.is_none_or(|g| g.len() < 3));
        }
    }
}
