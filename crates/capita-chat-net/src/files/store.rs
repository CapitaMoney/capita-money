// SPDX-License-Identifier: AGPL-3.0-only
//! Where pieces are kept. A store does not check what it is given or gives;
//! [`good_piece`] does, whenever something is read: a disk that lost a
//! piece only makes that piece missing again.

use std::collections::BTreeMap;
use std::sync::Mutex;

use super::{FileId, Held, PieceList};
use crate::node::lock;

/// Why a file is not kept.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StoreError {
    /// No room for it.
    Full,
    /// It could not be written.
    Broken(String),
}

impl core::fmt::Display for StoreError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::Full => f.write_str("no room for the file"),
            Self::Broken(e) => f.write_str(e),
        }
    }
}

/// Files by name, in pieces, also half ones.
pub trait FileStore: Send + Sync + 'static {
    /// All files, also half ones.
    fn ids(&self) -> Vec<FileId>;
    /// The list of a file.
    fn list(&self, id: &FileId) -> Option<PieceList>;
    /// Which pieces of it are here.
    fn held(&self, id: &FileId) -> Option<Held>;
    /// Makes room for a file. One that is here already stays as it is.
    ///
    /// # Errors
    /// No room, or it cannot be written.
    fn begin(&self, list: &PieceList) -> Result<(), StoreError>;
    /// The bytes of a piece, unchecked.
    fn piece(&self, id: &FileId, index: u32) -> Option<Vec<u8>>;
    /// Keeps a piece of a file that was begun.
    ///
    /// # Errors
    /// The file is gone, or it cannot be written.
    fn put(&self, id: &FileId, index: u32, bytes: &[u8]) -> Result<(), StoreError>;
    /// Notes that a piece is not here after all.
    fn lose(&self, id: &FileId, index: u32);
    /// Forgets a file.
    fn remove(&self, id: &FileId);
}

/// A piece of a store that is what the list says; one that is not is noted
/// as missing.
pub fn good_piece<S: FileStore>(
    store: &S,
    id: &FileId,
    list: &PieceList,
    index: u32,
) -> Option<Vec<u8>> {
    let bytes = store.piece(id, index)?;
    if list.holds(index, &bytes) {
        return Some(bytes);
    }
    tracing::warn!("a piece was spoilt and is asked for again");
    store.lose(id, index);
    None
}

/// One whole file in memory, to give away and nothing else.
#[derive(Debug)]
pub struct Whole {
    id: FileId,
    list: PieceList,
    bytes: Vec<u8>,
}

impl Whole {
    /// This file.
    ///
    /// # Errors
    /// It is empty, or has more than [`super::MAX_PIECES`] pieces.
    pub fn new(bytes: Vec<u8>) -> std::io::Result<Self> {
        let list = PieceList::of(bytes.as_slice())?;
        let id = list.id();
        Ok(Self { id, list, bytes })
    }

    /// Its name.
    #[must_use]
    pub fn id(&self) -> FileId {
        self.id
    }
}

impl FileStore for Whole {
    fn ids(&self) -> Vec<FileId> {
        vec![self.id]
    }
    fn list(&self, id: &FileId) -> Option<PieceList> {
        (*id == self.id).then(|| self.list.clone())
    }
    fn held(&self, id: &FileId) -> Option<Held> {
        (*id == self.id).then(|| Held::all(self.list.count()))
    }
    fn begin(&self, _: &PieceList) -> Result<(), StoreError> {
        Err(StoreError::Full)
    }
    fn piece(&self, id: &FileId, index: u32) -> Option<Vec<u8>> {
        let at = usize::try_from(super::start_of(index)).ok()?;
        let end = at.checked_add(self.list.len_of(index))?;
        let piece = self.bytes.get(at..end).filter(|p| !p.is_empty())?;
        (*id == self.id).then(|| piece.to_vec())
    }
    fn put(&self, _: &FileId, _: u32, _: &[u8]) -> Result<(), StoreError> {
        Err(StoreError::Full)
    }
    fn lose(&self, _: &FileId, _: u32) {}
    fn remove(&self, _: &FileId) {}
}

type Pieces = BTreeMap<u32, Vec<u8>>;

/// Files in memory (the browser, tests).
#[derive(Debug)]
pub struct MemoryFiles {
    files: Mutex<BTreeMap<FileId, (PieceList, Pieces)>>,
    most: u64,
}

impl MemoryFiles {
    /// Room for `most` bytes.
    #[must_use]
    pub fn new(most: u64) -> Self {
        Self {
            files: Mutex::default(),
            most,
        }
    }
}

impl FileStore for MemoryFiles {
    fn ids(&self) -> Vec<FileId> {
        lock(&self.files).keys().copied().collect()
    }
    fn list(&self, id: &FileId) -> Option<PieceList> {
        lock(&self.files).get(id).map(|(list, _)| list.clone())
    }
    fn held(&self, id: &FileId) -> Option<Held> {
        let files = lock(&self.files);
        let (list, pieces) = files.get(id)?;
        let mut held = Held::none(list.count());
        pieces.keys().for_each(|i| held.set(*i, true));
        Some(held)
    }
    fn begin(&self, list: &PieceList) -> Result<(), StoreError> {
        let mut files = lock(&self.files);
        let id = list.id();
        if files.contains_key(&id) {
            return Ok(());
        }
        let used = files.values().map(|(l, _)| l.bytes());
        let all = used.fold(list.bytes(), u64::saturating_add);
        if all > self.most {
            return Err(StoreError::Full);
        }
        files.insert(id, (list.clone(), Pieces::new()));
        Ok(())
    }
    fn piece(&self, id: &FileId, index: u32) -> Option<Vec<u8>> {
        lock(&self.files).get(id)?.1.get(&index).cloned()
    }
    fn put(&self, id: &FileId, index: u32, bytes: &[u8]) -> Result<(), StoreError> {
        let mut files = lock(&self.files);
        let gone = || StoreError::Broken("the file is gone".into());
        let (_, pieces) = files.get_mut(id).ok_or_else(gone)?;
        pieces.insert(index, bytes.to_vec());
        Ok(())
    }
    fn lose(&self, id: &FileId, index: u32) {
        if let Some((_, pieces)) = lock(&self.files).get_mut(id) {
            pieces.remove(&index);
        }
    }
    fn remove(&self, id: &FileId) {
        lock(&self.files).remove(id);
    }
}
