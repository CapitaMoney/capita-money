// Capita Money – hosting kit
// SPDX-License-Identifier: AGPL-3.0-only

//! The computer, as the kit touches it: files under one root folder, the
//! users of the services, systemd. Nothing else in this crate starts a
//! program or changes an owner.

use std::cell::RefCell;
use std::fs;
use std::io::Write as _;
use std::os::unix::fs::{MetadataExt as _, OpenOptionsExt as _, PermissionsExt as _};
use std::os::unix::process::CommandExt as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// Programs, one folder per version, and `now`, a link to the one in use.
pub const PROGRAMS: &str = "/opt/capita";
/// Settings and secrets, one folder per service.
pub const SETTINGS: &str = "/etc/capita";
/// What the services keep, one folder per service.
pub const DATA: &str = "/var/lib/capita";
/// System units.
pub const UNITS: &str = "/etc/systemd/system";

/// The computer.
pub struct Machine {
    root: PathBuf,
    /// Whether systemd and the users of this computer are meant; otherwise a
    /// folder that looks like one (tests, images).
    live: bool,
    /// What would have been asked of systemd, when not live.
    asked: RefCell<Vec<String>>,
}

impl Machine {
    /// This computer.
    #[must_use]
    pub fn here() -> Self {
        Self {
            root: PathBuf::from("/"),
            live: true,
            asked: RefCell::new(Vec::new()),
        }
    }

    /// A folder instead of the computer.
    #[must_use]
    pub fn in_folder(root: PathBuf) -> Self {
        Self {
            root,
            live: false,
            asked: RefCell::new(Vec::new()),
        }
    }

    /// Whether this is the computer itself.
    #[must_use]
    pub fn live(&self) -> bool {
        self.live
    }

    /// What systemd would have been asked for, when not live.
    #[must_use]
    pub fn asked(&self) -> Vec<String> {
        self.asked.borrow().clone()
    }

    /// The path of `absolute` on this machine.
    #[must_use]
    pub fn at(&self, absolute: impl AsRef<Path>) -> PathBuf {
        let path = absolute.as_ref();
        self.root.join(path.strip_prefix("/").unwrap_or(path))
    }

    /// Whether the caller may change the machine.
    ///
    /// # Errors
    /// Not root on a live machine.
    pub fn may_change(&self) -> Result<(), String> {
        if !self.live {
            return Ok(());
        }
        // The owner of one's own process: the effective user.
        let me = fs::metadata("/proc/self").map_err(|e| format!("/proc/self: {e}"))?;
        if me.uid() == 0 {
            return Ok(());
        }
        Err("this changes the computer: put sudo in front (the services themselves never run as root)".into())
    }

    /// systemctl with `args`.
    ///
    /// # Errors
    /// It cannot be started or says no.
    pub fn systemctl(&self, args: &[&str]) -> Result<(), String> {
        if !self.live {
            self.asked.borrow_mut().push(args.join(" "));
            return Ok(());
        }
        run(program("systemctl").args(args)).map(|_| ())
    }

    /// Whether a unit runs.
    #[must_use]
    pub fn active(&self, unit: &str) -> bool {
        self.live
            && program("systemctl")
                .args(["is-active", "--quiet", unit])
                .status()
                .is_ok_and(|s| s.success())
    }

    /// Whether a unit has been running for ten seconds, which is as long as
    /// systemd waits before it starts a stopped one again.
    #[must_use]
    pub fn steady(&self, unit: &str) -> bool {
        // Both count from the start of the computer, sleep included: the
        // process in hundredths of a second, field 22 of its line.
        let since = self.property(unit, "MainPID").and_then(|pid| {
            let line = std::fs::read_to_string(format!("/proc/{}/stat", pid.trim())).ok()?;
            let (_, rest) = line.rsplit_once(')')?;
            rest.split_whitespace().nth(19)?.parse::<u64>().ok()
        });
        let now = std::fs::read_to_string("/proc/uptime").ok().and_then(|t| {
            let (seconds, _) = t.split_once('.')?;
            seconds.parse::<u64>().ok()?.checked_mul(100)
        });
        match (since, now) {
            (Some(since), Some(now)) => self.active(unit) && now.saturating_sub(since) >= 1_000,
            _ => false,
        }
    }

    /// Whether a unit is meant to run now: it runs, starts, waits to be
    /// started again or has given up. Not: somebody switched it off.
    #[must_use]
    pub fn wanted(&self, unit: &str) -> bool {
        self.property(unit, "ActiveState")
            .is_some_and(|s| !s.is_empty() && s != "inactive")
    }

    /// One property of a unit, as systemd says it.
    #[must_use]
    pub fn property(&self, unit: &str, name: &str) -> Option<String> {
        if !self.live {
            return None;
        }
        let flag = format!("--property={name}");
        run(program("systemctl").args(["show", "--value", &flag, unit]))
            .ok()
            .map(|t| t.trim().to_owned())
    }

    /// Whether the clock follows a time server; `None` if nobody knows.
    #[must_use]
    pub fn clock_follows(&self) -> Option<bool> {
        if !self.live {
            return None;
        }
        let said =
            run(program("timedatectl").args(["show", "--value", "--property=NTPSynchronized"]))
                .ok()?;
        Some(said.trim() == "yes")
    }

    /// Makes the users of the services: no password, no shell, no home.
    ///
    /// # Errors
    /// systemd-sysusers fails.
    pub fn make_users(&self, names: &[String]) -> Result<(), String> {
        let mut text =
            String::from("# Written by capita-host. Users of the services of Capita Money.\n");
        for name in names {
            text.push_str(&format!("u {name} - \"Capita Money\" {DATA}\n"));
        }
        let file = self.at("/etc/sysusers.d/capita-host.conf");
        self.write(&file, text.as_bytes(), 0o644, None)?;
        if self.live {
            run(program("systemd-sysusers").arg(&file))?;
        }
        Ok(())
    }

    /// User and group number of a user of this machine.
    #[must_use]
    pub fn ids(&self, name: &str) -> Option<(u32, u32)> {
        let users = fs::read_to_string(self.at("/etc/passwd")).ok()?;
        users.lines().find_map(|line| {
            let mut parts = line.split(':');
            if parts.next() != Some(name) {
                return None;
            }
            let uid = parts.nth(1)?.parse().ok()?;
            Some((uid, parts.next()?.parse().ok()?))
        })
    }

    /// Gives a file or folder to a user (`None`: root), without following a
    /// link.
    ///
    /// # Errors
    /// The user does not exist, or the change is refused.
    pub fn give(&self, path: &Path, user: Option<&str>) -> Result<(), String> {
        if !self.live {
            return Ok(());
        }
        let (uid, gid) = match user {
            None => (0, 0),
            Some(name) => self.ids(name).ok_or_else(|| format!("no user {name}"))?,
        };
        std::os::unix::fs::lchown(path, Some(uid), Some(gid)).map_err(|e| said(path, &e))
    }

    /// Leaves the file with root, but lets the group of `user` read it.
    ///
    /// # Errors
    /// As [`Machine::give`].
    pub fn let_read(&self, path: &Path, user: &str) -> Result<(), String> {
        if !self.live {
            return Ok(());
        }
        let (_, gid) = self.ids(user).ok_or_else(|| format!("no user {user}"))?;
        std::os::unix::fs::lchown(path, Some(0), Some(gid)).map_err(|e| said(path, &e))
    }

    /// A folder with exactly these rights, and whose it is.
    ///
    /// # Errors
    /// It cannot be made.
    pub fn folder(&self, path: &Path, mode: u32, user: Option<&str>) -> Result<(), String> {
        fs::create_dir_all(path).map_err(|e| said(path, &e))?;
        fs::set_permissions(path, fs::Permissions::from_mode(mode)).map_err(|e| said(path, &e))?;
        self.give(path, user)
    }

    /// Writes a file whole or not at all: beside it first, then in place.
    ///
    /// # Errors
    /// It cannot be written.
    pub fn write(
        &self,
        path: &Path,
        bytes: &[u8],
        mode: u32,
        user: Option<&str>,
    ) -> Result<(), String> {
        let folder = path
            .parent()
            .ok_or_else(|| format!("{}: no folder", path.display()))?;
        fs::create_dir_all(folder).map_err(|e| said(folder, &e))?;
        let mut name = path.file_name().unwrap_or_default().to_owned();
        name.push(".new");
        let beside = folder.join(name);
        let _ = fs::remove_file(&beside);
        let done = (|| {
            let mut file = fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(mode)
                .open(&beside)?;
            file.write_all(bytes)?;
            file.set_permissions(fs::Permissions::from_mode(mode))?;
            file.sync_all()
        })();
        done.map_err(|e| said(&beside, &e))?;
        self.give(&beside, user)?;
        fs::rename(&beside, path).map_err(|e| said(path, &e))
    }

    /// Runs one of our own programs as the user of its service and gives
    /// what it printed.
    ///
    /// # Errors
    /// It cannot be started or fails.
    pub fn run_as(&self, user: &str, file: &Path, args: &[&str]) -> Result<Vec<u8>, String> {
        let mut command = Command::new(file);
        command.args(args).env_clear().current_dir("/");
        if self.live {
            let (uid, gid) = self.ids(user).ok_or_else(|| format!("no user {user}"))?;
            command.gid(gid).uid(uid);
        } else if fs::metadata("/proc/self").is_ok_and(|me| me.uid() == 0) {
            // A folder that stands for a computer has no such user; a
            // program of a package never runs as root all the same.
            command.gid(65_534).uid(65_534);
        }
        let out = command
            .stdin(Stdio::null())
            .output()
            .map_err(|e| said(file, &e))?;
        if out.status.success() {
            return Ok(out.stdout);
        }
        Err(format!(
            "{}: {}",
            file.display(),
            String::from_utf8_lossy(&out.stderr).trim()
        ))
    }

    /// Runs this kit's own program of another version, with the same rights.
    ///
    /// # Errors
    /// It cannot be started or fails.
    pub fn run_own(&self, file: &Path, args: &[&str]) -> Result<(), String> {
        run(Command::new(file)
            .args(args)
            .env_clear()
            .env("PATH", "/usr/sbin:/usr/bin:/sbin:/bin")
            .stdin(Stdio::null()))
        .map(|_| ())
    }

    /// Share of the disk under `path` that is free, and the bytes.
    #[must_use]
    pub fn free(&self, path: &Path) -> Option<(u8, u64)> {
        let out = run(program("df").args(["--output=avail,size", "-B1"]).arg(path)).ok()?;
        let mut numbers = out
            .lines()
            .nth(1)?
            .split_whitespace()
            .map(str::parse::<u64>);
        let (free, all) = (numbers.next()?.ok()?, numbers.next()?.ok()?);
        let share = free.saturating_mul(100).checked_div(all)?;
        Some((u8::try_from(share).ok()?, free))
    }
}

/// A program of the system, found only in the system's own folders.
fn program(name: &str) -> Command {
    let mut command = Command::new(name);
    command
        .env_clear()
        .env("PATH", "/usr/sbin:/usr/bin:/sbin:/bin")
        .env("LC_ALL", "C")
        .stdin(Stdio::null());
    command
}

fn run(command: &mut Command) -> Result<String, String> {
    let name = command.get_program().to_string_lossy().into_owned();
    let out = command.output().map_err(|e| format!("{name}: {e}"))?;
    if out.status.success() {
        return Ok(String::from_utf8_lossy(&out.stdout).into_owned());
    }
    Err(format!(
        "{name}: {}",
        String::from_utf8_lossy(&out.stderr).trim()
    ))
}

/// An error of a file, with its name.
pub fn said(path: &Path, e: &std::io::Error) -> String {
    format!("{}: {e}", path.display())
}
