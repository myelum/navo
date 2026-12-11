//! Direct tests for the rebuild-session hint and actual-swap helpers.

use std::sync::{Arc, Barrier, RwLock};

use navo_index::{
    file::Header,
    ntfs::NtfsIndex,
    table::{Flags, NO_PARENT, NameTable},
};

use super::super::answer::{Shared, State};
use super::{rebuild_hint, replace};

/// Builds a published root plus `files` distinct files; invalid fixture data panics.
fn index(prefix: &str, files: usize) -> NtfsIndex {
    let header = Header {
        volume_serial: 42,
        journal_id: 7,
        next_usn: 100,
        root: "C:".into(),
        built_at: 1234,
    };
    let mut table = NameTable::new();
    let root = table.push(NO_PARENT, "C:", Flags::FOLDER).unwrap();
    for number in 0..files {
        table
            .push(root, &format!("{prefix}-{number:04}.txt"), Flags::NONE)
            .unwrap();
    }
    NtfsIndex::restore((header, table, [(5, 0)].into()), 42, 7).unwrap()
}

/// Publishes one index with no pending progress.
fn shared(index: NtfsIndex) -> Shared {
    Arc::new(RwLock::new(State {
        index: Some(Box::new(index)),
        ..State::default()
    }))
}

#[test]
fn replace_publishes_the_new_index_after_active_readers_finish() {
    let shared = shared(index("old", 1));
    shared.write().unwrap().status.progress = Some(7);
    let entered = Barrier::new(2);
    std::thread::scope(|scope| {
        let reader = scope.spawn(|| {
            let state = shared.read().unwrap();
            entered.wait();
            assert_eq!(
                state.index.as_deref().unwrap().table.name(1),
                Some("old-0000.txt")
            );
        });
        entered.wait();
        replace(&shared, index("new", 1));
        reader.join().unwrap();
    });
    let state = shared.read().unwrap();
    assert_eq!(
        state.index.as_deref().unwrap().table.name(1),
        Some("new-0000.txt")
    );
    assert_eq!(state.status.progress, None);
}

#[test]
fn rebuild_hint_follows_the_published_index_before_and_after_replace() {
    let shared = shared(index("old", 2));
    let before = rebuild_hint(&shared);
    {
        let state = shared.read().unwrap();
        let old = state.index.as_deref().unwrap();
        assert_eq!(before.entries, old.table.len() + old.table.len() / 16);
        assert_eq!(
            before.folders,
            old.table.folder_count() + old.table.folder_count() / 16
        );
        assert_eq!(
            before.name_bytes,
            old.table.live_name_bytes() + old.table.live_name_bytes() / 16
        );
    }
    replace(&shared, index("new", 32));
    let after = rebuild_hint(&shared);
    let state = shared.read().unwrap();
    let new = state.index.as_deref().unwrap();
    assert_eq!(after.entries, new.table.len() + new.table.len() / 16);
    assert!(after.entries > before.entries);
}
