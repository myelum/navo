use std::sync::Arc;

use navo_core::{ProviderPath, Selection, TabId};
use navo_fs::view::Rows;
use navo_fs::{Attributes, EntryKind, FsEntry};

use super::TotalsCache;

fn entry(name: &str, kind: EntryKind, size: u64) -> FsEntry {
    FsEntry {
        name: ProviderPath::from_text(name),
        kind,
        size,
        modified_ms: None,
        attributes: Attributes::default(),
    }
}

fn rows() -> Rows {
    Rows::from(vec![
        entry("d", EntryKind::Folder, 0),
        entry("a", EntryKind::File, 10),
        entry("b", EntryKind::File, 20),
    ])
}

#[test]
fn same_rows_compute_totals_once() {
    let mut cache = TotalsCache::default();
    let rows = rows();
    let marked = Arc::new(Selection::new(3));
    let first = cache.status_of(TabId::new(1), &rows, &marked);
    let second = cache.status_of(TabId::new(1), &rows, &marked);
    assert_eq!(cache.computed, 1);
    assert_eq!(cache.marked_computed, 1);
    assert_eq!((first.folders, first.files, first.bytes), (1, 2, 30));
    assert_eq!((second.folders, second.files, second.bytes), (1, 2, 30));
}

#[test]
fn new_rows_recompute() {
    let mut cache = TotalsCache::default();
    let marked = Arc::new(Selection::new(3));
    let first = rows();
    cache.status_of(TabId::new(1), &first, &marked);
    drop(first);
    let other = rows();
    let status = cache.status_of(TabId::new(1), &other, &marked);
    assert_eq!(cache.computed, 2);
    assert_eq!(status.bytes, 30);
}

#[test]
fn marked_totals_follow_selection() {
    let mut cache = TotalsCache::default();
    let rows = rows();
    let mut marked = Arc::new(Selection::new(3));
    Arc::make_mut(&mut marked).mark_rows([1, 2]);
    let status = cache.status_of(TabId::new(1), &rows, &marked);
    assert_eq!((status.marked, status.marked_bytes), (2, 30));
    let same = cache.status_of(TabId::new(1), &rows, &marked);
    assert_eq!((same.marked, same.marked_bytes), (2, 30));
    assert_eq!(cache.marked_computed, 1);
    Arc::make_mut(&mut marked).toggle(2);
    let status = cache.status_of(TabId::new(1), &rows, &marked);
    assert_eq!((status.marked, status.marked_bytes), (1, 10));
    assert_eq!(cache.computed, 1);
    assert_eq!(cache.marked_computed, 2);
}

#[test]
fn views_of_one_source_compute_totals_once_each_and_a_dropped_source_misses() {
    let mut cache = TotalsCache::default();
    let marked = Arc::new(Selection::new(3));
    let source = rows();
    let all = Rows::all(Arc::clone(source.source()));
    let narrowed = source.narrowed(vec![0, 2]);

    let first = cache.status_of(TabId::new(1), &all, &marked);
    let second = cache.status_of(TabId::new(2), &narrowed, &marked);
    let again = cache.status_of(TabId::new(1), &all, &marked);
    assert_eq!(cache.computed, 2);
    assert_eq!((first.folders, first.files, first.bytes), (1, 2, 30));
    assert_eq!((second.folders, second.files, second.bytes), (1, 1, 20));
    assert_eq!((again.folders, again.files, again.bytes), (1, 2, 30));

    drop(source);
    drop(all);
    drop(narrowed);
    let fresh = rows();
    let status = cache.status_of(TabId::new(1), &fresh, &marked);
    assert_eq!(cache.computed, 3);
    assert_eq!(status.bytes, 30);
}

#[test]
fn a_narrowed_view_of_the_same_tab_recomputes_its_totals() {
    let mut cache = TotalsCache::default();
    let marked = Arc::new(Selection::new(3));
    let all = rows();
    let narrowed = all.narrowed(vec![0]);

    let first = cache.status_of(TabId::new(1), &all, &marked);
    let second = cache.status_of(TabId::new(1), &narrowed, &marked);
    assert_eq!(cache.computed, 2);
    assert_eq!((first.folders, first.files, first.bytes), (1, 2, 30));
    assert_eq!((second.folders, second.files, second.bytes), (1, 0, 0));
}

#[test]
fn closed_tab_selections_are_not_retained_and_stale_entries_are_pruned() {
    let mut cache = TotalsCache::default();
    let tab1_rows = rows();
    let tab1_sel = Arc::new(Selection::new(3));
    let weak_sel = Arc::downgrade(&tab1_sel);
    cache.status_of(TabId::new(1), &tab1_rows, &tab1_sel);
    assert_eq!(Arc::strong_count(&tab1_sel), 1);

    drop(tab1_sel);
    drop(tab1_rows);
    assert!(
        weak_sel.upgrade().is_none(),
        "cache must not keep closed tab selections alive"
    );

    let tab2_rows = rows();
    let tab2_sel = Arc::new(Selection::new(3));
    cache.status_of(TabId::new(2), &tab2_rows, &tab2_sel);
    assert_eq!(cache.tabs.len(), 1);
    assert!(cache.tabs.contains_key(&TabId::new(2)));
}
