// Capita Money – hosting kit
// SPDX-License-Identifier: AGPL-3.0-only

//! The package `hosting/build.sh` makes: one folder with a list of its files
//! (`package.json`), each by its SHA-256. A package counts whole or not at
//! all: a file that is missing, changed or not on the list refuses it.

use std::collections::BTreeMap;
use std::fs;
use std::io::Read as _;
use std::path::{Component, Path, PathBuf};

use serde::Deserialize;
use sha2::{Digest as _, Sha256};

use crate::machine::said;

/// Largest package taken, unpacked.
const MOST_BYTES: u64 = 2 * 1024 * 1024 * 1024;

/// What `package.json` says.
#[derive(Clone, Debug, Deserialize)]
pub struct List {
    /// Kind of list; only 1 is known.
    pub v: u32,
    /// Always `capita-host`.
    pub name: String,
    /// Version, a word fit for a folder's name.
    pub version: String,
    /// Rises with every change: which of two versions is newer.
    pub number: u64,
    /// The commit it was built from.
    pub commit: String,
    /// Processor: `x86-64`, `arm64`, `riscv64`.
    pub arch: String,
    /// Path in the package → SHA-256 in hexadecimal.
    pub files: BTreeMap<String, String>,
}

/// The processor of this computer, as packages name it.
#[must_use]
pub fn processor() -> &'static str {
    match std::env::consts::ARCH {
        "x86_64" => "x86-64",
        "aarch64" => "arm64",
        other => other,
    }
}

impl List {
    /// Reads the list of the package in `folder` and checks every file.
    ///
    /// # Errors
    /// No package, a file missing, changed or not listed.
    pub fn checked(folder: &Path) -> Result<Self, String> {
        let list = Self::read(folder)?;
        for (name, hash) in &list.files {
            let is = hash_file(&folder.join(name))?;
            if &is != hash {
                return Err(format!(
                    "{name} is not the file the package lists: damaged or changed"
                ));
            }
        }
        for name in names_below(folder)? {
            if name != "package.json" && !list.files.contains_key(&name) {
                return Err(format!(
                    "{name} is in the package's folder but not on its list"
                ));
            }
        }
        Ok(list)
    }

    /// Reads the list only.
    ///
    /// # Errors
    /// No list, or not one of this kind.
    pub fn read(folder: &Path) -> Result<Self, String> {
        let file = folder.join("package.json");
        let text = fs::read_to_string(&file).map_err(|e| said(&file, &e))?;
        let list: Self =
            serde_json::from_str(&text).map_err(|e| format!("{}: {e}", file.display()))?;
        if list.v != 1 || list.name != "capita-host" {
            return Err(format!(
                "{}: not a hosting package of this kind",
                file.display()
            ));
        }
        if !is_word(&list.version) {
            return Err("the package's version is not a plain word".into());
        }
        if let Some(odd) = list.files.keys().find(|name| !is_plain(Path::new(name))) {
            return Err(format!("the package lists a file outside itself: {odd}"));
        }
        Ok(list)
    }

    /// Whether it is for this computer's processor.
    ///
    /// # Errors
    /// It is for another one.
    pub fn fits(&self) -> Result<(), String> {
        if self.arch == processor() {
            return Ok(());
        }
        Err(format!(
            "this package is for {}, this computer is {}",
            self.arch,
            processor()
        ))
    }
}

fn is_word(text: &str) -> bool {
    !text.is_empty()
        && text.len() <= 64
        && !text.starts_with('.')
        && text
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_'))
}

/// Only names, no way up and none to the root.
pub(crate) fn is_plain(path: &Path) -> bool {
    path.components().next().is_some()
        && path.components().all(|c| matches!(c, Component::Normal(_)))
}

/// SHA-256 of a file, in hexadecimal.
///
/// # Errors
/// It cannot be read or is no plain file.
pub fn hash_file(path: &Path) -> Result<String, String> {
    if !fs::symlink_metadata(path)
        .map_err(|e| said(path, &e))?
        .is_file()
    {
        return Err(format!("{}: not a plain file", path.display()));
    }
    let mut file = fs::File::open(path).map_err(|e| said(path, &e))?;
    let mut hasher = Sha256::new();
    std::io::copy(&mut file, &mut hasher).map_err(|e| said(path, &e))?;
    Ok(hex(&hasher.finalize()))
}

/// Bytes in lower-case hexadecimal.
#[must_use]
pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Every file below a folder, as a path from it; links are refused.
///
/// # Errors
/// It cannot be read, or holds something that is no file or folder.
pub fn names_below(folder: &Path) -> Result<Vec<String>, String> {
    let mut names = Vec::new();
    let mut open = vec![folder.to_path_buf()];
    while let Some(dir) = open.pop() {
        for entry in fs::read_dir(&dir).map_err(|e| said(&dir, &e))? {
            let path = entry.map_err(|e| said(&dir, &e))?.path();
            let kind = fs::symlink_metadata(&path).map_err(|e| said(&path, &e))?;
            if kind.is_dir() {
                open.push(path);
            } else if kind.is_file() {
                let name = path.strip_prefix(folder).map_err(|e| e.to_string())?;
                names.push(
                    name.to_str()
                        .ok_or("a file name that is no text")?
                        .to_owned(),
                );
            } else {
                return Err(format!("{}: neither file nor folder", path.display()));
            }
        }
    }
    names.sort();
    Ok(names)
}

/// Unpacks a `.tar.gz` into the empty folder `into` and gives the folder of
/// the package in it. Only plain files and folders come out, nothing leaves
/// `into`, and no more than a package can weigh.
///
/// # Errors
/// Not such a file.
pub fn unpack(archive: &Path, into: &Path) -> Result<PathBuf, String> {
    let file = fs::File::open(archive).map_err(|e| said(archive, &e))?;
    let plain = flate2::read::GzDecoder::new(file).take(MOST_BYTES);
    let top =
        unpack_tar(plain, into, |_| true).map_err(|e| format!("{}: {e}", archive.display()))?;
    match top.as_slice() {
        [one] => Ok(into.join(one)),
        _ => Err(format!("{}: not one folder", archive.display())),
    }
}

/// Unpacks a tar stream; gives the names at its top. `allowed` says which
/// paths may come out; any other refuses the whole.
///
/// # Errors
/// As [`unpack`].
pub(crate) fn unpack_tar(
    from: impl std::io::Read,
    into: &Path,
    allowed: impl Fn(&Path) -> bool,
) -> Result<Vec<String>, String> {
    let mut top: Vec<String> = Vec::new();
    let mut tar = tar::Archive::new(from);
    tar.set_preserve_permissions(false);
    tar.set_unpack_xattrs(false);
    for entry in tar.entries().map_err(|e| e.to_string())? {
        let mut entry = entry.map_err(|e| e.to_string())?;
        let path = entry.path().map_err(|e| e.to_string())?.into_owned();
        let kind = entry.header().entry_type();
        if !(kind.is_file() || kind.is_dir()) || !is_plain(&path) || !allowed(&path) {
            return Err(format!("{} does not belong here", path.display()));
        }
        if let Some(first) = path.components().next() {
            let first = first.as_os_str().to_string_lossy().into_owned();
            if !top.contains(&first) {
                top.push(first);
            }
        }
        if !entry
            .unpack_in(into)
            .map_err(|e| format!("{}: {e}", path.display()))?
        {
            return Err(format!("{} does not belong here", path.display()));
        }
    }
    Ok(top)
}
