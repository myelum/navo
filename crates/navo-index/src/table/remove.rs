//! Subtree removal for [`NameTable`] with folder-only child links.

use super::{Flags, NameTable};

impl NameTable {
    pub fn remove(&mut self, id: u32) -> usize {
        if !self.is_live(id) {
            return 0;
        }
        let parent = self.parents[id as usize];
        let is_folder = self.is_live_folder(id);
        let contribution = self.contribution(id);
        self.adjust_ancestors(parent, contribution, false);
        self.children.detach_removed(
            id,
            parent,
            is_folder,
            self.is_live_folder(parent),
            self.parents.len(),
        );
        if !is_folder && !self.children.is_non_folder_parent(id) {
            self.mark_deleted(id);
            return 1;
        }
        self.remove_subtree(id, is_folder, contribution.files > 0)
    }

    fn remove_subtree(&mut self, root: u32, root_is_folder: bool, has_files: bool) -> usize {
        let mut deleted_parents = Vec::new();
        let mut queue = vec![root];
        let mut removed = 0;
        let mut need_file_scan = has_files || !root_is_folder;
        while let Some(at) = queue.pop() {
            if !self.is_live(at) {
                continue;
            }
            if !need_file_scan
                && (self.folder_counts(at)[0] > 0 || self.children.is_non_folder_parent(at))
            {
                need_file_scan = true;
            }
            deleted_parents.push(at);
            self.mark_deleted(at);
            removed += 1;
            queue.extend(self.children.of(at));
            self.push_non_folder_children(at, &mut queue, &mut need_file_scan);
        }
        if need_file_scan {
            removed += self.remove_descendant_files(&deleted_parents);
        }
        removed
    }

    fn push_non_folder_children(
        &self,
        parent: u32,
        queue: &mut Vec<u32>,
        need_file_scan: &mut bool,
    ) {
        if !self.children.has_non_folder_parents() {
            return;
        }
        for nf in self.children.non_folder_parent_ids() {
            if self.is_live(nf) && self.parents[nf as usize] == parent {
                queue.push(nf);
                *need_file_scan = true;
            }
        }
    }

    fn remove_descendant_files(&mut self, deleted_parents: &[u32]) -> usize {
        let matches = self.find_descendant_files(deleted_parents);
        for &slot in &matches {
            self.mark_deleted(slot);
        }
        matches.len()
    }

    fn find_descendant_files(&self, deleted_parents: &[u32]) -> Vec<u32> {
        if let &[single] = deleted_parents {
            return self
                .parents
                .iter()
                .zip(&self.flags)
                .enumerate()
                .filter(|&(_, (&parent, &bits))| parent == single && bits & Flags::DELETED == 0)
                .map(|(slot, _)| slot as u32)
                .collect();
        }
        let mut matches = Vec::new();
        let Some((lo, hi)) = parent_range(deleted_parents) else {
            return matches;
        };
        let span = (hi - lo) as usize + 1;
        let mut bits = vec![0u64; span.div_ceil(64)];
        for &parent in deleted_parents {
            let offset = (parent - lo) as usize;
            bits[offset >> 6] |= 1u64 << (offset & 63);
        }
        let width = hi - lo;
        for (slot, (&parent, &flag)) in self.parents.iter().zip(&self.flags).enumerate() {
            let offset = parent.wrapping_sub(lo);
            if offset <= width
                && flag & Flags::DELETED == 0
                && (bits[(offset as usize) >> 6] & (1u64 << (offset & 63))) != 0
            {
                matches.push(slot as u32);
            }
        }
        matches
    }
}

fn parent_range(parents: &[u32]) -> Option<(u32, u32)> {
    let mut iter = parents.iter().copied();
    let first = iter.next()?;
    let (mut lo, mut hi) = (first, first);
    for id in iter {
        lo = lo.min(id);
        hi = hi.max(id);
    }
    Some((lo, hi))
}
