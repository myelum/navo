use std::collections::TryReserveError;

use super::NO_PARENT;
use super::growth::{grow_column, trim_column};

#[path = "children_non_folder.rs"]
mod non_folder;
#[path = "children_rebuild.rs"]
mod rebuild;

use non_folder::{add_non_folder_parent, ensure_head};

const NO_LINK: u32 = u32::MAX;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct FolderNode {
    id: u32,
    first_child: u32,
    next: u32,
    previous: u32,
}

impl FolderNode {
    fn new(id: u32) -> Self {
        Self {
            id,
            first_child: NO_LINK,
            next: NO_LINK,
            previous: NO_LINK,
        }
    }
}

/// Parameters describing a newly pushed entry for [`Children::add`].
pub(super) struct AddedEntry {
    pub id: u32,
    pub parent: u32,
    pub is_folder: bool,
    pub parent_is_folder: bool,
    pub slots: usize,
}

/// Parameters describing a moved entry for [`Children::reparent`].
pub(super) struct MovedEntry {
    pub child: u32,
    pub from: u32,
    pub to: u32,
    pub is_folder: bool,
    pub from_is_folder: bool,
    pub to_is_folder: bool,
    pub slots: usize,
}

/// Folder-only child links: one 16-byte node per folder sorted by slot id; `first_child`, `next`
/// and `previous` hold table slot ids (or `NO_LINK`). Files allocate zero child-link storage.
#[derive(Debug, Clone, Default)]
pub(super) struct Children {
    /// Sorted by `FolderNode::id`; one row per folder slot.
    nodes: Vec<FolderNode>,
    /// Folder heads for non-folder parents that received a folder child, sorted by parent id.
    /// Empty on valid trees.
    extra_heads: Vec<(u32, u32)>,
    /// Live entries (folders or files) whose parent slot did not exist yet when pushed or moved.
    waiting: Vec<u32>,
    /// Live non-folder slots that own live children, as `(parent_id, direct_file_children)`,
    /// sorted by `parent_id`. Empty on valid trees.
    non_folder_parents: Vec<(u32, u32)>,
}

impl Children {
    #[cfg(test)]
    pub(super) fn column_bytes(&self) -> [(&'static str, usize); 4] {
        [
            (
                "children.nodes",
                self.nodes.capacity() * size_of::<FolderNode>(),
            ),
            (
                "children.extra_heads",
                self.extra_heads.capacity() * size_of::<(u32, u32)>(),
            ),
            (
                "children.waiting",
                self.waiting.capacity() * size_of::<u32>(),
            ),
            (
                "children.non_folder_parents",
                self.non_folder_parents.capacity() * size_of::<(u32, u32)>(),
            ),
        ]
    }

    pub(super) fn with_capacity(_entries: usize) -> Self {
        Self::default()
    }

    pub(super) fn try_reserve_total(&mut self, folders: usize) -> Result<(), TryReserveError> {
        self.nodes
            .try_reserve_exact(folders.saturating_sub(self.nodes.len()))
    }

    pub(super) fn trim_slack(&mut self, slack: usize) {
        trim_column(&mut self.nodes, slack);
        trim_column(&mut self.extra_heads, slack);
        trim_column(&mut self.waiting, slack);
        trim_column(&mut self.non_folder_parents, slack);
    }

    pub(super) fn memory_bytes(&self) -> usize {
        self.nodes.capacity() * size_of::<FolderNode>()
            + self.extra_heads.capacity() * size_of::<(u32, u32)>()
            + self.waiting.capacity() * size_of::<u32>()
            + self.non_folder_parents.capacity() * size_of::<(u32, u32)>()
    }

    pub(super) fn shrink_to_fit(&mut self) {
        self.nodes.shrink_to_fit();
        self.extra_heads.shrink_to_fit();
        self.waiting.shrink_to_fit();
        self.non_folder_parents.shrink_to_fit();
    }

    /// Registers newly pushed slot `entry.id` and resolves any waiting children whose parent it is.
    pub(super) fn add(
        &mut self,
        entry: AddedEntry,
        parents: &[u32],
        is_folder: impl Fn(u32) -> bool,
    ) -> Vec<u32> {
        if entry.is_folder {
            let child_row = self.ensure_node(entry.id);
            self.attach_folder_or_wait(
                child_row,
                entry.id,
                entry.parent,
                entry.parent_is_folder,
                entry.slots,
            );
        } else {
            self.attach_file(entry.id, entry.parent, entry.parent_is_folder, entry.slots);
        }
        if !self
            .waiting
            .iter()
            .any(|&child| parents[child as usize] == entry.id)
        {
            return Vec::new();
        }
        let ready: Vec<u32> = self
            .waiting
            .extract_if(.., |&mut child| parents[child as usize] == entry.id)
            .collect();
        for &child in &ready {
            if is_folder(child) {
                let row = self.ensure_node(child);
                self.attach_folder(row, child, entry.id, entry.is_folder);
            } else if !entry.is_folder {
                add_non_folder_parent(&mut self.non_folder_parents, entry.id, 1);
            }
        }
        ready
    }

    pub(super) fn reparent(&mut self, moved: MovedEntry) {
        if moved.is_folder {
            self.detach_folder(moved.child, moved.from, moved.slots);
            let child_row = self.ensure_node(moved.child);
            self.attach_folder_or_wait(
                child_row,
                moved.child,
                moved.to,
                moved.to_is_folder,
                moved.slots,
            );
            return;
        }
        self.detach_file(moved.child, moved.from, moved.from_is_folder, moved.slots);
        self.attach_file(moved.child, moved.to, moved.to_is_folder, moved.slots);
    }

    pub(super) fn detach_removed(
        &mut self,
        child: u32,
        parent: u32,
        is_folder: bool,
        parent_is_folder: bool,
        slots: usize,
    ) {
        if is_folder {
            self.detach_folder(child, parent, slots);
        } else {
            self.detach_file(child, parent, parent_is_folder, slots);
        }
    }

    pub(super) fn of(&self, parent: u32) -> impl Iterator<Item = u32> + '_ {
        let first = self.first_child(parent);
        std::iter::successors(first, move |&child| self.next_sibling(child))
    }

    pub(super) fn first_child(&self, parent: u32) -> Option<u32> {
        let first = match self.row(parent) {
            Ok(row) => self.nodes[row].first_child,
            Err(_) if !self.extra_heads.is_empty() => {
                let row = self.extra_row(parent).ok()?;
                self.extra_heads[row].1
            }
            Err(_) => return None,
        };
        (first != NO_LINK).then_some(first)
    }

    pub(super) fn next_sibling(&self, child: u32) -> Option<u32> {
        let row = self.row(child).ok()?;
        let next = self.nodes[row].next;
        (next != NO_LINK).then_some(next)
    }

    /// Returns `None` at list end, `Some(Ok(id))` for a valid next link, or `Some(Err(()))` when
    /// `child`'s next link does not name a folder node.
    pub(super) fn checked_next_sibling(&self, child: u32) -> Option<Result<u32, ()>> {
        let row = self.row(child).ok()?;
        let next = self.nodes[row].next;
        if next == NO_LINK {
            return None;
        }
        Some(self.row(next).map(|_| next).map_err(|_| ()))
    }

    fn row(&self, id: u32) -> Result<usize, usize> {
        self.nodes.binary_search_by_key(&id, |node| node.id)
    }

    fn extra_row(&self, id: u32) -> Result<usize, usize> {
        self.extra_heads
            .binary_search_by_key(&id, |&(slot, _)| slot)
    }

    fn ensure_node(&mut self, id: u32) -> usize {
        if self.nodes.last().is_none_or(|last| last.id < id) {
            grow_column(&mut self.nodes);
            self.nodes.push(FolderNode::new(id));
            return self.nodes.len() - 1;
        }
        match self.row(id) {
            Ok(row) => row,
            Err(at) => {
                grow_column(&mut self.nodes);
                self.nodes.insert(at, FolderNode::new(id));
                at
            }
        }
    }

    fn attach_file(&mut self, child: u32, parent: u32, parent_is_folder: bool, slots: usize) {
        if parent as usize >= slots {
            if parent != NO_PARENT {
                self.waiting.push(child);
            }
        } else if !parent_is_folder {
            add_non_folder_parent(&mut self.non_folder_parents, parent, 1);
        }
    }

    fn detach_file(&mut self, child: u32, parent: u32, parent_is_folder: bool, slots: usize) {
        if parent as usize >= slots {
            self.waiting.retain(|&w| w != child);
        } else if !parent_is_folder {
            self.dec_non_folder_parent(parent);
        }
    }

    fn attach_folder_or_wait(
        &mut self,
        child_row: usize,
        child_id: u32,
        parent: u32,
        parent_is_folder: bool,
        slots: usize,
    ) {
        if parent as usize >= slots {
            if parent != NO_PARENT {
                self.waiting.push(child_id);
            }
            return;
        }
        self.attach_folder(child_row, child_id, parent, parent_is_folder);
    }

    fn attach_folder(
        &mut self,
        child_row: usize,
        child_id: u32,
        parent_id: u32,
        parent_is_folder: bool,
    ) {
        if !parent_is_folder {
            add_non_folder_parent(&mut self.non_folder_parents, parent_id, 0);
        }
        self.link_into_parent(child_row, child_id, parent_id);
    }

    fn link_into_parent(&mut self, child_row: usize, child_id: u32, parent_id: u32) {
        let head = match self.row(parent_id) {
            Ok(parent_row) => std::mem::replace(&mut self.nodes[parent_row].first_child, child_id),
            Err(_) => {
                let extra = ensure_head(&mut self.extra_heads, parent_id);
                std::mem::replace(&mut self.extra_heads[extra].1, child_id)
            }
        };
        self.nodes[child_row].next = head;
        self.nodes[child_row].previous = NO_LINK;
        if head != NO_LINK
            && let Ok(head_row) = self.row(head)
        {
            self.nodes[head_row].previous = child_id;
        }
    }

    pub(super) fn detach_folder(&mut self, child_id: u32, parent_id: u32, slots: usize) {
        if parent_id as usize >= slots {
            self.waiting.retain(|&w| w != child_id);
            return;
        }
        let Ok(child_row) = self.row(child_id) else {
            return;
        };
        let (prev, next) = (self.nodes[child_row].previous, self.nodes[child_row].next);
        if prev != NO_LINK {
            if let Ok(prev_row) = self.row(prev) {
                self.nodes[prev_row].next = next;
            }
        } else if let Ok(parent_row) = self.row(parent_id) {
            if self.nodes[parent_row].first_child == child_id {
                self.nodes[parent_row].first_child = next;
            }
        } else if let Ok(extra_row) = self.extra_row(parent_id)
            && self.extra_heads[extra_row].1 == child_id
        {
            self.extra_heads[extra_row].1 = next;
        }
        if next != NO_LINK
            && let Ok(next_row) = self.row(next)
        {
            self.nodes[next_row].previous = prev;
        }
        self.nodes[child_row].next = NO_LINK;
        self.nodes[child_row].previous = NO_LINK;
        self.prune_empty_non_folder_parent(parent_id);
    }
}

#[cfg(test)]
impl Children {
    pub(super) fn capacity(&self) -> usize {
        self.nodes.capacity()
    }

    pub(super) fn spares(&self) -> [(usize, usize); 4] {
        [
            (self.nodes.capacity(), self.nodes.len()),
            (self.extra_heads.capacity(), self.extra_heads.len()),
            (self.waiting.capacity(), self.waiting.len()),
            (
                self.non_folder_parents.capacity(),
                self.non_folder_parents.len(),
            ),
        ]
    }

    pub(super) fn set_next(&mut self, id: u32, next_id: u32) {
        if let Ok(row) = self.row(id) {
            self.nodes[row].next = next_id;
        }
    }
}

#[cfg(test)]
impl super::NameTable {
    pub(crate) fn child_names(&self, parent: u32) -> Vec<&str> {
        let mut names: Vec<&str> = self
            .children
            .of(parent)
            .filter_map(|child| self.name(child))
            .collect();
        if !self.has_children(parent) {
            return names;
        }
        let files = (0..self.slots())
            .rev()
            .filter(|&id| {
                self.is_live(id)
                    && !super::Flags::is_live_folder(self.flags[id as usize])
                    && self.parents[id as usize] == parent
            })
            .map(|id| self.name_unchecked(id));
        names.extend(files);
        names
    }
}

#[cfg(test)]
#[path = "children_flag_tests.rs"]
mod flag_tests;

#[cfg(test)]
#[path = "children_tests.rs"]
mod tests;
