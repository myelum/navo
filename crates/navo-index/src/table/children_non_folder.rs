//! Non-folder parent tracking and folder-flag transitions for [`Children`].

use super::super::NO_PARENT;
use super::super::growth::grow_column;
use super::{Children, NO_LINK};

impl Children {
    /// Promotes a live non-folder to a folder, migrating any extra head and linking under `parent`.
    pub(in super::super) fn promote(
        &mut self,
        id: u32,
        parent: u32,
        parent_is_folder: bool,
        slots: usize,
    ) {
        let inherited = self
            .extra_row(id)
            .ok()
            .map_or(NO_LINK, |at| self.extra_heads.remove(at).1);
        let row = self.ensure_node(id);
        if inherited != NO_LINK {
            self.nodes[row].first_child = inherited;
        }
        self.remove_non_folder_parent(id);
        if parent as usize >= slots {
            if parent != NO_PARENT && !self.waiting.contains(&id) {
                self.waiting.push(id);
            }
            return;
        }
        if !parent_is_folder {
            self.dec_non_folder_parent(parent);
        }
        self.attach_folder(row, id, parent, parent_is_folder);
    }

    /// Demotes an empty live folder to a file and drops its row.
    pub(in super::super) fn demote_empty(
        &mut self,
        id: u32,
        parent: u32,
        parent_is_folder: bool,
        slots: usize,
    ) {
        self.detach_folder(id, parent, slots);
        if let Ok(row) = self.row(id) {
            self.nodes.remove(row);
        }
        self.attach_file(id, parent, parent_is_folder, slots);
    }

    /// Demotes a non-empty folder: detaches it from `parent`, moves any folder head to
    /// `extra_heads`, and tracks it as a non-folder parent.
    pub(in super::super) fn demote_non_empty(
        &mut self,
        id: u32,
        parent: u32,
        direct_files: u32,
        parent_is_folder: bool,
        slots: usize,
    ) {
        self.detach_folder(id, parent, slots);
        let first = self
            .row(id)
            .ok()
            .map_or(NO_LINK, |row| self.nodes.remove(row).first_child);
        if first != NO_LINK {
            let at = ensure_head(&mut self.extra_heads, id);
            self.extra_heads[at].1 = first;
        }
        add_non_folder_parent(&mut self.non_folder_parents, id, direct_files);
        self.attach_file(id, parent, parent_is_folder, slots);
    }

    pub(in super::super) fn remove_non_folder_parent(&mut self, id: u32) {
        if !self.non_folder_parents.is_empty()
            && let Ok(at) = self
                .non_folder_parents
                .binary_search_by_key(&id, |&(slot, _)| slot)
        {
            self.non_folder_parents.remove(at);
        }
    }

    pub(in super::super) fn is_non_folder_parent(&self, id: u32) -> bool {
        !self.non_folder_parents.is_empty()
            && self
                .non_folder_parents
                .binary_search_by_key(&id, |&(slot, _)| slot)
                .is_ok()
    }

    pub(in super::super) fn has_non_folder_parents(&self) -> bool {
        !self.non_folder_parents.is_empty()
    }

    pub(in super::super) fn non_folder_parent_ids(&self) -> impl Iterator<Item = u32> + '_ {
        self.non_folder_parents.iter().map(|&(id, _)| id)
    }

    pub(super) fn dec_non_folder_parent(&mut self, parent: u32) {
        if let Ok(at) = self
            .non_folder_parents
            .binary_search_by_key(&parent, |&(slot, _)| slot)
        {
            self.non_folder_parents[at].1 = self.non_folder_parents[at].1.saturating_sub(1);
            if self.non_folder_parents[at].1 == 0 && self.first_child(parent).is_none() {
                self.non_folder_parents.remove(at);
            }
        }
    }

    pub(super) fn prune_empty_non_folder_parent(&mut self, parent: u32) {
        if !self.non_folder_parents.is_empty()
            && self.first_child(parent).is_none()
            && let Ok(at) = self
                .non_folder_parents
                .binary_search_by_key(&parent, |&(slot, _)| slot)
            && self.non_folder_parents[at].1 == 0
        {
            self.non_folder_parents.remove(at);
        }
    }
}

pub(super) fn ensure_head(heads: &mut Vec<(u32, u32)>, parent: u32) -> usize {
    if heads.last().is_none_or(|&(last, _)| last < parent) {
        grow_column(heads);
        heads.push((parent, NO_LINK));
        return heads.len() - 1;
    }
    match heads.binary_search_by_key(&parent, |&(slot, _)| slot) {
        Ok(at) => at,
        Err(at) => {
            grow_column(heads);
            heads.insert(at, (parent, NO_LINK));
            at
        }
    }
}

pub(super) fn add_non_folder_parent(list: &mut Vec<(u32, u32)>, parent: u32, delta: u32) {
    if let Some((last, count)) = list.last_mut() {
        if *last == parent {
            *count = count.saturating_add(delta);
            return;
        }
        if *last < parent {
            grow_column(list);
            list.push((parent, delta));
            return;
        }
    } else {
        grow_column(list);
        list.push((parent, delta));
        return;
    }
    match list.binary_search_by_key(&parent, |&(slot, _)| slot) {
        Ok(at) => list[at].1 = list[at].1.saturating_add(delta),
        Err(at) => {
            grow_column(list);
            list.insert(at, (parent, delta));
        }
    }
}
