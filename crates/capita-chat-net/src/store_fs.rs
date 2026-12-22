// SPDX-License-Identifier: AGPL-3.0-only
//! A host's store on disk: one file per letter and per post, so that a
//! deleted letter is gone from the disk at once (delete after fetch) and a
//! crash loses at most the file being written.
//!
//! ```text
//! <dir>/boxes/<box hex>/reg                      account ‖ until_day ‖ reach card
//! <dir>/boxes/<box hex>/<at hex16>-<id hex>.l    the sealed letter
//! <dir>/forums/<forum hex>/keep                  (empty: this forum is kept)
//! <dir>/forums/<forum hex>/<day hex8>-<id hex>.p the signed post
//! ```
//!
//! Every file is written to a temporary name, synced, then renamed. What
//! is known about the files (which, how big) is kept in memory as well and
//! read from the directory once at start.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;

use capita_keys::types::AccountBytes;

use crate::host::{Registration, Store, StoreError};
use crate::node::lock;
use crate::wire::Item;

fn hex(bytes: &[u8]) -> String {
    use core::fmt::Write as _;
    let mut s = String::with_capacity(bytes.len().saturating_mul(2));
    for b in bytes {
        let _ = write!(s, "{b:02x}");
    }
    s
}

fn unhex32(s: &str) -> Option<[u8; 32]> {
    let b = s.as_bytes();
    if b.len() != 64 {
        return None;
    }
    let mut out = [0u8; 32];
    for (i, o) in out.iter_mut().enumerate() {
        let hi = char::from(*b.get(i.checked_mul(2)?)?).to_digit(16)?;
        let lo = char::from(*b.get(i.checked_mul(2)?.checked_add(1)?)?).to_digit(16)?;
        *o = u8::try_from(hi.checked_mul(16)?.checked_add(lo)?).ok()?;
    }
    Some(out)
}

fn err(e: &std::io::Error) -> StoreError {
    StoreError(e.to_string())
}

/// Writes a file so that it is either there whole or not at all. Two writers
/// of one file at a time (a phone that registers twice at once) each have a
/// draft of their own; the later one stays.
fn write_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    static DRAFT: AtomicU64 = AtomicU64::new(0);
    let tmp = path.with_extension(format!("{}.tmp", DRAFT.fetch_add(1, Ordering::Relaxed)));
    {
        let mut f = fs::File::create(&tmp)?;
        f.write_all(bytes)?;
        f.sync_all()?;
    }
    fs::rename(&tmp, path)
}

/// A letter's file name: arrival time first, so names sort oldest first.
fn letter_name(at: u64, id: &[u8; 32]) -> String {
    format!("{at:016x}-{}.l", hex(id))
}

fn parse_letter_name(name: &str) -> Option<(u64, [u8; 32])> {
    let stem = name.strip_suffix(".l")?;
    let (at, id) = stem.split_once('-')?;
    Some((u64::from_str_radix(at, 16).ok()?, unhex32(id)?))
}

fn post_name(day: u32, id: &[u8; 32]) -> String {
    format!("{day:08x}-{}.p", hex(id))
}

fn parse_post_name(name: &str) -> Option<(u32, [u8; 32])> {
    let stem = name.strip_suffix(".p")?;
    let (day, id) = stem.split_once('-')?;
    Some((u32::from_str_radix(day, 16).ok()?, unhex32(id)?))
}

fn reg_bytes(reg: &Registration) -> Vec<u8> {
    let mut out = Vec::with_capacity(36usize.saturating_add(reg.reach.len()));
    out.extend_from_slice(&reg.account);
    out.extend_from_slice(&reg.until_day.to_le_bytes());
    out.extend_from_slice(&reg.reach);
    out
}

fn reg_from(bytes: &[u8]) -> Option<Registration> {
    let account: [u8; 32] = bytes.get(..32)?.try_into().ok()?;
    let until_day = u32::from_le_bytes(bytes.get(32..36)?.try_into().ok()?);
    Some(Registration {
        account,
        until_day,
        reach: bytes.get(36..)?.to_vec(),
    })
}

/// The letters of one box: (arrival, id) → size.
type Letters = BTreeMap<(u64, [u8; 32]), u64>;

#[derive(Default)]
struct Index {
    regs: BTreeMap<[u8; 32], Registration>,
    /// Per box: (at, id) → size.
    letters: BTreeMap<[u8; 32], Letters>,
    forums: BTreeSet<[u8; 32]>,
    /// Per forum: the (day, id) of its posts.
    posts: BTreeMap<[u8; 32], BTreeSet<(u32, [u8; 32])>>,
}

/// A store in a directory (the mailbox service).
pub struct FsStore {
    dir: PathBuf,
    index: Mutex<Index>,
}

impl core::fmt::Debug for FsStore {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("FsStore")
            .field("dir", &self.dir)
            .finish_non_exhaustive()
    }
}

fn entries(dir: &Path) -> Vec<(String, PathBuf)> {
    let Ok(rd) = fs::read_dir(dir) else {
        return Vec::new();
    };
    rd.filter_map(Result::ok)
        .filter_map(|e| Some((e.file_name().into_string().ok()?, e.path())))
        .collect()
}

impl FsStore {
    /// Opens (or creates) the store in `dir` and reads what is there.
    /// Half-written files of a crash are removed.
    ///
    /// # Errors
    /// The directory cannot be created.
    pub fn open(dir: impl Into<PathBuf>) -> Result<Self, StoreError> {
        let dir = dir.into();
        fs::create_dir_all(dir.join("boxes")).map_err(|e| err(&e))?;
        fs::create_dir_all(dir.join("forums")).map_err(|e| err(&e))?;
        let mut index = Index::default();
        for (name, path) in entries(&dir.join("boxes")) {
            let Some(box_id) = unhex32(&name) else {
                continue;
            };
            for (file, fpath) in entries(&path) {
                if file == "reg" {
                    if let Some(reg) = fs::read(&fpath).ok().as_deref().and_then(reg_from) {
                        index.regs.insert(box_id, reg);
                    }
                } else if let Some((at, id)) = parse_letter_name(&file) {
                    let size = fs::metadata(&fpath).map_or(0, |m| m.len());
                    index
                        .letters
                        .entry(box_id)
                        .or_default()
                        .insert((at, id), size);
                } else if file.ends_with(".tmp") {
                    let _ = fs::remove_file(&fpath);
                }
            }
        }
        for (name, path) in entries(&dir.join("forums")) {
            let Some(forum) = unhex32(&name) else {
                continue;
            };
            for (file, fpath) in entries(&path) {
                if file == "keep" {
                    index.forums.insert(forum);
                } else if let Some(key) = parse_post_name(&file) {
                    index.posts.entry(forum).or_default().insert(key);
                } else if file.ends_with(".tmp") {
                    let _ = fs::remove_file(&fpath);
                }
            }
        }
        Ok(Self {
            dir,
            index: Mutex::new(index),
        })
    }

    fn box_dir(&self, box_id: &[u8; 32]) -> PathBuf {
        self.dir.join("boxes").join(hex(box_id))
    }

    fn forum_dir(&self, forum: &[u8; 32]) -> PathBuf {
        self.dir.join("forums").join(hex(forum))
    }
}

impl Store for FsStore {
    fn register(&self, box_id: &[u8; 32], reg: &Registration) -> Result<(), StoreError> {
        let dir = self.box_dir(box_id);
        fs::create_dir_all(&dir).map_err(|e| err(&e))?;
        write_atomic(&dir.join("reg"), &reg_bytes(reg)).map_err(|e| err(&e))?;
        lock(&self.index).regs.insert(*box_id, reg.clone());
        Ok(())
    }

    fn registration(&self, box_id: &[u8; 32]) -> Option<Registration> {
        lock(&self.index).regs.get(box_id).cloned()
    }

    fn box_count(&self) -> usize {
        lock(&self.index).regs.len()
    }

    fn boxes_of(&self, account: &AccountBytes) -> Vec<([u8; 32], u32)> {
        let index = lock(&self.index);
        let mine = index.regs.iter().filter(|(_, r)| &r.account == account);
        mine.map(|(k, r)| (*k, r.until_day)).collect()
    }

    fn close(&self, box_id: &[u8; 32]) {
        let mut index = lock(&self.index);
        index.regs.remove(box_id);
        index.letters.remove(box_id);
        let _ = fs::remove_dir_all(self.box_dir(box_id));
    }

    fn put(&self, box_id: &[u8; 32], item: &Item) -> Result<(), StoreError> {
        let dir = self.box_dir(box_id);
        fs::create_dir_all(&dir).map_err(|e| err(&e))?;
        write_atomic(&dir.join(letter_name(item.at, &item.id)), &item.sealed)
            .map_err(|e| err(&e))?;
        lock(&self.index)
            .letters
            .entry(*box_id)
            .or_default()
            .insert(
                (item.at, item.id),
                u64::try_from(item.sealed.len()).unwrap_or(u64::MAX),
            );
        Ok(())
    }

    fn has(&self, box_id: &[u8; 32], id: &[u8; 32]) -> bool {
        lock(&self.index)
            .letters
            .get(box_id)
            .is_some_and(|m| m.keys().any(|(_, i)| i == id))
    }

    fn box_bytes(&self, box_id: &[u8; 32]) -> u64 {
        lock(&self.index)
            .letters
            .get(box_id)
            .map_or(0, |m| m.values().copied().fold(0u64, u64::saturating_add))
    }

    fn list(&self, box_id: &[u8; 32], skip: usize, max: usize) -> Vec<Item> {
        let keys: Vec<(u64, [u8; 32])> = lock(&self.index)
            .letters
            .get(box_id)
            .map(|m| m.keys().skip(skip).take(max).copied().collect())
            .unwrap_or_default();
        let dir = self.box_dir(box_id);
        keys.into_iter()
            .filter_map(|(at, id)| {
                let sealed = fs::read(dir.join(letter_name(at, &id))).ok()?;
                Some(Item { id, at, sealed })
            })
            .collect()
    }

    fn remove(&self, box_id: &[u8; 32], ids: &[[u8; 32]]) -> usize {
        let dir = self.box_dir(box_id);
        let mut index = lock(&self.index);
        let Some(m) = index.letters.get_mut(box_id) else {
            return 0;
        };
        let gone: Vec<(u64, [u8; 32])> =
            m.keys().filter(|(_, i)| ids.contains(i)).copied().collect();
        for k in &gone {
            let _ = fs::remove_file(dir.join(letter_name(k.0, &k.1)));
            m.remove(k);
        }
        gone.len()
    }

    fn expire(&self, before: u64, today: u32) -> usize {
        let mut index = lock(&self.index);
        let mut gone = 0usize;
        let boxes: Vec<[u8; 32]> = index.letters.keys().copied().collect();
        for b in boxes {
            let dir = self.box_dir(&b);
            if let Some(m) = index.letters.get_mut(&b) {
                let old: Vec<(u64, [u8; 32])> =
                    m.keys().filter(|(at, _)| *at < before).copied().collect();
                for k in old {
                    let _ = fs::remove_file(dir.join(letter_name(k.0, &k.1)));
                    m.remove(&k);
                    gone = gone.saturating_add(1);
                }
            }
        }
        let ended: Vec<[u8; 32]> = index
            .regs
            .iter()
            .filter(|(_, r)| r.until_day < today)
            .map(|(k, _)| *k)
            .collect();
        for b in ended {
            index.regs.remove(&b);
            if let Some(m) = index.letters.remove(&b) {
                gone = gone.saturating_add(m.len());
            }
            let _ = fs::remove_dir_all(self.box_dir(&b));
        }
        gone
    }

    fn keep_forum(&self, forum: &[u8; 32]) -> bool {
        let mut index = lock(&self.index);
        if index.forums.contains(forum) {
            return false;
        }
        let dir = self.forum_dir(forum);
        if fs::create_dir_all(&dir).is_err() || write_atomic(&dir.join("keep"), &[]).is_err() {
            return false;
        }
        index.forums.insert(*forum)
    }

    fn forums(&self) -> Vec<[u8; 32]> {
        lock(&self.index).forums.iter().copied().collect()
    }

    fn put_post(&self, forum: &[u8; 32], id: &[u8; 32], day: u32, bytes: &[u8]) -> bool {
        let mut index = lock(&self.index);
        if index
            .posts
            .get(forum)
            .is_some_and(|s| s.contains(&(day, *id)))
        {
            return false;
        }
        let dir = self.forum_dir(forum);
        if fs::create_dir_all(&dir).is_err()
            || write_atomic(&dir.join(post_name(day, id)), bytes).is_err()
        {
            return false;
        }
        index.posts.entry(*forum).or_default().insert((day, *id))
    }

    fn posts_since(&self, forum: &[u8; 32], since_day: u32) -> Vec<Vec<u8>> {
        let keys: Vec<(u32, [u8; 32])> = lock(&self.index)
            .posts
            .get(forum)
            .map(|s| s.range((since_day, [0; 32])..).copied().collect())
            .unwrap_or_default();
        let dir = self.forum_dir(forum);
        keys.into_iter()
            .filter_map(|(day, id)| fs::read(dir.join(post_name(day, &id))).ok())
            .collect()
    }

    fn expire_posts(&self, before_day: u32) -> usize {
        let mut index = lock(&self.index);
        let mut gone = 0usize;
        let forums: Vec<[u8; 32]> = index.posts.keys().copied().collect();
        for f in forums {
            let dir = self.forum_dir(&f);
            if let Some(s) = index.posts.get_mut(&f) {
                let keep = s.split_off(&(before_day, [0; 32]));
                for (day, id) in s.iter() {
                    let _ = fs::remove_file(dir.join(post_name(*day, id)));
                }
                gone = gone.saturating_add(s.len());
                *s = keep;
            }
        }
        gone
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_round_trip_and_sort_oldest_first() {
        let id = [7u8; 32];
        assert_eq!(parse_letter_name(&letter_name(5, &id)), Some((5, id)));
        assert_eq!(parse_post_name(&post_name(9, &id)), Some((9, id)));
        assert!(letter_name(9, &id) < letter_name(10, &[0; 32]));
        assert!(unhex32("zz").is_none());
    }
}
