//! Exercises positional totals, rebuild Busy replies and deadline fallback.

use super::*;
use crate::answer::{SharedVolume, State};
use navo_index::{
    file::Header,
    ntfs::NtfsIndex,
    pipe::{CancelToken, QueryTerm, Request},
    table::{Flags, NO_PARENT, NameTable},
};

fn volume() -> SharedVolume {
    volume_at("C:")
}

/// Restores a full test generation rooted at the supplied drive.
fn volume_at(root: &str) -> SharedVolume {
    let mut table = NameTable::new();
    table.push(NO_PARENT, root, Flags::FOLDER).unwrap();
    table.push(0, "folder", Flags::FOLDER).unwrap();
    table.push(1, "file", Flags::NONE).unwrap();
    table.set_size(2, 100).unwrap();
    let header = Header {
        volume_serial: 1,
        journal_id: 2,
        next_usn: 10,
        root: root.into(),
        built_at: 0,
    };
    let index = NtfsIndex::restore((header, table, [(5, 0), (8, 1), (9, 2)].into()), 1, 2).unwrap();
    SharedVolume::new(State {
        index: Some(Box::new(index)),
        status: navo_index::pipe::VolumeStatus {
            root: root.into(),
            ..Default::default()
        },
        ..Default::default()
    })
}

#[test]
fn service_answers_requested_totals_and_marks_building_volumes_incomplete() {
    let volume = volume();
    let request = Request {
        terms: vec![QueryTerm::FolderTotalsV1(vec![
            "c:/folder/".into(),
            "C:\\missing".into(),
            "D:\\".into(),
        ])],
    };
    let reply = crate::answer::answer(std::slice::from_ref(&volume), &request, &CancelToken::new())
        .totals
        .unwrap();
    assert!(!reply.busy);
    assert_eq!(
        reply.totals,
        [
            Some(FolderTotals {
                bytes: 100,
                files: 1,
                folders: 0,
                complete: true
            }),
            None,
            None
        ]
    );
}

#[test]
fn building_volumes_report_incomplete_totals() {
    let volume = volume();
    let paths = ["C:\\folder".into(), "C:\\missing".into()];
    volume.shared.write().unwrap().status.progress = Some(0);
    let reply = answer_before(
        std::slice::from_ref(&volume),
        &paths,
        Instant::now() + Duration::from_secs(30),
    )
    .totals
    .unwrap();
    assert!(!reply.totals[0].as_ref().unwrap().complete);
    assert!(!reply.totals[1].as_ref().unwrap().complete);
    volume.shared.write().unwrap().index = None;
    let reply = answer_before(
        std::slice::from_ref(&volume),
        &paths,
        Instant::now() + Duration::from_secs(30),
    )
    .totals
    .unwrap();
    assert_eq!(reply.totals[0], Some(FolderTotals::default()));
}

#[test]
fn busy_volume_answers_within_budget_and_requests_fallback() {
    let volume = volume();
    let _writer = volume.shared.write().unwrap();
    let started = Instant::now();
    let reply = answer(std::slice::from_ref(&volume), &["C:\\folder".into()])
        .totals
        .unwrap();
    assert!(!reply.busy);
    assert_eq!(reply.totals, [None]);
    assert!(started.elapsed() < Duration::from_secs(1));
}

#[test]
fn expired_deadlines_request_fallback_even_without_lock_contention() {
    let reply = answer_before(&[volume()], &["C:".into()], Instant::now())
        .totals
        .unwrap();
    assert!(!reply.busy);
    assert_eq!(reply.totals, [None]);
}

#[test]
fn total_path_components_are_capped_before_taking_the_read_lock() {
    let volume = volume();
    let _writer = volume.shared.write().unwrap();
    let paths = vec!["C:/".to_owned() + &"a/".repeat(64); 64];
    let reply = answer_before(
        std::slice::from_ref(&volume),
        &paths,
        Instant::now() + Duration::from_secs(60),
    )
    .totals
    .unwrap();
    assert!(!reply.busy);
    assert!(reply.totals.is_empty());
}

#[test]
fn service_folder_paths_match_unicode_names() {
    let volume = volume();
    volume
        .shared
        .write()
        .unwrap()
        .index
        .as_deref_mut()
        .unwrap()
        .table
        .rename(1, 0, "Ä")
        .unwrap();
    let reply = answer(&[volume], &["c:/ä".into()]).totals.unwrap();
    assert!(!reply.busy);
    assert_eq!(reply.totals[0].as_ref().unwrap().bytes, 100);
}

#[test]
fn search_only_totals_preserve_healthy_positions_and_search_hits() {
    let volumes = [volume(), volume_at("D:")];
    volumes[0]
        .shared
        .write()
        .unwrap()
        .index
        .as_deref_mut()
        .unwrap()
        .make_search_only();
    let request = Request {
        terms: vec![QueryTerm::Name("file".into())],
    };
    let search = crate::answer::answer(&volumes, &request, &CancelToken::new());
    assert_eq!(search.hits.len(), 2);
    let paths = [
        "C:\\folder".into(),
        "D:\\folder".into(),
        "C:\\missing".into(),
    ];
    let reply = answer(&volumes, &paths).totals.unwrap();
    assert!(reply.busy, "requested search-only volumes must report Busy");
    assert_eq!(
        reply.totals,
        [
            None,
            Some(FolderTotals {
                bytes: 100,
                files: 1,
                folders: 0,
                complete: true
            }),
            None
        ]
    );
    let healthy = answer(&volumes, &["D:\\folder".into()]).totals.unwrap();
    assert!(!healthy.busy);
    assert_eq!(healthy.totals[0].as_ref().unwrap().bytes, 100);
}

#[test]
fn timeout_after_partial_mixed_work_keeps_resolved_totals_and_drops_busy() {
    let volumes = [volume(), volume_at("D:"), volume_at("E:")];
    volumes[0]
        .shared
        .write()
        .unwrap()
        .index
        .as_deref_mut()
        .unwrap()
        .make_search_only();
    let _writer = volumes[2].shared.write().unwrap();
    let paths = [
        "C:\\folder".into(),
        "D:\\folder".into(),
        "E:\\folder".into(),
    ];
    let reply = answer_before(&volumes, &paths, Instant::now() + Duration::from_millis(20))
        .totals
        .unwrap();
    let resolved = Some(FolderTotals {
        bytes: 100,
        files: 1,
        folders: 0,
        complete: true,
    });
    assert_eq!(
        (reply.totals, reply.busy),
        (vec![None, resolved, None], false),
        "a late deadline keeps D: and marks only the unresolved rest unavailable, never Busy"
    );
}

#[test]
fn totals_profile_timeout_closes_the_volume_and_logs_once() {
    let folder = tempfile::tempdir().unwrap();
    let notice = std::sync::Arc::new(crate::profiles::TimeoutNotice::new(
        crate::service_log::Log::open(folder.path()),
    ));
    let scope = crate::profiles::ProfileScope::new(r"C:\Users", r"C:\Users\me").unwrap();
    let volume = volume();
    {
        let mut state = volume.shared.write().unwrap();
        state.search = crate::search::SearchIndex::default()
            .with_profiles(Some(scope))
            .with_timeout_notice(std::sync::Arc::clone(&notice));
    }
    let state = volume.shared.read().unwrap();
    for _ in 0..2 {
        let lookup = volume_lookup(&state, Instant::now()).unwrap();
        assert_eq!(*lookup.profiles, ProfileIds::Closed);
    }
    let log = std::fs::read_to_string(folder.path().join(crate::service_log::LOG_NAME))
        .unwrap_or_default();
    assert_eq!(log.matches("profile lookup timed out").count(), 1, "{log}");
}

fn mutate_table(volume: &SharedVolume, f: impl FnOnce(&mut NameTable)) {
    let mut state = volume.shared.write().unwrap();
    f(&mut state.index.as_deref_mut().unwrap().table);
}

#[test]
fn repeated_totals_reuse_cached_folder_lookup_and_invalidate_on_mutation_or_swap() {
    let volume = volume();
    let first = answer(std::slice::from_ref(&volume), &["C:\\folder".into()])
        .totals
        .unwrap();
    assert_eq!(first.totals[0].as_ref().unwrap().bytes, 100);
    assert_eq!(
        volume.shared.read().unwrap().search.folder_lookup_builds(),
        1
    );

    // Repeated calls (including case/slash variants) hit the per-generation folder cache.
    for path in ["C:\\folder", "c:/FOLDER/", "C:/folder\\"] {
        let repeat = answer(std::slice::from_ref(&volume), &[path.into()])
            .totals
            .unwrap();
        assert_eq!(repeat.totals[0].as_ref().unwrap().bytes, 100, "{path}");
    }
    assert_eq!(
        volume.shared.read().unwrap().search.folder_lookup_builds(),
        1,
        "repeated totals queries must reuse the cached lookup without rebuilding FolderLookup"
    );

    // In-place file size updates are seen immediately even without forgetting the folder cache.
    mutate_table(&volume, |table| table.set_size(2, 250).unwrap());
    let resized = answer(std::slice::from_ref(&volume), &["C:\\folder".into()])
        .totals
        .unwrap();
    assert_eq!(resized.totals[0].as_ref().unwrap().bytes, 250);
    assert_eq!(
        volume.shared.read().unwrap().search.folder_lookup_builds(),
        1
    );

    // Untracked in-place rename invalidates stale cache entries immediately.
    mutate_table(&volume, |table| table.rename(1, 0, "moved").unwrap());
    let old = answer(std::slice::from_ref(&volume), &["C:\\folder".into()])
        .totals
        .unwrap();
    assert_eq!(
        old.totals,
        [None],
        "old path must not read a stale cache entry"
    );
    let moved = answer(std::slice::from_ref(&volume), &["C:\\moved".into()])
        .totals
        .unwrap();
    assert_eq!(moved.totals[0].as_ref().unwrap().bytes, 250);

    // Full index swap invalidates cached ids and caches the new generation cleanly.
    let mut fresh = NameTable::new();
    fresh.push(NO_PARENT, "C:", Flags::FOLDER).unwrap();
    fresh.push(0, "moved", Flags::FOLDER).unwrap();
    fresh.push(1, "file", Flags::NONE).unwrap();
    fresh.set_size(2, 777).unwrap();
    let header = Header {
        volume_serial: 1,
        journal_id: 2,
        next_usn: 20,
        root: "C:".into(),
        built_at: 0,
    };
    let swapped =
        NtfsIndex::restore((header, fresh, [(5, 0), (8, 1), (9, 2)].into()), 1, 2).unwrap();
    crate::rebuild_session::replace(&volume.shared, swapped);
    let after_swap = answer(std::slice::from_ref(&volume), &["C:\\moved".into()])
        .totals
        .unwrap();
    assert_eq!(after_swap.totals[0].as_ref().unwrap().bytes, 777);
    let builds_after_swap = volume.shared.read().unwrap().search.folder_lookup_builds();
    let cached_again = answer(std::slice::from_ref(&volume), &["C:\\moved".into()])
        .totals
        .unwrap();
    assert_eq!(cached_again.totals[0].as_ref().unwrap().bytes, 777);
    assert_eq!(
        volume.shared.read().unwrap().search.folder_lookup_builds(),
        builds_after_swap,
        "new generation must reuse its cached lookup on repeat queries"
    );
}
