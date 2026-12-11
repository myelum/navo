//! Column storage, entry identities and paths for the shared name index.

mod change;
mod children;
mod compact;
mod flags;
mod folder_lookup;
mod growth;
mod memory;
mod remove;
mod restore;
mod search_storage;
mod sizes;
mod totals;

use std::ops::Range;

use crate::fuzzy::{Fuzzy, Match};

pub use change::TableChange;
use children::{AddedEntry, Children, MovedEntry};
pub use flags::Flags;
pub(crate) use flags::StoredFlags;
pub use folder_lookup::{FolderLookup, FolderLookupExpired};
pub use memory::TableMemory;
pub(crate) use sizes::SizeColumn;
pub use totals::Totals;

pub const NO_PARENT: u32 = u32::MAX;
const MAX_DEPTH: usize = 4096;
const NAME_END: char = '\0';

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum TableError {
    #[error("the name table is full")]
    Full,
    #[error("entry {0} does not exist")]
    UnknownId(u32),
    #[error("file reference {0} does not have a live table entry")]
    UnknownFileReference(u128),
    #[error("entry {0} would become its own ancestor")]
    Cycle(u32),
}

#[derive(Debug, Clone)]
pub struct NameTable {
    names: String,
    /// Live name bytes including terminators, computed on demand for restored tables.
    live_names: Option<u64>,
    offsets: Vec<u32>,
    parents: Vec<u32>,
    flags: Vec<StoredFlags>,
    children: Children,
    bytes: SizeColumn,
    counts: Vec<(u32, [u32; 2])>,
    live: usize,
}

fn clean(name: &str) -> &str {
    name.split(NAME_END).next().unwrap_or_default()
}

impl Default for NameTable {
    fn default() -> Self {
        Self::with_capacity(0, 0)
    }
}

impl NameTable {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_capacity(entries: usize, name_bytes: usize) -> Self {
        Self {
            names: String::with_capacity(name_bytes),
            live_names: Some(0),
            offsets: Vec::with_capacity(entries),
            parents: Vec::with_capacity(entries),
            flags: Vec::with_capacity(entries),
            children: Children::with_capacity(entries),
            bytes: SizeColumn::with_capacity(entries),
            counts: Vec::new(),
            live: 0,
        }
    }

    pub fn len(&self) -> usize {
        self.live
    }

    pub fn is_empty(&self) -> bool {
        self.live == 0
    }

    pub fn slots(&self) -> u32 {
        self.offsets.len() as u32
    }

    pub fn shrink_to_fit(&mut self) {
        self.names.shrink_to_fit();
        self.offsets.shrink_to_fit();
        self.parents.shrink_to_fit();
        self.flags.shrink_to_fit();
        self.children.shrink_to_fit();
        self.bytes.shrink_to_fit();
        self.counts.shrink_to_fit();
    }

    pub(crate) fn raw_parts(&self) -> (&str, &[u32], &[u32], &[StoredFlags]) {
        (&self.names, &self.offsets, &self.parents, &self.flags)
    }

    pub fn push(&mut self, parent: u32, name: &str, flags: Flags) -> Result<u32, TableError> {
        let id = self.slots();
        if id == NO_PARENT {
            return Err(TableError::Full);
        }
        if parent == id {
            return Err(TableError::Cycle(id));
        }
        let name = clean(name);
        let offset = self.append_name(name)?;
        if let Some(live) = &mut self.live_names {
            *live += name.len() as u64 + 1;
        }
        growth::grow_column(&mut self.offsets);
        self.offsets.push(offset);
        growth::grow_column(&mut self.parents);
        self.parents.push(parent);
        growth::grow_column(&mut self.flags);
        self.flags.push(Flags::from_stored(flags.stored()).stored());
        self.bytes.push(0);
        let is_folder = flags.contains(Flags::FOLDER);
        if is_folder {
            growth::grow_column(&mut self.counts);
            self.counts.push((id, [0; 2]));
        }
        let parent_is_folder = self.is_live_folder(parent);
        let entry = AddedEntry {
            id,
            parent,
            is_folder,
            parent_is_folder,
            slots: self.parents.len(),
        };
        let flags_slice = &self.flags;
        let ready = self.children.add(entry, &self.parents, |child| {
            Flags::is_live_folder(flags_slice[child as usize])
        });
        self.live += 1;
        if !ready.is_empty() {
            let mut descendants = Totals::default();
            for child in ready {
                let totals = self.contribution(child);
                descendants.bytes += totals.bytes;
                descendants.files += totals.files;
                descendants.folders += totals.folders;
            }
            self.bytes.set(id, descendants.bytes);
            if let Some(counts) = self.folder_counts_mut(id) {
                *counts = [descendants.files, descendants.folders];
            }
        }
        let contribution = self.contribution(id);
        self.adjust_ancestors(parent, contribution, true);
        Ok(id)
    }

    pub fn rename(&mut self, id: u32, parent: u32, name: &str) -> Result<(), TableError> {
        if !self.is_live(id) {
            return Err(TableError::UnknownId(id));
        }
        if parent == id || self.is_ancestor(id, parent) {
            return Err(TableError::Cycle(id));
        }
        let name = clean(name);
        let previous = self.name_unchecked(id);
        if previous != name {
            let previous_len = previous.len() as u64;
            self.offsets[id as usize] = self.append_name(name)?;
            if let Some(live) = &mut self.live_names {
                *live = *live - previous_len + name.len() as u64;
            }
        }
        let contribution = self.contribution(id);
        self.adjust_ancestors(self.parents[id as usize], contribution, false);
        let from = std::mem::replace(&mut self.parents[id as usize], parent);
        let moved = MovedEntry {
            child: id,
            from,
            to: parent,
            is_folder: self.is_live_folder(id),
            from_is_folder: self.is_live_folder(from),
            to_is_folder: self.is_live_folder(parent),
            slots: self.parents.len(),
        };
        self.children.reparent(moved);
        self.adjust_ancestors(parent, contribution, true);
        Ok(())
    }

    pub fn name(&self, id: u32) -> Option<&str> {
        self.is_live(id).then(|| self.name_unchecked(id))
    }

    pub fn flags(&self, id: u32) -> Option<Flags> {
        self.is_live(id)
            .then(|| Flags::from_stored(self.flags[id as usize]))
    }

    /// Tests whether removal of this live entry would follow any child links.
    pub(crate) fn has_children(&self, id: u32) -> bool {
        if !self.is_live(id) {
            return false;
        }
        if self.is_live_folder(id) {
            return self.folder_counts(id) != [0, 0] || self.children.first_child(id).is_some();
        }
        self.children.is_non_folder_parent(id)
    }

    /// Live direct children of `id` (folders and files).
    pub(crate) fn children(&self, id: u32) -> impl Iterator<Item = u32> + '_ {
        let end = if self.has_children(id) {
            self.slots()
        } else {
            0
        };
        (0..end).filter(move |&child| self.is_live(child) && self.parents[child as usize] == id)
    }

    /// Exact live direct child count for sizing a lookup map without rehash spikes, polling
    /// `check` every `check_every` scanned slots when a scan is needed.
    pub(crate) fn direct_child_count_checked<E>(
        &self,
        id: u32,
        check_every: usize,
        check: impl FnMut() -> Result<(), E>,
    ) -> Result<usize, E> {
        if !self.has_children(id) {
            return Ok(0);
        }
        if self.is_live_folder(id) && !self.children.has_non_folder_parents() {
            let [files, folders] = self.folder_counts(id);
            if folders == 0 {
                return Ok(files as usize);
            }
        }
        let mut count = 0usize;
        self.visit_children_checked(id, check_every, check, |_| count += 1)?;
        Ok(count)
    }

    /// Visits live direct children of `id` in a single pass, polling `check` every `check_every`
    /// scanned slots so callers under a write lock can honor deadlines even on sparse folders.
    pub(crate) fn visit_children_checked<E>(
        &self,
        id: u32,
        check_every: usize,
        mut check: impl FnMut() -> Result<(), E>,
        mut visit: impl FnMut(u32),
    ) -> Result<(), E> {
        if !self.has_children(id) {
            return Ok(());
        }
        let step = check_every.max(1);
        for (slot, (&parent, &bits)) in self.parents.iter().zip(&self.flags).enumerate() {
            if slot % step == step - 1 {
                check()?;
            }
            if parent == id && bits & Flags::DELETED == 0 {
                visit(slot as u32);
            }
        }
        Ok(())
    }

    /// Live entries at or below `id`.
    pub(crate) fn subtree_len(&self, id: u32) -> usize {
        if !self.is_live(id) {
            return 0;
        }
        if !self.children.has_non_folder_parents() {
            let [files, folders] = self.folder_counts(id);
            return 1 + files as usize + folders as usize;
        }
        let mut count = 0;
        let mut pending = vec![id];
        while let Some(at) = pending.pop() {
            count += 1;
            pending.extend(self.children(at));
        }
        count
    }

    pub fn parent(&self, id: u32) -> Option<u32> {
        let parent = *self.parents.get(id as usize)?;
        self.is_live(id)
            .then_some(parent)
            .filter(|&p| self.is_live(p))
    }

    pub fn path(&self, id: u32) -> Option<String> {
        self.path_with(id, std::path::MAIN_SEPARATOR)
    }

    pub fn path_with(&self, id: u32, separator: char) -> Option<String> {
        if !self.is_live(id) {
            return None;
        }
        let mut parts = Vec::new();
        let mut current = Some(id);
        while let Some(at) = current {
            if parts.len() >= MAX_DEPTH {
                return None;
            }
            parts.push(self.name_unchecked(at));
            current = self.parent(at);
        }
        parts.reverse();
        Some(parts.join(separator.encode_utf8(&mut [0; 4])))
    }

    pub fn iter(&self) -> impl Iterator<Item = (u32, &str)> {
        self.iter_range(0..self.slots())
    }

    pub fn iter_range(&self, range: Range<u32>) -> impl Iterator<Item = (u32, &str)> {
        let end = range.end.min(self.slots());
        (range.start..end).filter_map(|id| self.name(id).map(|name| (id, name)))
    }

    pub fn scan<'a>(
        &'a self,
        range: Range<u32>,
        fuzzy: &'a mut Fuzzy,
    ) -> impl Iterator<Item = (u32, Match)> + 'a {
        self.iter_range(range)
            .filter_map(|(id, name)| fuzzy.score(name).map(|hit| (id, hit)))
    }

    fn live_ids(&self) -> impl Iterator<Item = u32> + '_ {
        (0..self.slots()).filter(|&id| self.is_live(id))
    }

    fn is_live(&self, id: u32) -> bool {
        self.flags
            .get(id as usize)
            .is_some_and(|bits| bits & Flags::DELETED == 0)
    }

    pub(super) fn is_live_folder(&self, id: u32) -> bool {
        self.flags
            .get(id as usize)
            .is_some_and(|&bits| Flags::is_live_folder(bits))
    }

    fn relink(&mut self) {
        let flags = &self.flags;
        self.children = Children::rebuild(
            &self.parents,
            |id| flags[id as usize] & Flags::DELETED == 0,
            |id| flags[id as usize] & Flags::FOLDER.stored() != 0,
        );
    }

    fn mark_deleted(&mut self, id: u32) {
        if let Some(live) = self.live_names {
            self.live_names = Some(live - (self.name_unchecked(id).len() as u64 + 1));
        }
        self.flags[id as usize] |= Flags::DELETED;
        self.bytes.set(id, 0);
        if let Some(counts) = self.folder_counts_mut(id) {
            *counts = [0; 2];
        }
        self.children.remove_non_folder_parent(id);
        self.live -= 1;
    }

    /// Counts and caches the live name bytes when a restored table first needs them.
    fn live_names_bytes(&mut self) -> u64 {
        if let Some(live) = self.live_names {
            return live;
        }
        let live = self
            .live_ids()
            .map(|id| self.name_unchecked(id).len() as u64 + 1)
            .sum();
        self.live_names = Some(live);
        live
    }

    /// Reclaims old names once the copy is amortized by at least a quarter of the live bytes.
    /// Preserves entry IDs, so the journal's FRN map and the other columns stay in place.
    pub(crate) fn reclaim_names(&mut self) {
        let live = usize::try_from(self.live_names_bytes()).unwrap_or(usize::MAX);
        let stale = self.names.len().saturating_sub(live);
        if stale < (live / 4).max(1024 * 1024) {
            return;
        }

        let mut names = String::new();
        if names.try_reserve_exact(live.max(1)).is_err() {
            return;
        }
        for id in 0..self.slots() {
            let offset = if self.is_live(id) {
                let offset = names.len() as u32;
                names.push_str(self.name_unchecked(id));
                names.push(NAME_END);
                offset
            } else {
                // Snapshot validation requires a valid name offset even for deleted slots.
                0
            };
            self.offsets[id as usize] = offset;
        }
        if names.is_empty() && self.slots() != 0 {
            names.push(NAME_END);
        }
        self.names = names;
    }

    fn append_name(&mut self, name: &str) -> Result<u32, TableError> {
        let offset = u32::try_from(self.names.len()).map_err(|_| TableError::Full)?;
        let end = self.names.len() + name.len() + NAME_END.len_utf8();
        u32::try_from(end).map_err(|_| TableError::Full)?;
        growth::grow_names(&mut self.names, name.len() + 1);
        self.names.push_str(name);
        self.names.push(NAME_END);
        Ok(offset)
    }

    fn name_unchecked(&self, id: u32) -> &str {
        let rest = self
            .names
            .get(self.offsets[id as usize] as usize..)
            .unwrap_or_default();
        rest.split(NAME_END).next().unwrap_or_default()
    }

    fn is_ancestor(&self, ancestor: u32, of: u32) -> bool {
        let mut current = of;
        for _ in 0..MAX_DEPTH {
            if current == ancestor {
                return true;
            }
            match self.parents.get(current as usize) {
                Some(&parent) => current = parent,
                None => return false,
            }
        }
        false
    }
}

#[cfg(test)]
mod tests;
