//! Bulk rebuild and compaction remap for folder-only [`Children`].

use super::super::NO_PARENT;
use super::super::compact::Remap;
use super::{Children, FolderNode, NO_LINK, add_non_folder_parent, ensure_head};

impl Children {
    /// Links every live folder under its parent; scratch is one bit per slot.
    pub(in super::super) fn rebuild(
        parents: &[u32],
        is_live: impl Fn(u32) -> bool,
        is_folder: impl Fn(u32) -> bool,
    ) -> Self {
        let slots = parents.len();
        let mut is_dir = vec![0u64; slots.div_ceil(64)];
        let mut extra_heads = Vec::new();
        let mut non_folder_parents = Vec::new();
        for (id, &parent) in (0u32..).zip(parents).filter(|&(id, _)| is_live(id)) {
            if is_folder(id) {
                is_dir[id as usize / 64] |= 1 << (id % 64);
                record_folder_parent(
                    parent,
                    slots,
                    &is_folder,
                    &mut extra_heads,
                    &mut non_folder_parents,
                );
            } else if (parent as usize) < slots && !is_folder(parent) {
                add_non_folder_parent(&mut non_folder_parents, parent, 1);
            }
        }
        let rows = is_dir.iter().map(|word| word.count_ones() as usize).sum();
        let mut nodes = Vec::with_capacity(rows);
        let marked = |id: u32| is_dir[id as usize / 64] & (1 << (id % 64)) != 0;
        nodes.extend(
            (0u32..)
                .take(slots)
                .filter(|&id| marked(id))
                .map(FolderNode::new),
        );
        drop(is_dir);
        let mut children = Self {
            nodes,
            extra_heads,
            waiting: Vec::new(),
            non_folder_parents,
        };
        for child_row in 0..children.nodes.len() {
            let id = children.nodes[child_row].id;
            let parent = parents[id as usize];
            if (parent as usize) < slots {
                children.link_into_parent(child_row, id, parent);
            }
        }
        children
    }

    /// Renumbers through a `NameTable::compact` map, keeping each parent's folder child order.
    /// Returns `None` when the lists disagree with `parents`, so the caller rebuilds instead.
    pub(in super::super) fn remapped(
        &self,
        map: &Remap,
        parents: &[u32],
        is_folder: impl Fn(u32) -> bool,
    ) -> Option<Self> {
        let mut fresh = Self {
            nodes: Vec::with_capacity(self.nodes.len()),
            extra_heads: Vec::with_capacity(self.extra_heads.len()),
            waiting: Vec::new(),
            non_folder_parents: Vec::new(),
        };
        for node in &self.nodes {
            if let Some(new_id) = map.get(node.id) {
                fresh.nodes.push(FolderNode::new(new_id));
            }
        }
        for &(old_id, _) in &self.extra_heads {
            if let Some(new_id) = map.get(old_id) {
                fresh.extra_heads.push((new_id, NO_LINK));
            }
        }
        let (mut budget, mut linked) = (self.nodes.len(), 0usize);
        for node in &self.nodes {
            let Some(new_parent) = map.get(node.id) else {
                continue;
            };
            let list = self.mapped_list(node.first_child, map, &mut budget);
            linked += fresh.append_list(new_parent, true, list, parents, &is_folder)?;
        }
        for &(old_parent, first) in &self.extra_heads {
            let Some(new_parent) = map.get(old_parent) else {
                continue;
            };
            let list = self.mapped_list(first, map, &mut budget);
            linked += fresh.append_list(new_parent, false, list, parents, &is_folder)?;
        }
        let expected = (0u32..)
            .zip(parents)
            .filter(|&(id, &parent)| parent != NO_PARENT && is_folder(id))
            .count();
        if linked != expected {
            return None;
        }
        if !self.non_folder_parents.is_empty() {
            fresh.rebuild_non_folder_parents(parents, &is_folder);
        }
        Some(fresh)
    }

    fn mapped_list<'a>(
        &'a self,
        first: u32,
        map: &'a Remap,
        budget: &'a mut usize,
    ) -> impl Iterator<Item = Option<Option<u32>>> + 'a {
        self.bounded_list(first, budget)
            .map(|item| item.map(|old_child| map.get(old_child)))
    }

    fn rebuild_non_folder_parents(&mut self, parents: &[u32], is_folder: impl Fn(u32) -> bool) {
        for (id, &parent) in (0u32..).zip(parents) {
            if parent != NO_PARENT && !is_folder(parent) {
                let delta = u32::from(!is_folder(id));
                add_non_folder_parent(&mut self.non_folder_parents, parent, delta);
            }
        }
    }

    /// Yields slot ids starting at `first`; yields `None` on corrupt link or cycle.
    fn bounded_list<'a>(
        &'a self,
        first: u32,
        budget: &'a mut usize,
    ) -> impl Iterator<Item = Option<u32>> + 'a {
        let mut child = first;
        std::iter::from_fn(move || {
            if child == NO_LINK {
                return None;
            }
            let at = std::mem::replace(&mut child, NO_LINK);
            if *budget == 0 {
                return Some(None);
            }
            let Ok(row) = self.row(at) else {
                return Some(None);
            };
            *budget -= 1;
            child = self.nodes[row].next;
            Some(Some(at))
        })
    }

    /// Appends renumbered folder children in order under `parent_id`.
    fn append_list(
        &mut self,
        parent_id: u32,
        in_nodes: bool,
        children: impl Iterator<Item = Option<Option<u32>>>,
        parents: &[u32],
        is_folder: impl Fn(u32) -> bool,
    ) -> Option<usize> {
        let (mut tail_row, mut tail_id, mut linked) = (NO_LINK, NO_LINK, 0usize);
        for child in children {
            let Some(child_id) = child? else {
                continue;
            };
            if parents.get(child_id as usize) != Some(&parent_id) || !is_folder(child_id) {
                return None;
            }
            let child_row = self.row(child_id).ok()?;
            if tail_row == NO_LINK {
                self.set_first_child(parent_id, in_nodes, child_id)?;
            } else {
                self.nodes[tail_row as usize].next = child_id;
            }
            self.nodes[child_row].previous = tail_id;
            (tail_row, tail_id, linked) = (child_row as u32, child_id, linked + 1);
        }
        Some(linked)
    }

    fn set_first_child(&mut self, parent_id: u32, in_nodes: bool, child_id: u32) -> Option<()> {
        if in_nodes {
            let row = self.row(parent_id).ok()?;
            self.nodes[row].first_child = child_id;
        } else {
            let row = self.extra_row(parent_id).ok()?;
            self.extra_heads[row].1 = child_id;
        }
        Some(())
    }
}

fn record_folder_parent(
    parent: u32,
    slots: usize,
    is_folder: &impl Fn(u32) -> bool,
    extra_heads: &mut Vec<(u32, u32)>,
    non_folder_parents: &mut Vec<(u32, u32)>,
) {
    if (parent as usize) < slots && !is_folder(parent) {
        ensure_head(extra_heads, parent);
        add_non_folder_parent(non_folder_parents, parent, 0);
    }
}
