//! Maintains file sizes and folder aggregates for full name tables.

use serde::{Deserialize, Serialize};

use super::{Flags, NO_PARENT, NameTable, SizeColumn, TableError};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Totals {
    pub bytes: u64,
    pub files: u32,
    pub folders: u32,
}

impl NameTable {
    /// Returns live entry bytes, or None when the ID or retained size column is absent.
    pub fn size(&self, id: u32) -> Option<u64> {
        self.is_live(id).then(|| self.bytes.get(id)).flatten()
    }

    /// Returns live folder aggregates, or None when the folder or totals are absent.
    pub fn totals(&self, id: u32) -> Option<Totals> {
        let bytes = self.size(id)?;
        self.flags(id)?.contains(Flags::FOLDER).then(|| {
            let [files, folders] = self.folder_counts(id);
            Totals {
                bytes,
                files,
                folders,
            }
        })
    }

    pub fn set_size(&mut self, id: u32, bytes: u64) -> Result<(), TableError> {
        let flags = self.flags(id).ok_or(TableError::UnknownId(id))?;
        if flags.contains(Flags::FOLDER) {
            return Ok(());
        }
        let old = self.bytes.set(id, bytes);
        self.adjust_ancestors(
            self.parents[id as usize],
            Totals {
                bytes: bytes.abs_diff(old),
                ..Totals::default()
            },
            bytes >= old,
        );
        Ok(())
    }

    /// Writes `flags`, keeping the folder counts column and ancestor totals in step.
    pub(super) fn set_flags(&mut self, id: u32, flags: Flags) {
        let at = id as usize;
        let was_folder = self.flags[at] & Flags::FOLDER.stored() != 0;
        let is_folder = flags.stored() & Flags::FOLDER.stored() != 0;
        if was_folder == is_folder {
            self.flags[at] = flags.stored();
        } else if is_folder {
            self.promote_to_folder(id, flags);
        } else if !self.has_children(id) {
            self.demote_empty_folder(id, flags);
        } else {
            // A demoted folder with live children is refused on load; keep its totals as today.
            let direct_files = (0..self.slots())
                .filter(|&child| {
                    self.is_live(child)
                        && !self.is_live_folder(child)
                        && self.parents[child as usize] == id
                })
                .count() as u32;
            let parent = self.parents[at];
            self.flags[at] = flags.stored();
            self.children.demote_non_empty(
                id,
                parent,
                direct_files,
                self.is_live_folder(parent),
                self.parents.len(),
            );
        }
    }

    fn promote_to_folder(&mut self, id: u32, flags: Flags) {
        let at = id as usize;
        let parent = self.parents[at];
        let descendants = self.child_totals(id);
        let old = self.contribution(id);
        self.adjust_ancestors(parent, old, false);
        let child_counts = Totals {
            files: descendants.files,
            folders: descendants.folders,
            ..Totals::default()
        };
        self.adjust_ancestors(parent, child_counts, false);
        self.bytes.set(id, descendants.bytes);
        self.flags[at] = flags.stored();
        self.put_counts(id, [descendants.files, descendants.folders]);
        self.children
            .promote(id, parent, self.is_live_folder(parent), self.parents.len());
        let new = self.contribution(id);
        self.adjust_ancestors(parent, new, true);
    }

    fn demote_empty_folder(&mut self, id: u32, flags: Flags) {
        let at = id as usize;
        let parent = self.parents[at];
        let old = self.contribution(id);
        self.adjust_ancestors(parent, old, false);
        self.take_counts(id);
        self.flags[at] = flags.stored();
        self.children
            .demote_empty(id, parent, self.is_live_folder(parent), self.parents.len());
        let new = self.contribution(id);
        self.adjust_ancestors(parent, new, true);
    }

    fn child_totals(&self, id: u32) -> Totals {
        let mut totals = Totals::default();
        for child in self.children(id) {
            let child = self.contribution(child);
            totals.bytes += child.bytes;
            totals.files += child.files;
            totals.folders += child.folders;
        }
        totals
    }

    fn put_counts(&mut self, id: u32, counts: [u32; 2]) {
        match self.counts.binary_search_by_key(&id, |&(slot, _)| slot) {
            Ok(at) => self.counts[at].1 = counts,
            Err(at) => {
                super::growth::grow_column(&mut self.counts);
                self.counts.insert(at, (id, counts));
            }
        }
    }

    fn take_counts(&mut self, id: u32) {
        if let Ok(at) = self.counts.binary_search_by_key(&id, |&(slot, _)| slot) {
            self.counts.remove(at);
        }
    }

    pub(super) fn contribution(&self, id: u32) -> Totals {
        let folder = self
            .flags(id)
            .is_some_and(|flags| flags.contains(Flags::FOLDER));
        let [files, folders] = if folder {
            self.folder_counts(id)
        } else {
            [0; 2]
        };
        Totals {
            bytes: self.bytes.at(id),
            files: files + u32::from(!folder),
            folders: folders + u32::from(folder),
        }
    }

    pub(super) fn adjust_ancestors(&mut self, mut id: u32, totals: Totals, add: bool) {
        for _ in 0..self.slots() {
            if !self.is_live(id) {
                break;
            }
            if add {
                self.bytes.add_saturating(id, totals.bytes);
            } else {
                self.bytes.sub_saturating(id, totals.bytes);
            }
            // A byte-only change skips the binary search for the folder's counts.
            if (totals.files != 0 || totals.folders != 0)
                && let Some(counts) = self.folder_counts_mut(id)
            {
                adjust_counts(counts, totals, add);
            }
            id = self.parents[id as usize];
        }
    }

    pub(super) fn folder_counts(&self, id: u32) -> [u32; 2] {
        if self.flags[id as usize] & Flags::FOLDER.stored() == 0 {
            return [0; 2];
        }
        self.counts
            .binary_search_by_key(&id, |&(slot, _)| slot)
            .map_or([0; 2], |at| self.counts[at].1)
    }

    pub(super) fn folder_counts_mut(&mut self, id: u32) -> Option<&mut [u32; 2]> {
        if self.flags[id as usize] & Flags::FOLDER.stored() == 0 {
            return None;
        }
        let at = self
            .counts
            .binary_search_by_key(&id, |&(slot, _)| slot)
            .ok()?;
        Some(&mut self.counts[at].1)
    }

    pub(crate) fn stored_totals(
        &self,
    ) -> (
        impl Iterator<Item = u64> + '_,
        impl Iterator<Item = [u32; 2]> + '_,
    ) {
        (
            self.bytes.iter(),
            (0..self.slots()).map(|id| self.folder_counts(id)),
        )
    }

    pub(crate) fn restore_totals(
        &mut self,
        bytes: impl Into<SizeColumn>,
        folder_counts: Vec<(u32, [u32; 2])>,
    ) -> bool {
        self.bytes = bytes.into();
        // Only live folders get rebuilt, so only their stored sums need keeping for the check.
        let mut stored = Vec::new();
        if stored.try_reserve_exact(folder_counts.len()).is_err() {
            return false;
        }
        for &(id, _) in &folder_counts {
            let Some(value) = self.bytes.get(id) else {
                return false;
            };
            stored.push(value);
        }
        if !self.rebuild_totals() {
            return false;
        }
        self.counts == folder_counts
            && folder_counts
                .iter()
                .map(|&(id, _)| self.bytes.at(id))
                .eq(stored)
    }

    #[cfg(test)]
    pub(crate) fn sparse_counts(&self) -> Vec<(u32, [u32; 2])> {
        self.counts
            .iter()
            .copied()
            .filter(|&(id, _)| Flags::is_live_folder(self.flags[id as usize]))
            .collect()
    }

    #[cfg(test)]
    fn counted_folders(&self) -> impl Iterator<Item = u32> + '_ {
        self.live_ids()
            .filter(|&id| self.flags[id as usize] & Flags::FOLDER.stored() != 0)
    }

    /// Recomputes folder sums by accumulating direct files into their parents and then doing a
    /// zero-scratch post-order walk of the folder-only child lists.
    /// Returns `false` when the lists do not form one tree over every live entry.
    pub(super) fn rebuild_totals(&mut self) -> bool {
        let folders = self
            .flags
            .iter()
            .filter(|&&bits| Flags::is_live_folder(bits))
            .count();
        self.counts.clear();
        if self.counts.try_reserve_exact(folders).is_err() {
            return false;
        }
        self.counts.extend(
            (0u32..)
                .zip(&self.flags)
                .filter(|&(_, &bits)| Flags::is_live_folder(bits))
                .map(|(id, _)| (id, [0; 2])),
        );
        let flags = &self.flags;
        self.bytes
            .zero_folders(&self.counts, |id| Flags::is_live_folder(flags[id as usize]));
        if self.slots() == 0 || (!self.is_live(0) && self.live == 0) {
            return true;
        }
        if !self.is_live_folder(0) || self.parents[0] != NO_PARENT {
            return false;
        }
        let Some(files_seen) = self.accumulate_files() else {
            return false;
        };
        self.walk_totals(files_seen)
    }

    fn accumulate_files(&mut self) -> Option<usize> {
        let mut seen = 0usize;
        let mut cached: Option<(u32, usize)> = None;
        for id in 0..self.slots() {
            let bits = self.flags[id as usize];
            if bits & Flags::DELETED != 0 || Flags::is_live_folder(bits) {
                continue;
            }
            let parent = self.parents[id as usize];
            if !self.is_live_folder(parent) {
                return None;
            }
            let pos = match cached {
                Some((key, at)) if key == parent => at,
                _ => {
                    let at = self
                        .counts
                        .binary_search_by_key(&parent, |&(slot, _)| slot)
                        .ok()?;
                    cached = Some((parent, at));
                    at
                }
            };
            let bytes = self.bytes.at(id);
            self.bytes.add_saturating(parent, bytes);
            self.counts[pos].1[0] = self.counts[pos].1[0].saturating_add(1);
            seen += 1;
        }
        Some(seen)
    }

    fn walk_totals(&mut self, files_seen: usize) -> bool {
        // Each live folder is entered once and left once.
        let mut steps = 2 * self.counts.len() + 2;
        let (mut id, mut visited_folders, mut descend) = (0u32, 0usize, true);
        while take_step(&mut steps) {
            match descend.then(|| self.children.first_child(id)).flatten() {
                Some(child) if self.folder_linked_under(child, id) => {
                    id = child;
                    continue;
                }
                Some(_) => return false,
                None => {}
            }
            visited_folders += 1;
            if id == 0 {
                return visited_folders == self.counts.len()
                    && visited_folders + files_seen == self.live;
            }
            let parent = self.parents[id as usize];
            self.add_folder_to_parent(id, parent);
            match self.children.checked_next_sibling(id) {
                Some(Ok(next)) if self.folder_linked_under(next, parent) => {
                    (id, descend) = (next, true);
                }
                Some(_) => return false,
                None => (id, descend) = (parent, false),
            }
        }
        false
    }

    fn folder_linked_under(&self, child: u32, parent: u32) -> bool {
        self.is_live_folder(child) && self.parents[child as usize] == parent
    }

    /// Saturating, so a corrupt list that revisits entries cannot overflow before it is caught.
    fn add_folder_to_parent(&mut self, id: u32, parent: u32) {
        let [files, folders] = self.folder_counts(id);
        let bytes = self.bytes.at(id);
        self.bytes.add_saturating(parent, bytes);
        if let Some(counts) = self.folder_counts_mut(parent) {
            counts[0] = counts[0].saturating_add(files);
            counts[1] = counts[1].saturating_add(folders).saturating_add(1);
        }
    }
}

fn take_step(steps: &mut usize) -> bool {
    *steps = steps.saturating_sub(1);
    *steps > 0
}

fn adjust_counts(counts: &mut [u32; 2], totals: Totals, add: bool) {
    if add {
        counts[0] += totals.files;
        counts[1] += totals.folders;
    } else {
        counts[0] = counts[0].saturating_sub(totals.files);
        counts[1] = counts[1].saturating_sub(totals.folders);
    }
}

#[cfg(test)]
#[path = "totals_tests.rs"]
mod tests;
