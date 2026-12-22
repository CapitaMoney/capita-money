// SPDX-License-Identifier: AGPL-3.0-only
//! Files of strangers are read in a process of their own, without the keys
//! of the service, with a limit of time and memory: a file made to harm
//! ends that process and nothing else.

use std::io::{Read, Write};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use capita_prints::{Prints, Unreadable};
use rustix::process::{setrlimit, Resource, Rlimit};

/// Longest one file is read.
pub const TIME: Duration = Duration::from_secs(300);
/// Most memory the process may ask for: a picture may unpack to 512 MiB,
/// and some of its forms are held twice.
const MEMORY: u64 = 3 * 1024 * 1024 * 1024;
/// The argument that makes the program the reading process.
pub const READ: &str = "read-one-file";

/// What turns a file into prints.
pub trait Reader {
    /// The prints of `file`.
    ///
    /// # Errors
    /// [`Unreadable`] if it cannot be read.
    fn prints(&self, file: Vec<u8>) -> Result<Prints, Unreadable>;
}

/// Reads in the same process: tests.
pub struct Here;

impl Reader for Here {
    fn prints(&self, file: Vec<u8>) -> Result<Prints, Unreadable> {
        Prints::of(&file)
    }
}

/// Reads in a process of its own.
pub struct Apart {
    /// The program: this one.
    pub program: PathBuf,
    /// Longest it may take.
    pub time: Duration,
}

impl Reader for Apart {
    fn prints(&self, file: Vec<u8>) -> Result<Prints, Unreadable> {
        let failed = |e: std::io::Error| Unreadable(format!("no process to read it: {e}"));
        let mut child = Command::new(&self.program)
            .arg(READ)
            .env_clear()
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(failed)?;
        let (stdin, stdout) = (child.stdin.take(), child.stdout.take());
        // Fed and heard at once, or both sides would wait for each other.
        let feeding = std::thread::spawn(move || {
            // a reader that stops early closes the pipe; its answer counts
            let _ = stdin.map(|mut to| to.write_all(&file));
        });
        let hearing = std::thread::spawn(move || {
            let mut answer = String::new();
            stdout
                .and_then(|mut from| from.read_to_string(&mut answer).ok())
                .map(|_| answer)
        });
        let begun = Instant::now();
        let ended = loop {
            match child.try_wait().map_err(failed)? {
                Some(status) => break status.success(),
                None if begun.elapsed() > self.time => {
                    let _ = child.kill();
                    let _ = child.wait();
                    break false;
                }
                None => std::thread::sleep(Duration::from_millis(10)),
            }
        };
        let _ = feeding.join();
        let answer = hearing.join().ok().flatten();
        if !ended {
            return Err(Unreadable("it took too long or too much memory".into()));
        }
        let answer: Result<Prints, String> = answer
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_else(|| Err("its reader gave no answer".into()));
        answer.map_err(Unreadable)
    }
}

/// The reading process: a file in, `{"Ok": prints}` or `{"Err": why}` out.
///
/// # Errors
/// If it cannot limit itself, read or write.
pub fn read_one_file() -> Result<(), String> {
    let most = Rlimit {
        current: Some(MEMORY),
        maximum: Some(MEMORY),
    };
    setrlimit(Resource::As, most).map_err(|e| e.to_string())?;
    let mut file = Vec::new();
    std::io::stdin()
        .read_to_end(&mut file)
        .map_err(|e| e.to_string())?;
    let answer = Prints::of(&file).map_err(|e| e.0);
    serde_json::to_writer(std::io::stdout(), &answer).map_err(|e| e.to_string())
}
