// SPDX-License-Identifier: AGPL-3.0-only
//! Files of strangers are read in a process of their own, without the keys
//! of the service, with a limit of time and memory: a file made to harm
//! ends that process and nothing else. There it is also asked whether the
//! file is safe to pass on (`capita-safe`, ADR 0161).

use std::io::{Read as _, Write as _};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use capita_prints::{AcoustPrint, Prints, Unreadable};
use capita_safe::forbidden::Hash;
use capita_safe::gate;
use rustix::process::{setrlimit, Resource, Rlimit};
use serde::{Deserialize, Serialize};

/// Longest one file is read.
pub const TIME: Duration = Duration::from_secs(300);
/// Most memory the process may ask for: a picture may unpack to 512 MiB,
/// and some of its forms are held twice.
const MEMORY: u64 = 3 * 1024 * 1024 * 1024;
/// The argument that makes the program the reading process.
pub const READ: &str = "read-one-file";

/// The word behind it: the file must pass the check of `capita-safe`.
pub const CHECKED: &str = "checked";

/// The word behind that: the print AcoustID knows is wanted as well.
pub const SOUND: &str = "sound";

/// What is wanted of a file besides its prints.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Wanted {
    /// It must be safe to pass on (`capita-safe`).
    pub checked: bool,
    /// The print AcoustID knows, if it is a sound (ADR 0162).
    pub sound: bool,
}

impl Wanted {
    fn words(self) -> impl Iterator<Item = &'static str> {
        let checked = self.checked.then_some(CHECKED);
        checked.into_iter().chain(self.sound.then_some(SOUND))
    }

    /// What the words behind [`READ`] ask for.
    ///
    /// # Errors
    /// A word nobody knows.
    pub fn of(words: &[&str]) -> Result<Self, String> {
        let mut wanted = Self::default();
        for word in words {
            match *word {
                CHECKED => wanted.checked = true,
                SOUND => wanted.sound = true,
                _ => return Err(format!("nobody knows {word}")),
            }
        }
        Ok(wanted)
    }
}

/// What was read of a file.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Read {
    /// Its prints.
    pub prints: Prints,
    /// The hashes of the pictures, sounds and films packed in it, if it was
    /// checked.
    pub inside: Vec<Hash>,
    /// For AcoustID, if it was wanted and there is a sound.
    pub sound: Option<AcoustPrint>,
}

impl Read {
    /// Reads `file`.
    ///
    /// # Errors
    /// [`Unreadable`] if it cannot be read or does not pass.
    pub fn of(file: &[u8], wanted: Wanted) -> Result<Self, Unreadable> {
        let inside = if wanted.checked {
            // nobody says here what the file is called
            gate::nameless(file)
                .map_err(|no| Unreadable(no.words.into_owned()))?
                .hashes
        } else {
            Vec::new()
        };
        let prints = Prints::of(file)?;
        // silence and what is too short has no print of its own either
        let sound = if wanted.sound && prints.sound.is_some() {
            AcoustPrint::of(file)?
        } else {
            None
        };
        Ok(Self {
            prints,
            inside,
            sound,
        })
    }
}

/// What reads a file.
pub trait Reader {
    /// The prints of `file`, and what is packed in it.
    ///
    /// # Errors
    /// [`Unreadable`] if it cannot be read, or is not safe to pass on.
    fn read(&self, file: Vec<u8>) -> Result<Read, Unreadable>;

    /// Whether it makes the print AcoustID knows.
    fn wants_sound(&self) -> bool;
}

/// Reads in the same process: tests.
#[derive(Default)]
pub struct Here {
    /// See [`Read::of`].
    pub wanted: Wanted,
}

impl Reader for Here {
    fn read(&self, file: Vec<u8>) -> Result<Read, Unreadable> {
        Read::of(&file, self.wanted)
    }

    fn wants_sound(&self) -> bool {
        self.wanted.sound
    }
}

/// Reads in a process of its own.
pub struct Apart {
    /// The program: this one.
    pub program: PathBuf,
    /// Longest it may take.
    pub time: Duration,
    /// See [`Read::of`].
    pub wanted: Wanted,
}

impl Reader for Apart {
    fn wants_sound(&self) -> bool {
        self.wanted.sound
    }

    fn read(&self, file: Vec<u8>) -> Result<Read, Unreadable> {
        let failed = |e: std::io::Error| Unreadable(format!("no process to read it: {e}"));
        let mut child = Command::new(&self.program)
            .arg(READ)
            .args(self.wanted.words())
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
        let answer: Result<Read, String> = answer
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_else(|| Err("its reader gave no answer".into()));
        answer.map_err(Unreadable)
    }
}

/// The reading process: a file in, `{"Ok": read}` or `{"Err": why}` out.
///
/// # Errors
/// If it cannot limit itself, read or write.
pub fn read_one_file(wanted: Wanted) -> Result<(), String> {
    let most = Rlimit {
        current: Some(MEMORY),
        maximum: Some(MEMORY),
    };
    setrlimit(Resource::As, most).map_err(|e| e.to_string())?;
    let mut file = Vec::new();
    std::io::stdin()
        .read_to_end(&mut file)
        .map_err(|e| e.to_string())?;
    let answer = Read::of(&file, wanted).map_err(|e| e.0);
    serde_json::to_writer(std::io::stdout(), &answer).map_err(|e| e.to_string())
}
