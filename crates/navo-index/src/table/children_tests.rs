use super::super::compact::Remap;
use super::super::tests::tree;
use super::super::{Flags, NO_PARENT, NameTable};
use super::{Children, NO_LINK};
use crate::heap_probe::Probe;

/// Remap, new parents, and new flags from a compacted copy, before the original is corrupted.
fn compacted(t: &NameTable) -> (Remap, Vec<u32>, Vec<u8>) {
    let mut copy = t.clone();
    let map = copy.compact();
    (map, copy.parents, copy.flags)
}

fn remapped(t: &NameTable, map: &Remap, parents: &[u32], flags: &[u8]) -> Option<Children> {
    t.children
        .remapped(map, parents, |id| Flags::is_live_folder(flags[id as usize]))
}

#[test]
fn a_million_files_under_one_folder_hold_only_folder_nodes() {
    let mut t = NameTable::new();
    let root = t.push(NO_PARENT, "C:", Flags::FOLDER).unwrap();
    let folder = t.push(root, "files", Flags::FOLDER).unwrap();
    for number in 0..1_000_000 {
        t.push(folder, &format!("entry-{number:07}.txt"), Flags::NONE)
            .unwrap();
    }
    t.shrink_to_fit();
    let held = t.children.memory_bytes();
    assert!(
        held <= 64,
        "{held} B for {} slots (two folders only)",
        t.slots()
    );
}

#[test]
fn of_a_file_with_no_children_is_empty_and_has_no_row() {
    let (t, [.., notes, _]) = tree();
    assert_eq!(t.children.of(notes).count(), 0);
    assert!(t.children.nodes.iter().all(|node| node.id != notes));
}

#[test]
fn a_child_attached_to_an_id_pushed_as_a_file_is_listed_and_tracked() {
    let (mut t, [.., notes, _]) = tree();
    let child = t.push(notes, "inner.txt", Flags::NONE).unwrap();
    assert_eq!(t.child_names(notes), ["inner.txt"]);
    assert!(t.children.is_non_folder_parent(notes));
    let sub = t.push(notes, "sub", Flags::FOLDER).unwrap();
    assert_eq!(t.children.of(notes).collect::<Vec<_>>(), [sub]);
    assert!(t.children.extra_heads.iter().any(|&(id, _)| id == notes));
    assert!(t.children.extra_heads.is_sorted_by_key(|&(id, _)| id));
    assert_eq!(t.remove(notes), 3);
    assert_eq!(t.name(child), None);
    assert_eq!(t.name(sub), None);
}

#[test]
fn rebuild_scratch_stays_within_one_bit_per_slot() {
    let mut t = NameTable::new();
    let root = t.push(NO_PARENT, "C:", Flags::FOLDER).unwrap();
    let mut folder = root;
    for number in 1..1_000_000u32 {
        let flags = if number % 10 == 0 {
            Flags::FOLDER
        } else {
            Flags::NONE
        };
        let parent = if flags.contains(Flags::FOLDER) {
            root
        } else {
            folder
        };
        let id = t
            .push(parent, &format!("entry-{number:07}"), flags)
            .unwrap();
        if flags.contains(Flags::FOLDER) {
            folder = id;
        }
    }
    let flags = &t.flags;
    let probe = Probe::start();
    let rebuilt = Children::rebuild(
        &t.parents,
        |id| flags[id as usize] & Flags::DELETED == 0,
        |id| flags[id as usize] & Flags::FOLDER.stored() != 0,
    );
    let scratch = probe.read().peak - rebuilt.memory_bytes();
    let slots = t.slots() as usize;
    assert!(
        scratch <= slots / 8 + 4_096,
        "{scratch} B for {slots} slots"
    );
    assert_eq!(rebuilt.nodes.len(), slots / 10);
}

#[test]
fn an_out_of_range_next_link_returns_none() {
    let (mut t, [.., docs]) = tree();
    let (map, parents, flags) = compacted(&t);
    let oob = t.slots() + 5;
    t.children.set_next(docs, oob);
    assert!(remapped(&t, &map, &parents, &flags).is_none());
}

#[test]
fn a_self_looping_list_returns_none() {
    let (mut t, [.., docs]) = tree();
    let (map, parents, flags) = compacted(&t);
    t.children.set_next(docs, docs);
    assert!(remapped(&t, &map, &parents, &flags).is_none());
}

#[test]
fn a_two_entry_cycle_returns_none() {
    let (mut t, [_, _, ann, _, docs]) = tree();
    let extra = t.push(ann, "extra", Flags::FOLDER).unwrap();
    let (map, parents, flags) = compacted(&t);
    assert_eq!(t.children.of(ann).collect::<Vec<_>>(), [extra, docs]);
    t.children.set_next(docs, extra);
    assert!(remapped(&t, &map, &parents, &flags).is_none());
}

#[test]
fn a_removed_child_in_a_live_list_is_skipped_and_the_others_keep_their_order() {
    let (mut t, [_, _, ann, _, docs]) = tree();
    let first = t.push(ann, "first", Flags::FOLDER).unwrap();
    let second = t.push(ann, "second", Flags::FOLDER).unwrap();
    t.rename(docs, ann, "docs-renamed").unwrap();
    assert_eq!(
        t.children.of(ann).collect::<Vec<_>>(),
        [docs, second, first]
    );
    t.mark_deleted(second);
    let (map, parents, flags) = compacted(&t);
    let fresh = remapped(&t, &map, &parents, &flags).unwrap();
    let (docs, first) = (map.get(docs).unwrap(), map.get(first).unwrap());
    assert_eq!(
        fresh.of(map.get(ann).unwrap()).collect::<Vec<_>>(),
        [docs, first]
    );
}

#[test]
fn a_waiting_child_stays_unlinked_and_the_count_still_matches() {
    let (mut t, [root, users, ..]) = tree();
    let waiting = t.push(t.slots() + 10, "orphan", Flags::FOLDER).unwrap();
    assert_eq!(t.children.waiting, [waiting]);
    let (map, parents, flags) = compacted(&t);
    let fresh = remapped(&t, &map, &parents, &flags).unwrap();
    let orphan = map.get(waiting).unwrap();
    assert_eq!(parents[orphan as usize], super::NO_PARENT);
    assert!((0..parents.len() as u32).all(|p| fresh.of(p).all(|c| c != orphan)));
    let orphan_row = fresh.row(orphan).unwrap();
    assert_eq!(fresh.nodes[orphan_row].previous, NO_LINK);
    assert_eq!(
        fresh.of(map.get(root).unwrap()).collect::<Vec<_>>(),
        [map.get(users).unwrap()]
    );
}
