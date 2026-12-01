mod pipe;

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use navo_index::pipe::{Hit as IndexHit, PipeError, Reply, Status, VolumeStatus};
use navo_index::table::Flags;

use crate::command_center::index_source::PipeQueries;
use crate::command_center::{
    Cancel, Group, Hit, HitSink, IndexHooks, IndexMode, IndexOptions, IndexSource, Indexing, Query,
    RecentSource, Request, ResultSource, Results, Row, Scope, Target,
};
use crate::window_view::Frecent;

fn request(generation: u64) -> Request {
    Request {
        query: Query::parse("budget"),
        generation,
        here: None,
        limit: 500,
    }
}

fn reply() -> Reply {
    Reply {
        totals: None,
        memory: None,
        hits: vec![IndexHit {
            path: r"C:\Docs\budget.xlsx".into(),
            flags: Flags::NONE.bits(),
            score: 80,
            indices: vec![0, 1, 2, 3, 4, 5],
        }],
        status: Status::default(),
        ..Reply::default()
    }
}

fn hooks() -> IndexHooks {
    IndexHooks {
        host: Arc::new(|_, _, _, _| reply()),
        ..IndexHooks::none()
    }
}

fn source(mode: IndexMode, hooks: IndexHooks) -> IndexSource {
    IndexSource::new(
        IndexOptions {
            mode,
            ..IndexOptions::default()
        },
        hooks,
        Arc::new(|_| Vec::new()),
    )
}

fn run(source: &IndexSource) -> Vec<Hit> {
    let request = request(1);
    let sink = HitSink::new(1);
    source.search(&request, &sink, &Cancel::new());
    sink.drain(1)
}

#[test]
fn auto_walks_only_when_the_index_service_is_absent() {
    let mut hooks = hooks();
    hooks.pipe = PipeQueries::new(Arc::new(|_, _, _| Err(PipeError::NotAvailable)));
    let hits = run(&source(IndexMode::Auto, hooks));
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].source, "index");
}

#[test]
fn auto_never_walks_when_a_running_service_does_not_answer() {
    for error in [
        PipeError::TimedOut,
        PipeError::InvalidResponse,
        PipeError::Io(std::io::ErrorKind::BrokenPipe.into()),
    ] {
        let error = std::sync::Mutex::new(Some(error));
        let mut hooks = hooks();
        hooks.host = Arc::new(|_, _, _, _| panic!("a running service must not start the walk"));
        hooks.pipe = PipeQueries::new(Arc::new(move |_, _, _| {
            Err(error.lock().unwrap().take().unwrap())
        }));
        let source = source(IndexMode::Auto, hooks);
        assert!(run(&source).is_empty());
        assert!(source.indexing(&request(1)).is_some_and(|note| note.busy));
        assert!(!source.wait_for_more(&request(1), &Cancel::new()));
    }
}

#[test]
fn service_without_a_pipe_returns_nothing_and_never_calls_the_host() {
    let mut hooks = hooks();
    hooks.host = Arc::new(|_, _, _, _| panic!("service must not use the host"));
    assert!(run(&source(IndexMode::Service, hooks)).is_empty());
}

#[test]
fn off_does_not_query_either_backend() {
    let mut hooks = hooks();
    hooks.host = Arc::new(|_, _, _, _| panic!("off must not use the host"));
    hooks.pipe = crate::command_center::index_source::PipeQueries::new(Arc::new(|_, _, _| {
        panic!("off must not use the pipe")
    }));
    assert!(run(&source(IndexMode::Off, hooks)).is_empty());
}

#[test]
fn no_rows_exist_before_the_first_complete_snapshot() {
    let mut hooks = hooks();
    hooks.host = Arc::new(|_, _, _, _| Reply::default());
    assert!(run(&source(IndexMode::Walk, hooks)).is_empty());
}

#[test]
fn auto_merges_walk_hits_for_a_refused_volume_and_deduplicates_places() {
    let mut hooks = hooks();
    hooks.pipe = crate::command_center::index_source::PipeQueries::new(Arc::new(|_, _, _| {
        let mut reply = reply();
        reply.status.volumes = vec![VolumeStatus {
            root: "D:".into(),
            errors: vec!["volume refused".into()],
            ..VolumeStatus::default()
        }];
        Ok(reply)
    }));
    hooks.host = Arc::new(|_, _, _, service| {
        assert_eq!(service.unwrap().volumes[0].root, "D:");
        let mut reply = reply();
        reply.hits[0].path = r"c:\Docs\budget.xlsx".into();
        reply.hits.push(IndexHit {
            path: r"D:\Docs\budget.xlsx".into(),
            score: 100,
            ..reply.hits[0].clone()
        });
        reply
    });
    let hits = run(&source(IndexMode::Auto, hooks));
    assert_eq!(hits.len(), 2);
    assert!(
        matches!(&hits[0].target, Target::Open { location, .. } if location.as_str().starts_with("D:"))
    );
}

#[test]
fn recent_wins_deduplication_and_keeps_the_higher_score() {
    let load = Arc::new(|_| {
        vec![Frecent {
            location: r"C:\Docs\budget.xlsx".into(),
            is_folder: false,
            weight: 100.0,
        }]
    });
    let source = IndexSource::new(IndexOptions::default(), hooks(), load.clone());
    let mut hits = run(&source);
    let score = hits[0].score;
    hits.extend(RecentSource::new(load).matches(&request(1).query));
    let rows = Results::merge(hits, Scope::Files);
    let kept: Vec<_> = rows
        .iter()
        .filter_map(|row| match row {
            Row::Hit(hit) => Some(hit),
            _ => None,
        })
        .collect();
    assert_eq!(kept.len(), 1);
    assert_eq!(kept[0].source, "recent");
    assert!(kept[0].score >= score);
}

#[test]
fn indexing_note_uses_the_count_without_a_percentage() {
    let mut hooks = hooks();
    hooks.host = Arc::new(|_, _, _, _| Reply {
        status: Status {
            volumes: vec![VolumeStatus {
                root: "C:".into(),
                entries: 12_345,
                progress: Some(0),
                errors: Vec::new(),
                total_files: None,
            }],
        },
        ..Reply::default()
    });
    let source = source(IndexMode::Walk, hooks);
    run(&source);
    let note = source.indexing(&request(1)).unwrap();
    assert_eq!(
        note,
        Indexing {
            root: "C:".into(),
            count: 12_345,
            busy: false,
        }
    );
    assert!(note.text().contains("12,345"));
    assert!(!note.text().contains('%'));
}

#[test]
fn shown_index_rows_load_metadata_once_after_search() {
    let calls = Arc::new(AtomicUsize::new(0));
    let count = calls.clone();
    let mut hooks = hooks();
    hooks.metadata =
        crate::command_center::index_source::IndexMetadata::new(Arc::new(move |location| {
            count.fetch_add(1, Ordering::SeqCst);
            Ok(navo_fs::FsEntry {
                name: location.name().unwrap(),
                kind: navo_fs::EntryKind::File,
                size: 42,
                modified_ms: Some(123),
                attributes: navo_fs::Attributes::default(),
            })
        }));
    let source = source(IndexMode::Walk, hooks);
    let hits = run(&source);
    assert_eq!(calls.load(Ordering::SeqCst), 0);
    source.shown(&hits, &Cancel::new());
    source.shown(&hits, &Cancel::new());
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    let Target::Open { location, .. } = &hits[0].target else {
        panic!("open target")
    };
    let metadata = source.metadata(location).unwrap();
    assert_eq!((metadata.size, metadata.modified_ms), (42, Some(123)));
    assert_eq!(hits[0].group, Group::Files);
}

#[test]
fn stale_or_behind_status_surfaces_calm_health_note_without_blocking_hits() {
    let mut hooks = hooks();
    hooks.pipe = PipeQueries::new(Arc::new(|_, _, _| {
        let mut r = reply();
        r.status.volumes = vec![VolumeStatus {
            root: "C:".into(),
            errors: vec!["updating volume index: access denied".into()],
            ..VolumeStatus::default()
        }];
        Ok(r)
    }));
    let source = source(IndexMode::Service, hooks);
    let hits = run(&source);
    assert_eq!(hits.len(), 1, "search results must not be blocked");
    assert_eq!(
        source.index_health(&request(1)).as_deref(),
        Some("Index is not updating · results come from the last saved index")
    );
}

#[test]
fn index_health_note_covers_behind_rebuild_waiting_stale_and_skips_ready() {
    use navo_index::pipe::{QueryTerm, VolumeDetail, VolumeState};

    let status = Status {
        volumes: vec![VolumeStatus {
            root: "C:".into(),
            ..VolumeStatus::default()
        }],
    };
    assert_eq!(
        crate::command_center::index_health_note(
            &status,
            Some(&[VolumeDetail {
                state: VolumeState::Ready,
                ..VolumeDetail::default()
            }]),
        ),
        None
    );
    assert_eq!(
        crate::command_center::index_health_note(
            &status,
            Some(&[VolumeDetail {
                state: VolumeState::Behind,
                lag_bytes: 2 * 1024 * 1024,
                ..VolumeDetail::default()
            }]),
        )
        .as_deref(),
        Some("Index is catching up · recent file changes may not appear yet")
    );
    assert_eq!(
        crate::command_center::index_health_note(
            &status,
            Some(&[VolumeDetail {
                state: VolumeState::RebuildWaiting,
                rebuild_in_s: Some(360),
                ..VolumeDetail::default()
            }]),
        )
        .as_deref(),
        Some("Index rebuild in 6 min · recent file changes may not appear yet")
    );

    let pipe = PipeQueries::new(Arc::new(move |_, query, _| {
        assert_eq!(query.request.terms, vec![QueryTerm::StatusV2]);
        Ok(Reply {
            status: status.clone(),
            status_detail: Some(vec![VolumeDetail {
                state: VolumeState::RebuildWaiting,
                rebuild_in_s: Some(180),
                ..VolumeDetail::default()
            }]),
            ..Reply::default()
        })
    }));
    let options = IndexOptions {
        mode: IndexMode::Service,
        ..IndexOptions::default()
    };
    assert_eq!(
        crate::command_center::query_index_health(&pipe, &options).as_deref(),
        Some("Index rebuild in 3 min · recent file changes may not appear yet")
    );
    let walk = IndexOptions {
        mode: IndexMode::Walk,
        ..options
    };
    assert_eq!(
        crate::command_center::query_index_health(&pipe, &walk),
        None
    );
}
