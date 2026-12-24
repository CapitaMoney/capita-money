// SPDX-License-Identifier: AGPL-3.0-only
//! Files in a folder (hosts). Every file lies there as it is, under its name
//! in hex, beside its piece list (`.list`): an ordinary web server can give
//! the same folder, piece by piece (`Range`), and whoever reads checks with
//! the list.
//!
//! While pieces are missing, `.have` says which are there. It is written
//! after the piece; what a power cut leaves behind is found when the piece
//! is read ([`super::store::good_piece`]).
//!
//! Two programs may use one folder: the running host, and the operator's
//! `keep` and `drop`. Whoever changes what is there holds `.lock`, and adds
//! to what the other one wrote; [`FolderFiles::refresh`] sees the rest.

use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File, OpenOptions};
use std::io::{Read as _, Seek as _, SeekFrom, Write as _};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Duration;

use super::store::{FileStore, StoreError};
use super::{start_of, FileId, Held, PieceList, MAX_LIST, PIECE};
use crate::content::{hex, unhex};
use crate::node::lock;

#[derive(Debug)]
struct Entry {
    bytes: u64,
    held: Held,
}

/// See the module.
#[derive(Debug)]
pub struct FolderFiles {
    dir: PathBuf,
    most: u64,
    /// Locked, after `files`, while the folder is changed.
    lock: File,
    files: Mutex<BTreeMap<FileId, Entry>>,
}

/// The folder is this program's alone until this is dropped.
struct Alone<'a>(&'a File);

impl Drop for Alone<'_> {
    fn drop(&mut self) {
        let _ = self.0.unlock();
    }
}

fn broken(path: &Path, e: &std::io::Error) -> StoreError {
    StoreError::Broken(format!("{}: {e}", path.display()))
}

/// The first `most` bytes of a small file, if it has no more.
fn read_small(path: &Path, most: usize) -> Option<Vec<u8>> {
    let limit = u64::try_from(most).ok()?.checked_add(1)?;
    let mut bytes = Vec::new();
    File::open(path)
        .ok()?
        .take(limit)
        .read_to_end(&mut bytes)
        .ok()?;
    (bytes.len() <= most).then_some(bytes)
}

impl FolderFiles {
    /// The files in `dir` (made if it is missing), with room for `most`
    /// bytes. A file counts whole as soon as it is begun.
    ///
    /// # Errors
    /// The folder cannot be made or read.
    pub fn open(dir: PathBuf, most: u64) -> Result<Self, String> {
        let bad = |e: std::io::Error| format!("{}: {e}", dir.display());
        fs::create_dir_all(&dir).map_err(bad)?;
        let lock = File::create(dir.join(".lock")).map_err(bad)?;
        let store = Self {
            dir,
            most,
            lock,
            files: Mutex::default(),
        };
        store.sweep();
        store.refresh();
        Ok(store)
    }

    /// Where the file system knows no locks, two programs may ask for a
    /// piece twice; nothing false comes of it.
    fn alone(&self) -> Alone<'_> {
        let _ = self.lock.lock();
        Alone(&self.lock)
    }

    /// The files here whose names end like this.
    fn on_disk(&self, end: &str) -> BTreeSet<FileId> {
        let Ok(dir) = fs::read_dir(&self.dir) else {
            return BTreeSet::new();
        };
        dir.filter_map(|e| e.ok()?.file_name().into_string().ok())
            .filter_map(|n| unhex(n.strip_suffix(end)?))
            .collect()
    }

    /// Deletes what a power cut left: a file without its list is nothing.
    fn sweep(&self) {
        let _files = lock(&self.files);
        let _alone = self.alone();
        let whole = self.on_disk(".list");
        for end in ["", ".have", ".new"] {
            for id in self.on_disk(end).difference(&whole) {
                let _ = fs::remove_file(self.path(id, end));
            }
        }
    }

    /// Looks what another program changed in the folder meanwhile.
    pub fn refresh(&self) {
        let mut files = lock(&self.files);
        let _alone = self.alone();
        let there = self.on_disk(".list");
        files.retain(|id, _| there.contains(id));
        for id in there {
            match files.get_mut(&id) {
                None => {
                    if let Some(entry) = self.read_entry(&id) {
                        files.insert(id, entry);
                    }
                }
                Some(e) if !e.held.is_full() => self.catch_up(&id, &mut e.held),
                Some(_) => {}
            }
        }
    }

    /// Adds the pieces another program noted.
    fn catch_up(&self, id: &FileId, held: &mut Held) {
        if let Some(there) = self.read_entry(id) {
            held.add(&there.held);
        }
    }

    fn path(&self, id: &FileId, end: &str) -> PathBuf {
        self.dir.join(format!("{}{end}", hex(id)))
    }

    /// Whether the folder has this file, also one another program (the
    /// `keep` command) put there a moment ago.
    fn look(&self, id: &FileId) -> bool {
        let mut files = lock(&self.files);
        if files.contains_key(id) {
            return true;
        }
        let Some(entry) = self.read_entry(id) else {
            return false;
        };
        files.insert(*id, entry);
        true
    }

    fn read_entry(&self, id: &FileId) -> Option<Entry> {
        let list = self.read_list(id)?;
        let count = list.count();
        let size = fs::metadata(self.path(id, "")).ok()?.len();
        let have = self.path(id, ".have");
        let held = if size != list.bytes() {
            Held::none(count)
        } else if have.exists() {
            let bytes = read_small(&have, MAX_LIST).unwrap_or_default();
            Held::from_bytes(count, &bytes).unwrap_or_else(|_| Held::none(count))
        } else {
            Held::all(count)
        };
        Some(Entry {
            bytes: list.bytes(),
            held,
        })
    }

    fn read_list(&self, id: &FileId) -> Option<PieceList> {
        PieceList::named(id, &read_small(&self.path(id, ".list"), MAX_LIST)?).ok()
    }

    /// Writes which pieces are there; nothing once all are.
    fn note(&self, id: &FileId, held: &Held) -> std::io::Result<()> {
        let path = self.path(id, ".have");
        if held.is_full() {
            return match fs::remove_file(&path) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
                _ => Ok(()),
            };
        }
        fs::write(path, held.to_bytes())
    }

    /// Takes a file of this computer into the folder, as the operator's own.
    ///
    /// # Errors
    /// It cannot be read, there is no room, or it cannot be written.
    pub fn add(&self, file: &Path) -> Result<FileId, StoreError> {
        let bad = |e: std::io::Error| broken(file, &e);
        let mut from = File::open(file).map_err(bad)?;
        let list = PieceList::of(&mut from).map_err(bad)?;
        let id = list.id();
        // Before the file: the running host lets go what is nobody's.
        self.set_own(&id, true)?;
        if let Err(e) = self.begin(&list) {
            self.set_own(&id, false)?;
            return Err(e);
        }
        from.rewind().map_err(bad)?;
        let mut buf = Vec::with_capacity(PIECE);
        for index in 0..list.count() {
            buf.clear();
            let len = u64::try_from(list.len_of(index)).unwrap_or(0);
            (&mut from).take(len).read_to_end(&mut buf).map_err(bad)?;
            if !list.holds(index, &buf) {
                return Err(StoreError::Broken("the file changed meanwhile".into()));
            }
            self.put(&id, index, &buf)?;
        }
        Ok(id)
    }

    /// Whether a file is the operator's own: kept and given whatever the
    /// market says.
    #[must_use]
    pub fn is_own(&self, id: &FileId) -> bool {
        self.path(id, ".own").exists()
    }

    /// Makes a file the operator's own, or not any more.
    ///
    /// # Errors
    /// It cannot be written.
    pub fn set_own(&self, id: &FileId, own: bool) -> Result<(), StoreError> {
        let path = self.path(id, ".own");
        let done = match (own, path.exists()) {
            (true, false) => fs::write(&path, []),
            (false, true) => fs::remove_file(&path),
            _ => Ok(()),
        };
        done.map_err(|e| broken(&path, &e))
    }

    /// What was noted beside a file with [`FolderFiles::set_remark`].
    #[must_use]
    pub fn remark(&self, id: &FileId) -> Option<Vec<u8>> {
        read_small(&self.path(id, ".for"), MAX_LIST)
    }

    /// Every file something was noted about, also ones that are gone.
    #[must_use]
    pub fn remarked(&self) -> BTreeSet<FileId> {
        self.on_disk(".for")
    }

    /// Deletes a note.
    pub fn forget_remark(&self, id: &FileId) {
        let _ = fs::remove_file(self.path(id, ".for"));
    }

    /// Notes something beside a file; it goes when the file goes. May be
    /// noted again after that.
    ///
    /// # Errors
    /// It cannot be written.
    pub fn set_remark(&self, id: &FileId, bytes: &[u8]) -> Result<(), StoreError> {
        let path = self.path(id, ".for");
        let beside = self.path(id, ".new");
        let done = fs::write(&beside, bytes).and_then(|()| fs::rename(&beside, &path));
        done.map_err(|e| broken(&path, &e))
    }

    /// How long a file that is not whole has been waiting for its next
    /// piece.
    #[must_use]
    pub fn waiting(&self, id: &FileId) -> Option<Duration> {
        let at = fs::metadata(self.path(id, ".have")).ok()?.modified().ok()?;
        Some(at.elapsed().unwrap_or_default())
    }

    /// How large a file is.
    #[must_use]
    pub fn bytes_of(&self, id: &FileId) -> Option<u64> {
        lock(&self.files).get(id).map(|e| e.bytes)
    }

    /// Bytes of all files, whole ones and begun ones.
    #[must_use]
    pub fn used(&self) -> u64 {
        lock(&self.files)
            .values()
            .fold(0, |sum, e| sum.saturating_add(e.bytes))
    }
}

impl FileStore for FolderFiles {
    fn ids(&self) -> Vec<FileId> {
        lock(&self.files).keys().copied().collect()
    }

    fn list(&self, id: &FileId) -> Option<PieceList> {
        self.look(id).then(|| self.read_list(id))?
    }

    fn held(&self, id: &FileId) -> Option<Held> {
        self.look(id);
        lock(&self.files).get(id).map(|e| e.held.clone())
    }

    fn begin(&self, list: &PieceList) -> Result<(), StoreError> {
        let id = list.id();
        if self.look(&id) {
            return Ok(());
        }
        let mut files = lock(&self.files);
        let _alone = self.alone();
        // Begun meanwhile, here or by the other program?
        if files.contains_key(&id) {
            return Ok(());
        }
        if let Some(entry) = self.read_entry(&id) {
            files.insert(id, entry);
            return Ok(());
        }
        let used = files.values().map(|e| e.bytes);
        if used.fold(list.bytes(), u64::saturating_add) > self.most {
            return Err(StoreError::Full);
        }
        let held = Held::none(list.count());
        // The list last: without it the rest is nothing.
        let path = self.path(&id, "");
        let write = || {
            File::create(&path)?.set_len(list.bytes())?;
            self.note(&id, &held)?;
            let beside = self.path(&id, ".new");
            fs::write(&beside, list.to_bytes())?;
            fs::rename(&beside, self.path(&id, ".list"))
        };
        write().map_err(|e| broken(&path, &e))?;
        let bytes = list.bytes();
        files.insert(id, Entry { bytes, held });
        Ok(())
    }

    fn piece(&self, id: &FileId, index: u32) -> Option<Vec<u8>> {
        self.look(id);
        let bytes = {
            let files = lock(&self.files);
            let entry = files.get(id).filter(|e| e.held.has(index))?;
            entry.bytes
        };
        let left = bytes.saturating_sub(start_of(index));
        let len = usize::try_from(left).map_or(PIECE, |l| l.min(PIECE));
        let mut file = File::open(self.path(id, "")).ok()?;
        file.seek(SeekFrom::Start(start_of(index))).ok()?;
        let mut out = vec![0; len];
        file.read_exact(&mut out).ok()?;
        Some(out)
    }

    fn put(&self, id: &FileId, index: u32, bytes: &[u8]) -> Result<(), StoreError> {
        let path = self.path(id, "");
        let bad = |e: std::io::Error| broken(&path, &e);
        // Not made anew: a file removed meanwhile stays removed.
        let mut file = OpenOptions::new().write(true).open(&path).map_err(bad)?;
        file.seek(SeekFrom::Start(start_of(index))).map_err(bad)?;
        file.write_all(bytes).map_err(bad)?;
        let mut files = lock(&self.files);
        let gone = || StoreError::Broken("the file is gone".into());
        let entry = files.get_mut(id).ok_or_else(gone)?;
        if !entry.held.has(index) {
            let _alone = self.alone();
            self.catch_up(id, &mut entry.held);
            entry.held.set(index, true);
            self.note(id, &entry.held).map_err(bad)?;
        }
        Ok(())
    }

    fn lose(&self, id: &FileId, index: u32) {
        if let Some(entry) = lock(&self.files).get_mut(id) {
            let _alone = self.alone();
            entry.held.set(index, false);
            if let Err(e) = self.note(id, &entry.held) {
                tracing::warn!("a spoilt piece was not noted: {e}");
            }
        }
    }

    fn remove(&self, id: &FileId) {
        let mut files = lock(&self.files);
        files.remove(id);
        let _alone = self.alone();
        // The list first: what stays behind after a power cut is nothing.
        for end in [".list", "", ".have", ".own", ".for", ".new"] {
            let _ = fs::remove_file(self.path(id, end));
        }
    }
}
