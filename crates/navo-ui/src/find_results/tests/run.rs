//! Background run tests for the find results window.

use std::ops::ControlFlow;
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use navo_core::Location;
use navo_core::find::{FileHits, FindQuery};
use navo_core::{EntryKind, ProviderPath};
use navo_fs::find::{FindError, FindProgress, FoundBatch, FoundFile};
use navo_fs::{Attributes, FsEntry};

use crate::command_center::content_source::ContentWalk;
use crate::find_results::run::{FindRun, RunEvent, start};

const WAIT: Duration = Duration::from_secs(10);

fn batch(name: &str) -> FoundBatch {
    FoundBatch {
        files: vec![FoundFile {
            relative: ProviderPath::from_text(name),
            entry: FsEntry {
                name: ProviderPath::from_text(name),
                kind: EntryKind::File,
                size: 1,
                modified_ms: None,
                attributes: Attributes::default(),
            },
            hits: FileHits::default(),
            origin: Default::default(),
        }],
        progress: FindProgress::default(),
    }
}

/// A walk that fails for roots named `bad` and finds one file elsewhere, recording each call.
fn fake(calls: Arc<Mutex<Vec<(String, usize)>>>) -> ContentWalk {
    Arc::new(move |root, query, _, sink| {
        calls
            .lock()
            .expect("the call log is not poisoned")
            .push((root.as_str().to_owned(), query.within.len()));
        if root.as_str().ends_with("bad") {
            return Err(FindError::Invalid("broken".into()));
        }
        let _ = sink(batch("found.txt"));
        Ok(FindProgress {
            scanned: 3,
            ..FindProgress::default()
        })
    })
}

fn query(within: &[&str]) -> FindQuery {
    let mut query = FindQuery::parse("needle");
    query.within = within.iter().map(|value| (*value).to_owned()).collect();
    query
}

fn events(run: &FindRun) -> Vec<RunEvent> {
    let mut events = Vec::new();
    loop {
        let event = run.receive.recv_timeout(WAIT).expect("the run ends");
        let done = matches!(event, RunEvent::Done(_));
        events.push(event);
        if done {
            return events;
        }
    }
}

fn location(text: &str) -> Location {
    Location::new(text).expect("a valid location")
}

#[test]
fn two_roots_one_failing_report_the_failure_and_finish() {
    let calls = Arc::new(Mutex::new(Vec::new()));
    let (run, roots) = start(
        fake(Arc::clone(&calls)),
        location("/tmp/navo-run/base"),
        query(&["one", "bad", "../../../../up"]),
    );
    assert_eq!(
        roots,
        vec![
            location("/tmp/navo-run/base/one"),
            location("/tmp/navo-run/base/bad")
        ]
    );
    let events = events(&run);
    assert!(
        matches!(&events[0], RunEvent::RootFailed { root: 2, .. }),
        "the unresolved root fails at once: {events:?}"
    );
    assert!(matches!(&events[1], RunEvent::Batch { root: 0, batch } if batch.files.len() == 1));
    assert!(
        matches!(&events[2], RunEvent::RootFailed { root: 1, error } if error.contains("broken"))
    );
    assert!(matches!(&events[3], RunEvent::Done(Ok(progress)) if progress.scanned == 3));
    assert_eq!(events.len(), 4);
    let calls = calls.lock().expect("the call log is not poisoned");
    assert_eq!(
        *calls,
        vec![
            ("/tmp/navo-run/base/one".to_owned(), 0),
            ("/tmp/navo-run/base/bad".to_owned(), 0)
        ]
    );
}

#[test]
fn empty_within_walks_the_base_and_its_failure_is_the_run_error() {
    let calls = Arc::new(Mutex::new(Vec::new()));
    let (run, roots) = start(
        fake(Arc::clone(&calls)),
        location("/tmp/navo-run/bad"),
        query(&[]),
    );
    assert_eq!(roots, vec![location("/tmp/navo-run/bad")]);
    let events = events(&run);
    assert!(
        matches!(&events[..], [RunEvent::Done(Err(error))] if error.contains("broken")),
        "{events:?}"
    );
}

#[test]
fn a_single_unresolvable_root_is_the_run_error() {
    let calls = Arc::new(Mutex::new(Vec::new()));
    let (run, roots) = start(
        fake(Arc::clone(&calls)),
        location("/tmp/navo-run"),
        query(&["../../../../up"]),
    );
    assert!(roots.is_empty());
    let events = events(&run);
    assert!(
        matches!(&events[..], [RunEvent::Done(Err(_))]),
        "{events:?}"
    );
    assert!(
        calls
            .lock()
            .expect("the call log is not poisoned")
            .is_empty()
    );
}

#[test]
fn dropping_the_run_cancels_the_walk() {
    let (exit_send, exit) = mpsc::channel();
    let walk: ContentWalk = Arc::new(move |_, _, cancel, sink| {
        while sink(batch("again.txt")) == ControlFlow::Continue(()) {}
        let _ = exit_send.send(cancel.is_cancelled());
        Err(FindError::Cancelled)
    });
    let (run, _) = start(walk, location("/tmp/navo-run"), query(&[]));
    assert!(matches!(
        run.receive.recv_timeout(WAIT),
        Ok(RunEvent::Batch { root: 0, .. })
    ));
    drop(run);
    assert_eq!(exit.recv_timeout(WAIT), Ok(true));
}

#[test]
fn two_roots_on_disk_keeps_healthy_hits_marks_missing_unreachable_and_sums_progress() {
    use std::fs;
    use std::time::{Instant, SystemTime, UNIX_EPOCH};

    use crate::find_results::book::{FindBook, UnreachableRoot};

    let unique = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("clock")
        .as_nanos();
    let root = std::env::temp_dir().join(format!("navo-fr53-run-{unique}"));
    let good = root.join("good");
    let sub = good.join("sub");
    let missing = root.join("missing");
    fs::create_dir_all(&sub).expect("create test tree");
    fs::write(good.join("top.rs"), "let needle = 1;\n").expect("write top");
    fs::write(sub.join("nested.rs"), "needle one\nneedle two\n").expect("write nested");
    fs::write(good.join("other.rs"), "nothing here\n").expect("write other");

    let mut book = FindBook::new();
    let query_text = format!(
        "needle in:\"{}\" in:\"{}\"",
        good.display(),
        missing.display()
    );
    let id = book.add(query_text, location(&root.to_string_lossy()));
    let walk: ContentWalk =
        Arc::new(|root, query, cancel, sink| navo_fs::find::walk_files(root, query, cancel, sink));
    book.tab_mut(id).expect("tab").start(walk);

    let deadline = Instant::now() + WAIT;
    while book.tab(id).expect("tab").is_running() {
        assert!(Instant::now() < deadline, "multi-root walk timed out");
        let _ = book.drain(Instant::now());
        std::thread::yield_now();
    }

    let tab = book.tab(id).expect("tab");
    assert!(
        tab.error.is_none(),
        "unexpected fatal error: {:?}",
        tab.error
    );
    assert_eq!(tab.roots.len(), 2);
    assert_eq!(tab.unreachable.len(), 1);
    assert!(matches!(
        &tab.unreachable[0],
        UnreachableRoot::WalkFailed { location, .. }
            if location.as_str() == missing.to_string_lossy()
    ));
    assert_eq!(tab.store.file_count(), 2);
    assert_eq!(tab.store.hit_total(), 3);
    assert_eq!(tab.progress.scanned, 3);
    assert_eq!(tab.progress.matched, 2);
    assert_eq!(tab.progress.hits, 3);
    assert_eq!(tab.total_roots(), 2);
    assert!(tab.is_multi_root());

    let mut displayed_folders: Vec<String> = (0..tab.store.folder_count())
        .filter_map(|i| u32::try_from(i).ok().and_then(|id| tab.folder_display(id)))
        .collect();
    displayed_folders.sort();
    assert_eq!(
        displayed_folders,
        vec![
            good.to_string_lossy().into_owned(),
            sub.to_string_lossy().into_owned(),
        ]
    );
    let mut resolved_files: Vec<String> = (0..tab.store.file_count())
        .filter_map(|i| {
            u32::try_from(i)
                .ok()
                .and_then(|id| tab.file_location(id))
                .map(|loc| loc.as_str().to_owned())
        })
        .collect();
    resolved_files.sort();
    assert_eq!(
        resolved_files,
        vec![
            sub.join("nested.rs").to_string_lossy().into_owned(),
            good.join("top.rs").to_string_lossy().into_owned(),
        ]
    );

    let _ = fs::remove_dir_all(&root);
}

#[test]
fn mid_walk_root_failure_preserves_scanned_and_skipped_counts_on_done() {
    let walk: ContentWalk = Arc::new(|root, _, _, sink| {
        if root.as_str().ends_with("flaky") {
            let mut partial = batch("first.txt");
            partial.progress = FindProgress {
                scanned: 5,
                hits: 1,
                matched: 1,
                skipped: 2,
                current: None,
            };
            let _ = sink(partial);
            return Err(FindError::Invalid("disk vanished".into()));
        }
        let _ = sink(batch("second.txt"));
        Ok(FindProgress {
            scanned: 3,
            hits: 2,
            matched: 1,
            skipped: 1,
            current: None,
        })
    });
    let (run, _) = start(
        walk,
        location("/tmp/navo-run/base"),
        query(&["flaky", "healthy"]),
    );
    let events = events(&run);
    let done = events.into_iter().find_map(|event| match event {
        RunEvent::Done(Ok(progress)) => Some(progress),
        _ => None,
    });
    let progress = done.expect("multi-root run should finish with Ok progress");
    assert_eq!(progress.scanned, 8);
    assert_eq!(progress.skipped, 3);
    assert_eq!(progress.hits, 3);
    assert_eq!(progress.matched, 2);
}
