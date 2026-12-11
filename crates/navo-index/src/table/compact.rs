use std::num::NonZeroU32;

use super::{Flags, NAME_END, NO_PARENT, NameTable};

/// Old table id to new id. Stores `new + 1`, so a removed slot needs no reserved id.
pub struct Remap(Vec<Option<NonZeroU32>>);

impl Remap {
    /// New id for `old`; `None` when that id was removed or lies beyond the old table.
    pub fn get(&self, old: u32) -> Option<u32> {
        self.0
            .get(old as usize)
            .copied()
            .flatten()
            .map(|new| new.get() - 1)
    }
}

/// Copies the kept slots of `column` into an exact `Vec`, mapping each value.
fn kept<T: Copy, U>(column: &[T], map: &Remap, live: usize, value: impl Fn(T) -> U) -> Vec<U> {
    let mut kept = Vec::with_capacity(live);
    kept.extend(
        (0u32..)
            .zip(column)
            .filter(|&(id, _)| map.get(id).is_some())
            .map(|(_, &item)| value(item)),
    );
    kept
}

impl NameTable {
    /// Whether dead slots pass a third of all slots, and the table has `min_slots`.
    pub fn is_sparse(&self, min_slots: u32) -> bool {
        self.slots() >= min_slots && self.slots() as usize > self.len() + self.len() / 2
    }

    /// Drops removed slots column by column, so only one old column is copied at a time.
    pub fn compact(&mut self) -> Remap {
        let slots = self.slots();
        let mut map = Remap(vec![None; slots as usize]);
        let mut next = 0u32;
        for id in 0..slots {
            if self.is_live(id) {
                map.0[id as usize] = next.checked_add(1).and_then(NonZeroU32::new);
                next += 1;
            }
        }
        let live = next as usize;
        (self.names, self.offsets) = self.kept_names(&map, live);
        self.live_names = Some(self.names.len() as u64);
        self.flags = kept(&self.flags, &map, live, |flags| flags);
        self.bytes.compact(&map, live);
        self.parents = kept(&self.parents, &map, live, |parent| {
            map.get(parent).unwrap_or(NO_PARENT)
        });
        self.counts.retain_mut(|(slot, _)| match map.get(*slot) {
            Some(new) => {
                *slot = new;
                true
            }
            None => false,
        });
        self.live = live;
        let flags = &self.flags;
        match self.children.remapped(&map, &self.parents, |id| {
            Flags::is_live_folder(flags[id as usize])
        }) {
            Some(children) => self.children = children,
            None => {
                tracing::error!("child lists disagree with parents during compaction; rebuilt");
                self.relink();
            }
        }
        self.shrink_to_fit();
        map
    }

    fn kept_names(&self, map: &Remap, live: usize) -> (String, Vec<u32>) {
        let ids = || (0..self.slots()).filter(|&id| map.get(id).is_some());
        let bytes = ids().map(|id| self.name_unchecked(id).len() + 1).sum();
        let (mut names, mut offsets) = (String::with_capacity(bytes), Vec::with_capacity(live));
        for id in ids() {
            offsets.push(names.len() as u32);
            names.push_str(self.name_unchecked(id));
            names.push(NAME_END);
        }
        (names, offsets)
    }
}

#[cfg(test)]
#[path = "compact_oracle_tests.rs"]
mod oracle_tests;

#[cfg(test)]
mod tests {
    use super::{NO_PARENT, NameTable};
    use crate::table::Flags;
    use crate::table::tests::{tree, win};

    #[test]
    fn is_sparse_once_dead_slots_pass_a_third_of_all_slots() {
        const MIN_SLOTS: u32 = 100_000;
        assert!(table_with(150_001, 100_000).is_sparse(MIN_SLOTS));
        assert!(!table_with(150_000, 100_000).is_sparse(MIN_SLOTS));
        assert!(!table_with(9, 5).is_sparse(MIN_SLOTS));
    }

    fn table_with(slots: u32, live: u32) -> NameTable {
        let mut table = NameTable::new();
        let root = table.push(NO_PARENT, "C:", Flags::FOLDER).unwrap();
        for _ in 1..slots {
            table.push(root, "f", Flags::NONE).unwrap();
        }
        for id in live..slots {
            table.remove(id);
        }
        assert_eq!((table.slots(), table.len()), (slots, live as usize));
        table
    }

    #[test]
    fn remap_get_is_none_for_removed_and_out_of_range_ids() {
        let (mut t, [root, users, ann, notes, _]) = tree();
        t.remove(ann);
        let map = t.compact();
        assert_eq!(map.get(root), Some(0));
        assert_eq!(map.get(users), Some(1));
        assert_eq!(map.get(ann), None);
        assert_eq!(map.get(notes), None);
        assert_eq!(map.get(u32::MAX), None);
        assert_eq!(map.get(t.slots()), None);
        assert_eq!(size_of::<Option<std::num::NonZeroU32>>(), 4);
    }

    #[test]
    fn compact_drops_removed_rewrites_ids_and_keeps_paths() {
        let (mut t, [root, users, ann, notes, docs]) = tree();
        let extra = t.push(users, "bob", Flags::FOLDER).unwrap();
        t.rename(extra, users, "carol").unwrap();
        t.remove(ann);
        let map = t.compact();
        assert_eq!(map.get(root), Some(0));
        assert_eq!(map.get(users), Some(1));
        assert_eq!(map.get(ann), None);
        assert_eq!(map.get(notes), None);
        assert_eq!(map.get(docs), None);
        let carol = map.get(extra).unwrap();
        assert_eq!(win(&t, carol).as_deref(), Some("C:\\Users\\carol"));
        assert_eq!((t.len(), t.slots()), (3, 3));
        assert!(!t.names.contains("bob"));
    }

    #[test]
    fn restored_table_defers_live_name_count_until_reclaiming_stale_names() {
        let mut table = NameTable::new();
        let root = table.push(NO_PARENT, "C:", Flags::FOLDER).unwrap();
        let old = "x".repeat(1024 * 1024 - 1);
        let file = table.push(root, &old, Flags::NONE).unwrap();
        let gone = table.push(root, "gone", Flags::NONE).unwrap();
        table.rename(file, root, "renamed").unwrap();

        let (names, offsets, parents, flags) = table.raw_parts();
        let (bytes, _) = table.stored_totals();
        let bytes: Vec<u64> = bytes.collect();
        let mut loaded = NameTable::from_raw_parts(
            names.to_owned(),
            (offsets.to_vec(), parents.to_vec(), flags.to_vec()),
            (bytes, table.sparse_counts()),
        )
        .unwrap();
        assert_eq!(loaded.live_names, None);

        loaded.rename(file, root, "café").unwrap();
        let added = loaded.push(root, "live", Flags::NONE).unwrap();
        assert_eq!(loaded.remove(gone), 1);
        assert_eq!(loaded.live_names, None);

        loaded.reclaim_names();
        let expected = "C:\0café\0live\0";
        assert_eq!(loaded.raw_parts().0, expected);
        assert_eq!(loaded.live_names, Some(expected.len() as u64));
        assert_eq!(loaded.name(file), Some("café"));
        assert_eq!(loaded.name(added), Some("live"));
        assert_eq!(loaded.name(gone), None);
    }

    #[test]
    fn removal_finds_the_subtree_after_compaction_and_after_loading_raw_parts() {
        let (mut t, [_, users, _, notes, _]) = tree();
        t.remove(notes);
        let map = t.compact();
        let (names, offsets, parents, flags) = t.raw_parts();
        let (bytes, _) = t.stored_totals();
        let bytes: Vec<u64> = bytes.collect();
        let mut loaded = NameTable::from_raw_parts(
            names.to_owned(),
            (offsets.to_vec(), parents.to_vec(), flags.to_vec()),
            (bytes, t.sparse_counts()),
        )
        .unwrap();
        let users = map.get(users).unwrap();
        assert_eq!(t.remove(users), 3);
        assert_eq!(loaded.remove(users), 3);
        assert_eq!((t.len(), loaded.len()), (1, 1));
    }
}
