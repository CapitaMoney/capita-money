// Capita Money – hosting kit
// SPDX-License-Identifier: AGPL-3.0-only

//! What cannot be made again – settings, secrets, what services were told –
//! in one file, sealed with a passphrase (format `age`, which the common
//! program of that name opens too).
//!
//! Left out on purpose: the chain (every node has it), a node's writing keys
//! (on two computers they would sign twice, which bars the person), a share
//! of the person key (never copied, ADR 0038).

use std::fs;
use std::io::{Read, Write};
use std::os::unix::fs::OpenOptionsExt as _;
use std::path::{Component, Path};
use std::time::{SystemTime, UNIX_EPOCH};

use age::secrecy::SecretString;

use crate::install::{Memory, Notes};
use crate::machine::{said, Machine, DATA};
use crate::package::{names_below, unpack_tar};
use crate::services::{named, Service, SERVICES};

/// Letters of a passphrase: none that are taken for another by hand.
const LETTERS: &[u8; 32] = b"abcdefghjkmnpqrstuvwxyz023456789";

/// A passphrase of 25 letters in five groups: 125 random bits.
///
/// # Errors
/// The system has no randomness.
pub fn new_passphrase() -> Result<String, String> {
    let mut bytes = [0u8; 25];
    getrandom::fill(&mut bytes).map_err(|e| format!("no randomness: {e}"))?;
    let letters: Vec<char> = bytes
        .iter()
        .filter_map(|b| LETTERS.get(usize::from(b & 31)))
        .map(|b| char::from(*b))
        .collect();
    let groups: Vec<String> = letters.chunks(5).map(|c| c.iter().collect()).collect();
    Ok(groups.join("-"))
}

/// Writes the backup to a new file only its maker can read.
///
/// # Errors
/// The file exists, a service does not stop, the disk is full.
pub fn backup(machine: &Machine, to: &Path, passphrase: &str) -> Result<Notes, String> {
    machine.may_change()?;
    let mut memory = Memory::read(machine)?;
    if memory.services.is_empty() {
        return Err("nothing is installed".into());
    }
    let file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(to)
        .map_err(|e| said(to, &e))?;
    // Stopped while they are copied, so that no file is half written.
    let units: Vec<String> = memory
        .installed()
        .filter(|s| s.not_in_backup.is_none())
        .map(Service::unit)
        .collect();
    let running: Vec<&str> = units
        .iter()
        .map(String::as_str)
        .filter(|u| machine.active(u))
        .collect();
    let stopped = each(machine, "stop", &running);
    let done = stopped.and_then(|()| seal(machine, &memory, &file, passphrase));
    let started = each(machine, "start", &running);
    if let Err(e) = done {
        let _ = fs::remove_file(to);
        return Err(e);
    }
    started?;
    file.sync_all().map_err(|e| said(to, &e))?;
    memory.backup = Some(
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_secs()),
    );
    memory.write(machine)?;
    let mut notes = vec![format!(
        "written: {}. Copy it to another place, and keep the passphrase apart from it.",
        to.display()
    )];
    for service in memory.installed() {
        if let Some(why) = service.not_in_backup {
            notes.push(format!("not in it, {}: {why}", service.name));
        }
    }
    Ok(notes)
}

fn each(machine: &Machine, verb: &str, units: &[&str]) -> Result<(), String> {
    if units.is_empty() {
        return Ok(());
    }
    let mut args = vec![verb];
    args.extend(units);
    machine.systemctl(&args)
}

fn seal(
    machine: &Machine,
    memory: &Memory,
    file: &fs::File,
    passphrase: &str,
) -> Result<(), String> {
    let lock = age::Encryptor::with_user_passphrase(SecretString::from(passphrase.to_owned()));
    let sealed = lock.wrap_output(file).map_err(|e| e.to_string())?;
    let mut tar = tar::Builder::new(sealed);
    for service in memory.installed() {
        let settings = service.settings_folder();
        for name in names_below(&machine.at(&settings))? {
            // A share holder's seed belongs to its share.
            if service.not_in_backup.is_some() && name.starts_with("secrets/") {
                continue;
            }
            put(machine, &mut tar, &format!("{settings}/{name}"))?;
        }
        if service.not_in_backup.is_none() {
            for name in names_below(&machine.at(service.data()))? {
                put(machine, &mut tar, &format!("{}/{name}", service.data()))?;
            }
        }
    }
    let sealed = tar.into_inner().map_err(|e| e.to_string())?;
    sealed
        .finish()
        .and_then(|mut f| f.flush())
        .map_err(|e| e.to_string())
}

fn put(
    machine: &Machine,
    tar: &mut tar::Builder<impl Write>,
    absolute: &str,
) -> Result<(), String> {
    let path = machine.at(absolute);
    let mut file = fs::File::open(&path).map_err(|e| said(&path, &e))?;
    let bytes = file.metadata().map_err(|e| said(&path, &e))?.len();
    let mut head = tar::Header::new_gnu();
    head.set_size(bytes);
    head.set_mode(0o600);
    head.set_cksum();
    tar.append_data(
        &mut head,
        absolute.trim_start_matches('/'),
        (&mut file).take(bytes),
    )
    .map_err(|e| said(&path, &e))
}

/// The service a path of a backup belongs to, if it may be in one at all.
fn owner(path: &Path) -> Option<&'static Service> {
    let mut parts = path.components().filter_map(|c| match c {
        Component::Normal(name) => name.to_str(),
        _ => None,
    });
    let first = [parts.next()?, parts.next()?];
    let name = match first {
        ["etc", "capita"] => parts.next()?,
        ["var", "lib"] if parts.next()? == "capita" => parts.next()?,
        _ => return None,
    };
    named(name)
}

/// Brings back settings and data of the services that are installed here and
/// in the backup. What was there before is kept beside it.
///
/// # Errors
/// Wrong passphrase, damaged file, nothing in it for this computer.
pub fn restore(machine: &Machine, from: &Path, passphrase: &str) -> Result<Notes, String> {
    machine.may_change()?;
    let memory = Memory::read(machine)?;
    let work = machine.at(format!("{DATA}/.restore"));
    let _ = fs::remove_dir_all(&work);
    machine.folder(&work, 0o700, None)?;
    // First the whole file, opened and checked to its end; only then is
    // anything touched.
    let done = open(from, passphrase, &work).and_then(|()| bring(machine, &memory, &work));
    let _ = fs::remove_dir_all(&work);
    done
}

fn open(from: &Path, passphrase: &str, into: &Path) -> Result<(), String> {
    let file = fs::File::open(from).map_err(|e| said(from, &e))?;
    let lock = age::Decryptor::new(file).map_err(|e| format!("{}: {e}", from.display()))?;
    let key = age::scrypt::Identity::new(SecretString::from(passphrase.trim().to_owned()));
    let mut plain = lock
        .decrypt(std::iter::once(&key as &dyn age::Identity))
        .map_err(|_| "wrong passphrase, or not a backup".to_owned())?;
    unpack_tar(&mut plain, into, |path| owner(path).is_some())?;
    // To the last byte: a file cut short does not pass.
    std::io::copy(&mut plain, &mut std::io::sink())
        .map_err(|e| format!("{}: {e}", from.display()))?;
    Ok(())
}

fn bring(machine: &Machine, memory: &Memory, work: &Path) -> Result<Notes, String> {
    let mut notes = Notes::new();
    let there = |s: &Service, folder: &str| {
        work.join(folder.trim_start_matches('/')).is_dir() && s.not_in_backup.is_none()
    };
    let (mine, others): (Vec<&Service>, Vec<&Service>) = SERVICES
        .iter()
        .filter(|s| there(s, &s.settings_folder()) || there(s, &s.data()))
        .partition(|s| memory.services.iter().any(|n| n == s.name));
    if mine.is_empty() {
        let names: Vec<&str> = others.iter().map(|s| s.name).collect();
        return Err(format!(
            "none of its services is installed here; first: capita-host install {}",
            names.join(" ")
        ));
    }
    for service in others {
        notes.push(format!(
            "in the backup, but not installed here: {}",
            service.name
        ));
    }
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let aside = format!("{DATA}/before-restore-{now}");
    machine.folder(&machine.at(&aside), 0o700, None)?;
    for service in mine {
        let unit = service.unit();
        let ran = machine.active(&unit);
        machine.systemctl(&["stop", &unit])?;
        for folder in [service.settings_folder(), service.data()] {
            let from = work.join(folder.trim_start_matches('/'));
            if !from.is_dir() {
                continue;
            }
            let to = machine.at(&folder);
            let kept = machine.at(format!("{aside}{folder}"));
            if let Some(above) = kept.parent() {
                fs::create_dir_all(above).map_err(|e| said(above, &e))?;
            }
            // Settings and data may lie on different disks: copy, then clear.
            copy_folder(&to, &kept)?;
            fs::remove_dir_all(&to).map_err(|e| said(&to, &e))?;
            copy_folder(&from, &to)?;
        }
        rights(machine, service)?;
        if ran || !crate::install::unfinished(machine, service)? {
            machine.systemctl(&["enable", "--now", &unit])?;
        }
        notes.push(format!("{}: brought back", service.name));
    }
    notes.push(format!("what was there before: {aside}"));
    Ok(notes)
}

fn copy_folder(from: &Path, to: &Path) -> Result<(), String> {
    fs::create_dir_all(to).map_err(|e| said(to, &e))?;
    for name in names_below(from)? {
        let (source, target) = (from.join(&name), to.join(&name));
        if let Some(above) = target.parent() {
            fs::create_dir_all(above).map_err(|e| said(above, &e))?;
        }
        fs::copy(&source, &target).map_err(|e| said(&source, &e))?;
    }
    Ok(())
}

/// Rights as a fresh installation has them.
fn rights(machine: &Machine, service: &Service) -> Result<(), String> {
    use std::os::unix::fs::PermissionsExt as _;
    let user = service.unit();
    let settings = machine.at(service.settings_folder());
    let data = machine.at(service.data());
    for (folder, whose) in [(&settings, None), (&data, Some(user.as_str()))] {
        for name in names_below(folder)? {
            let path = folder.join(&name);
            let secret = name.starts_with("secrets/");
            let mode = if whose.is_some() || secret {
                0o600
            } else {
                0o640
            };
            fs::set_permissions(&path, fs::Permissions::from_mode(mode))
                .map_err(|e| said(&path, &e))?;
            if whose.is_some() || secret {
                machine.give(&path, Some(&user))?;
            } else {
                machine.let_read(&path, &user)?;
            }
            let mut above = Path::new(&name).parent();
            while let Some(part) = above.filter(|p| !p.as_os_str().is_empty()) {
                machine.folder(&folder.join(part), 0o700, Some(&user))?;
                above = part.parent();
            }
        }
    }
    machine.folder(&data, 0o700, Some(&user))?;
    machine.folder(&settings.join("secrets"), 0o700, Some(&user))?;
    machine.folder(&settings, 0o750, None)?;
    machine.let_read(&settings, &user)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_backup_holds_nothing_from_elsewhere() {
        for path in [
            "etc/capita/mailbox/mailbox.toml",
            "var/lib/capita/door/door-orders.jsonl",
        ] {
            assert!(owner(Path::new(path)).is_some(), "{path}");
        }
        for path in [
            "etc/shadow",
            "etc/capita/host.json",
            "var/lib/capita/other/x",
            "root/.ssh/authorized_keys",
            "var/lib/dpkg/door",
        ] {
            assert!(owner(Path::new(path)).is_none(), "{path}");
        }
    }

    #[test]
    fn passphrases_are_long_and_never_the_same() {
        let one = new_passphrase().unwrap_or_default();
        assert_eq!(one.len(), 29);
        assert_ne!(Some(one), new_passphrase().ok());
    }
}
