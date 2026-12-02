use std::collections::HashSet;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::time::Duration;

use navo_core::{FsError, FsErrorKind, ProviderId, ProviderPath};
use navo_fs::{
    Attributes, CancelToken, Capabilities, EntryBatch, EntryKind, FakeFs, FakeOp, Fault, FsEntry,
    ListSink, WATCH_MAX_DELAY, WATCH_QUIET, Watch, WatchChange, WatchSink,
};

use super::*;
use crate::file::{self, Header};
use crate::table::{Flags, NO_PARENT};

const WAIT: Duration = Duration::from_secs(5);

struct Rig {
    fs: Arc<FakeFs>,
    queue: Arc<IoQueue>,
    folder: tempfile::TempDir,
    now: Arc<AtomicU64>,
    base: Instant,
}

impl Rig {
    fn new() -> Self {
        let fs = Arc::new(FakeFs::new().with_watch());
        fs.add_folder("tree");
        Self {
            fs,
            queue: Arc::new(IoQueue::new()),
            folder: tempfile::tempdir().unwrap(),
            now: Arc::new(AtomicU64::new(0)),
            base: Instant::now(),
        }
    }

    fn path(&self) -> PathBuf {
        self.folder.path().join("tree.index")
    }

    fn options(&self, provider: Arc<dyn Provider>) -> HostOptions {
        HostOptions {
            provider,
            queue: Arc::clone(&self.queue),
            root: self.fs.location("tree"),
            snapshot: self.path(),
            limits: Limits {
                max_entries: 100_000,
                exclude: vec!["skip".to_owned()],
            },
        }
    }

    fn start(&self) -> Host {
        self.start_provider(self.fs.clone())
    }

    fn start_with_limit(&self, max_entries: usize) -> Host {
        self.start_provider_with_limit(self.fs.clone(), max_entries)
    }

    fn start_provider_with_limit(&self, provider: Arc<dyn Provider>, max_entries: usize) -> Host {
        let mut options = self.options(provider);
        options.limits.max_entries = max_entries;
        let (now, base) = (Arc::clone(&self.now), self.base);
        Host::start_with_clock(
            options,
            Arc::new(move || base + Duration::from_millis(now.load(Ordering::SeqCst))),
        )
        .unwrap()
    }

    fn start_provider(&self, provider: Arc<dyn Provider>) -> Host {
        let (now, base) = (Arc::clone(&self.now), self.base);
        Host::start_with_clock(
            self.options(provider),
            Arc::new(move || base + Duration::from_millis(now.load(Ordering::SeqCst))),
        )
        .unwrap()
    }

    fn tick(&self, host: &Host, milliseconds: u64) {
        self.now.store(milliseconds, Ordering::SeqCst);
        let (sender, receiver) = mpsc::channel();
        host.sender.send(Message::Barrier(sender)).unwrap();
        receiver.recv_timeout(WAIT).unwrap();
    }

    fn gate(&self, after_list: bool) -> (Arc<Gate>, Receiver<()>, Sender<()>) {
        let (entered, waiting) = mpsc::channel();
        let (release, released) = mpsc::channel();
        (
            Arc::new(Gate {
                fs: Arc::clone(&self.fs),
                entered,
                release: Mutex::new(released),
                first: AtomicBool::new(true),
                after_list,
            }),
            waiting,
            release,
        )
    }

    fn saved(&self, names: &[&str]) {
        let mut table = NameTable::new();
        table.push(NO_PARENT, "tree", Flags::FOLDER).unwrap();
        for name in names {
            table.push(0, name, Flags::NONE).unwrap();
        }
        file::save(
            &self.path(),
            &Header {
                volume_serial: 0,
                journal_id: 0,
                next_usn: 0,
                root: self.fs.location("tree").as_str().to_owned(),
                built_at: 0,
            },
            &table,
        )
        .unwrap();
    }
}

/// Serves `tree/big` from generated names, so a million entries need neither FakeFs's
/// quadratic insert nor a million test allocations.
struct Generated {
    fs: Arc<FakeFs>,
    files: usize,
    batch: usize,
    extra: Mutex<Vec<String>>,
}

impl Generated {
    fn new(fs: Arc<FakeFs>, files: usize) -> Self {
        Self {
            fs,
            files,
            batch: 16_384,
            extra: Mutex::new(Vec::new()),
        }
    }

    /// Lists in `LocalFs`'s batches, so a peak measures the index and not the fixture's buffer.
    fn with_batch(mut self, batch: usize) -> Self {
        self.batch = batch;
        self
    }

    fn add_folder(&self, name: &str) {
        self.extra.lock().unwrap().push(name.to_owned());
        self.fs.add_folder(&format!("tree/big/{name}"));
    }

    fn list_big(&self, sink: &mut dyn ListSink, cancel: &CancelToken) {
        let extra = self.extra.lock().unwrap().clone();
        let total = self.files + extra.len();
        let mut sent = 0;
        while sent < total && !cancel.is_cancelled() {
            let count = self.batch.min(total - sent);
            let entries = (sent..sent + count)
                .map(|index| self.file_or_folder(index, &extra))
                .collect();
            sent += count;
            let last = sent == total;
            if sink.batch(EntryBatch { entries, last }).is_break() {
                break;
            }
        }
    }

    fn file_or_folder(&self, index: usize, extra: &[String]) -> FsEntry {
        if index < self.files {
            Self::entry(&format!("file-{index:07}.txt"), EntryKind::File)
        } else {
            Self::entry(&extra[index - self.files], EntryKind::Folder)
        }
    }

    fn entry(name: &str, kind: EntryKind) -> FsEntry {
        FsEntry {
            name: ProviderPath::from_text(name),
            kind,
            size: u64::from(kind == EntryKind::File),
            modified_ms: None,
            attributes: Attributes::default(),
        }
    }
}

impl Provider for Generated {
    fn id(&self) -> ProviderId {
        self.fs.id()
    }

    fn capabilities(&self) -> Capabilities {
        self.fs.capabilities()
    }

    fn list(
        &self,
        folder: &Location,
        sink: &mut dyn ListSink,
        cancel: &CancelToken,
    ) -> Result<(), FsError> {
        match folder.path().as_str() {
            Some("tree") => {
                let _ = sink.batch(EntryBatch {
                    entries: vec![Self::entry("big", EntryKind::Folder)],
                    last: true,
                });
            }
            Some("tree/big") => self.list_big(sink, cancel),
            _ => self.fs.list(folder, sink, cancel)?,
        }
        Ok(())
    }

    fn metadata(&self, location: &Location) -> Result<FsEntry, FsError> {
        match location.path().as_str() {
            Some("tree") => Ok(Self::entry("tree", EntryKind::Folder)),
            Some("tree/big") => Ok(Self::entry("big", EntryKind::Folder)),
            path => match path.and_then(|path| path.strip_prefix("tree/big/")) {
                Some(name) => {
                    let folder = self.extra.lock().unwrap().iter().any(|extra| extra == name);
                    let kind = if folder {
                        EntryKind::Folder
                    } else {
                        EntryKind::File
                    };
                    Ok(Self::entry(name, kind))
                }
                None => self.fs.metadata(location),
            },
        }
    }

    fn watch_tree(&self, folder: &Location, sink: WatchSink) -> Result<Watch, FsError> {
        self.fs.watch_tree(folder, sink)
    }
}

fn names(table: &NameTable) -> HashSet<String> {
    table.iter().map(|(_, name)| name.to_owned()).collect()
}

/// Sends a barrier and returns the final status, so a status a fast scan
/// coalesced away cannot make the wait miss it.
fn built(host: &Host) -> HostStatus {
    let (sender, receiver) = mpsc::channel();
    host.sender.send(Message::Barrier(sender)).unwrap();
    receiver.recv_timeout(Duration::from_secs(120)).unwrap();
    host.statuses
        .latest()
        .expect("the worker publishes a final status")
}

/// Runs `mutate`, waits for the watcher batch it causes to reach the host, then
/// returns the final status. Fails when no batch is acknowledged.
fn refresh(host: &Host, mutate: impl FnOnce()) -> HostStatus {
    let revision = host.statuses.revision();
    mutate();
    host.statuses
        .wait(
            revision,
            WATCH_MAX_DELAY + WATCH_QUIET + Duration::from_secs(1),
        )
        .expect("the watcher batch did not reach the host");
    built(host)
}

fn spawn_reader(
    shared: Arc<RwLock<NameTable>>,
    done: Arc<AtomicBool>,
    longest: Arc<AtomicU64>,
) -> thread::JoinHandle<()> {
    thread::spawn(move || {
        while !done.load(Ordering::Acquire) {
            let started = Instant::now();
            let table = shared.read().unwrap();
            longest.fetch_max(started.elapsed().as_micros() as u64, Ordering::Relaxed);
            let _ =
                crate::search::search(&table, &[crate::search::Term::Name("needle")], 8, &|| false);
            thread::sleep(Duration::from_millis(1));
        }
    })
}

struct Gate {
    fs: Arc<FakeFs>,
    entered: Sender<()>,
    release: Mutex<Receiver<()>>,
    first: AtomicBool,
    after_list: bool,
}

impl Gate {
    fn wait(&self) {
        self.entered.send(()).unwrap();
        self.release.lock().unwrap().recv_timeout(WAIT).unwrap();
    }
}

impl Provider for Gate {
    fn id(&self) -> ProviderId {
        self.fs.id()
    }

    fn capabilities(&self) -> Capabilities {
        self.fs.capabilities()
    }

    fn metadata(&self, location: &Location) -> Result<FsEntry, FsError> {
        self.fs.metadata(location)
    }

    fn list(
        &self,
        folder: &Location,
        sink: &mut dyn ListSink,
        cancel: &CancelToken,
    ) -> Result<(), FsError> {
        let gated = self.first.swap(false, Ordering::SeqCst);
        if gated && !self.after_list {
            self.wait();
        }
        let result = self.fs.list(folder, sink, cancel);
        if gated && self.after_list {
            self.wait();
        }
        result
    }

    fn watch_tree(&self, folder: &Location, sink: WatchSink) -> Result<Watch, FsError> {
        self.fs.watch_tree(folder, sink)
    }
}

#[test]
fn loads_the_snapshot_before_rescanning_changes_made_while_closed() {
    let rig = Rig::new();
    rig.saved(&["old.txt", "skip"]);
    rig.fs.add_file("tree/new.txt", 1);
    let (gate, waiting, release) = rig.gate(false);
    let host = rig.start_provider(gate);
    waiting.recv_timeout(WAIT).unwrap();
    let shared = host.table();
    let table = shared.read().unwrap();
    assert_eq!(table.len(), 2);
    assert!(names(&table).contains("old.txt"));
    drop(table);
    drop(shared);
    release.send(()).unwrap();
    assert_eq!(built(&host).entries, 2);
    let found = names(&host.table().read().unwrap());
    assert!(found.contains("new.txt"));
    assert!(!found.contains("old.txt"));
}

#[test]
fn applies_created_and_deleted_files_in_one_watcher_batch() {
    let rig = Rig::new();
    rig.fs.add_file("tree/old.txt", 1);
    let host = rig.start();
    built(&host);
    let status = refresh(&host, || {
        rig.fs.add_file("tree/new.txt", 1);
        rig.fs.remove("tree/old.txt");
    });
    assert_eq!(status.entries, 2);
    assert!(status.errors.is_empty());
    assert_eq!(
        names(&host.table().read().unwrap()),
        HashSet::from(["tree".into(), "new.txt".into()])
    );
    assert_eq!(rig.fs.calls("tree", FakeOp::List), 1);
}

#[test]
fn overflow_rescans_the_root_and_recovers_the_missing_changes() {
    let rig = Rig::new();
    rig.fs.add_file("tree/old.txt", 1);
    let host = rig.start();
    built(&host);
    let status = refresh(&host, || {
        rig.fs.remove("tree/old.txt");
        rig.fs.add_file("tree/deep/new.txt", 1);
        rig.fs.overflow_watchers("tree");
    });
    assert_eq!(status.entries, 3);
    assert_eq!(rig.fs.calls("tree", FakeOp::List), 2);
    assert_eq!(
        names(&host.table().read().unwrap()),
        HashSet::from(["tree".into(), "deep".into(), "new.txt".into()])
    );
}

#[test]
fn saves_only_after_thirty_seconds_without_changes() {
    let rig = Rig::new();
    let host = rig.start();
    built(&host);
    rig.tick(&host, 29_999);
    assert!(!rig.path().exists());
    refresh(&host, || rig.fs.add_file("tree/later.txt", 1));
    rig.tick(&host, 30_000);
    assert!(!rig.path().exists());
    rig.tick(&host, 59_999);
    let (_, table) = file::load(&rig.path()).unwrap();
    assert!(names(&table).contains("later.txt"));
    rig.tick(&host, 90_000);
    assert!(!navo_store::backup_path(&rig.path()).exists());
}

#[test]
fn drop_stops_the_watcher_and_saves_exactly_once() {
    let rig = Rig::new();
    rig.fs.add_file("tree/kept.txt", 1);
    let host = rig.start();
    built(&host);
    assert_eq!(rig.fs.watchers("tree"), 1);
    drop(host);
    assert_eq!(rig.fs.watchers("tree"), 0);
    assert_eq!(file::load(&rig.path()).unwrap().1.len(), 2);
    assert!(!navo_store::backup_path(&rig.path()).exists());
    assert!(Arc::strong_count(&rig.fs) == 1);
}

#[test]
fn excluded_names_never_enter_loaded_walked_or_watched_tables() {
    let rig = Rig::new();
    rig.saved(&["skip", "loaded.txt"]);
    rig.fs.add_file("tree/skip/hidden.txt", 1);
    rig.fs.add_file("tree/kept.txt", 1);
    let host = rig.start();
    built(&host);
    assert!(!names(&host.table().read().unwrap()).contains("skip"));
    assert_eq!(rig.fs.calls("tree/skip", FakeOp::List), 0);
    refresh(&host, || rig.fs.add_file("tree/skip/new.txt", 1));
    assert!(!names(&host.table().read().unwrap()).contains("new.txt"));
    assert_eq!(rig.fs.calls("tree/skip/new.txt", FakeOp::Metadata), 0);
}

fn progress_rescan(rig: &Rig) -> (Host, Sender<()>) {
    rig.saved(&["snapshot.txt"]);
    for index in 0..10_000 {
        rig.fs.add_file(&format!("tree/file-{index}.txt"), 1);
    }
    let (gate, waiting, release) = rig.gate(true);
    let host = rig.start_provider(gate);
    waiting.recv_timeout(WAIT).unwrap();
    let mut revision = host.statuses.revision();
    loop {
        if let Some(status) = host.statuses.latest()
            && status
                .progress
                .is_some_and(|progress| progress.entries >= 10_000)
        {
            assert_eq!(status.entries, 10_000);
            return (host, release);
        }
        let _ = host.statuses.wait(revision, WAIT).unwrap();
        revision = host.statuses.revision();
    }
}

#[test]
fn rescan_progress_keeps_the_loaded_snapshot_searchable() {
    let rig = Rig::new();
    let (host, release) = progress_rescan(&rig);
    let found = names(&host.table().read().unwrap());
    release.send(()).unwrap();
    assert!(found == HashSet::from(["tree".into(), "snapshot.txt".into()]));
    assert_eq!(built(&host).entries, 10_001);
}

#[test]
fn drop_during_rescan_preserves_snapshot_bytes() {
    let rig = Rig::new();
    let (host, release) = progress_rescan(&rig);
    let before = std::fs::read(rig.path()).unwrap();
    let cancel = host.cancel.clone();
    cancel.pause();
    let closing = thread::spawn(move || drop(host));
    cancel.wait_while_paused();
    release.send(()).unwrap();
    closing.join().unwrap();
    assert!(std::fs::read(rig.path()).unwrap() == before);
    assert!(!navo_store::backup_path(&rig.path()).exists());
}

#[test]
fn failed_rescan_preserves_the_live_table_and_snapshot() {
    let rig = Rig::new();
    rig.saved(&["snapshot.txt"]);
    let before = std::fs::read(rig.path()).unwrap();
    rig.fs.fault(
        "tree",
        FakeOp::List,
        1,
        Fault::Fail(FsErrorKind::AccessDenied),
    );
    let host = rig.start();
    assert!(!built(&host).errors.is_empty());
    let found = names(&host.table().read().unwrap());
    rig.tick(&host, 30_000);
    drop(host);
    assert!(found == HashSet::from(["tree".into(), "snapshot.txt".into()]));
    assert!(std::fs::read(rig.path()).unwrap() == before);
}

#[test]
fn an_entry_limit_rescan_keeps_the_old_table() {
    let rig = Rig::new();
    for number in 0..5 {
        rig.fs.add_file(&format!("tree/file-{number}.txt"), 1);
    }
    let host = rig.start_with_limit(10);
    let built = built(&host);
    assert!(built.errors.is_empty());
    assert_eq!(built.entries, 6);
    let status = refresh(&host, || {
        for number in 5..25 {
            rig.fs.add_file(&format!("tree/file-{number}.txt"), 1);
        }
        rig.fs.overflow_watchers("tree");
    });
    assert!(
        status
            .errors
            .iter()
            .any(|error| error.contains("index entry limit reached")),
        "{:?}",
        status.errors
    );
    let expected: HashSet<String> = std::iter::once("tree".to_owned())
        .chain((0..5).map(|number| format!("file-{number}.txt")))
        .collect();
    assert_eq!(names(&host.table().read().unwrap()), expected);
}

#[test]
fn close_after_saving_completed_work_does_not_save_again() {
    let rig = Rig::new();
    let host = rig.start();
    built(&host);
    rig.tick(&host, 30_000);
    let before = std::fs::read(rig.path()).unwrap();
    drop(host);
    assert!(std::fs::read(rig.path()).unwrap() == before);
    assert!(!navo_store::backup_path(&rig.path()).exists());
}

#[test]
fn renaming_a_deep_file_updates_in_place_without_walking_its_parent() {
    let rig = Rig::new();
    rig.fs.add_file("tree/left/deep/old.txt", 1);
    rig.fs.add_file("tree/unrelated/kept.txt", 1);
    let host = rig.start();
    built(&host);
    let status = refresh(&host, || {
        rig.fs
            .rename_entry("tree/left/deep/old.txt", "tree/left/deep/new.txt");
    });
    assert!(status.errors.is_empty());
    let found = names(&host.table().read().unwrap());
    assert!(found.contains("new.txt"));
    assert!(!found.contains("old.txt"));
    assert!(found.contains("kept.txt"));
    assert_eq!(rig.fs.calls("tree", FakeOp::List), 1);
    assert_eq!(rig.fs.calls("tree/left", FakeOp::List), 1);
    assert_eq!(rig.fs.calls("tree/left/deep", FakeOp::List), 1);
    assert_eq!(rig.fs.calls("tree/unrelated", FakeOp::List), 1);
}

#[test]
fn created_folder_with_files_walks_only_itself() {
    let rig = Rig::new();
    rig.fs.add_folder("tree/left/deep");
    rig.fs.add_file("tree/unrelated/kept.txt", 1);
    let host = rig.start();
    built(&host);
    let status = refresh(&host, || {
        rig.fs.add_file("tree/left/deep/created/child.txt", 1);
    });
    assert!(status.errors.is_empty());
    let shared = host.table();
    let table = shared.read().unwrap();
    let paths: HashSet<_> = table
        .iter()
        .filter_map(|(id, _)| table.path_with(id, '/'))
        .collect();
    assert!(paths.contains("tree/left/deep/created/child.txt"));
    assert!(paths.contains("tree/unrelated/kept.txt"));
    assert_eq!(rig.fs.calls("tree", FakeOp::List), 1);
    assert_eq!(rig.fs.calls("tree/left", FakeOp::List), 1);
    assert_eq!(rig.fs.calls("tree/left/deep", FakeOp::List), 1);
    assert_eq!(rig.fs.calls("tree/left/deep/created", FakeOp::List), 1);
    assert_eq!(rig.fs.calls("tree/unrelated", FakeOp::List), 1);
}

#[test]
fn watch_events_during_rescan_are_applied_after_the_swap() {
    let rig = Rig::new();
    let (gate, waiting, release) = rig.gate(true);
    let host = rig.start_provider(gate);
    waiting.recv_timeout(WAIT).unwrap();
    rig.fs.add_file("tree/queued.txt", 1);
    host.sender
        .send(Message::Watch(WatchEvent::Changed(vec![
            WatchChange::Created(ProviderPath::from_text("queued.txt")),
        ])))
        .unwrap();
    release.send(()).unwrap();
    built(&host);
    rig.tick(&host, 0);
    assert!(names(&host.table().read().unwrap()).contains("queued.txt"));
}

#[test]
fn a_refreshed_folder_compacts_after_its_dead_slots_double() {
    let rig = Rig::new();
    rig.fs.add_folder("tree/big");
    let provider = Arc::new(Generated::new(Arc::clone(&rig.fs), 60_000));
    let host = rig.start_provider(provider.clone());
    built(&host);
    for round in 0..2 {
        refresh(&host, || {
            provider.add_folder(&format!("refresh-{round}"));
        });
        refresh(&host, || {
            host.sender
                .send(Message::Watch(WatchEvent::Changed(vec![
                    WatchChange::Created(ProviderPath::from_text("big")),
                ])))
                .unwrap();
        });
    }
    let shared = host.table();
    let table = shared.read().unwrap();
    assert_eq!(table.slots() as usize, table.len());
    let mut expected: HashSet<String> = HashSet::from(["tree".to_owned(), "big".to_owned()]);
    expected.extend((0..60_000).map(|number| format!("file-{number:07}.txt")));
    expected.insert("refresh-0".to_owned());
    expected.insert("refresh-1".to_owned());
    assert_eq!(names(&table), expected);
}

#[test]
#[ignore = "timing"]
#[expect(clippy::print_stdout, reason = "the timing report is the test output")]
fn host_refresh_timing() {
    use crate::heap_probe::Probe;

    const FILES: usize = 1_000_000;
    let rig = Rig::new();
    rig.fs.add_folder("tree/big");
    let provider = Arc::new(Generated::new(Arc::clone(&rig.fs), FILES));
    let host = rig.start_provider_with_limit(provider.clone(), usize::MAX);
    built(&host);

    refresh(&host, || provider.add_folder("refresh-0"));
    let shared = host.table();
    let (before, live) = {
        let table = shared.read().unwrap();
        (table.memory_bytes(), table.len())
    };
    let walked = crate::walker::walk(
        provider.as_ref(),
        &rig.fs.location("tree/big"),
        Limits {
            max_entries: usize::MAX,
            exclude: Vec::new(),
        },
        &CancelToken::new(),
        |_, _| {},
    )
    .unwrap()
    .table
    .memory_bytes();

    let done = Arc::new(AtomicBool::new(false));
    let longest = Arc::new(AtomicU64::new(0));
    let reader = spawn_reader(shared, Arc::clone(&done), Arc::clone(&longest));

    let probe = Probe::start();
    refresh(&host, || provider.add_folder("refresh-1"));
    let measured = probe.read();
    done.store(true, Ordering::Release);
    reader.join().unwrap();

    let peak = before + measured.peak;
    let bound = before + 2 * walked + 48 * live;
    println!(
        "host refresh: max read wait {} ms, peak {} KiB, before {} KiB, walked {} KiB",
        longest.load(Ordering::Relaxed) / 1_000,
        peak >> 10,
        before >> 10,
        walked >> 10
    );
    assert!(peak <= bound, "peak {peak} > bound {bound}");
}

#[test]
#[expect(clippy::print_stdout, reason = "the peak report is the test output")]
fn a_subtree_refresh_peaks_within_two_and_a_half_tables() {
    use crate::heap_probe::Probe;

    const FILES: usize = 60_000;
    let rig = Rig::new();
    rig.fs.add_folder("tree/big");
    let provider = Arc::new(Generated::new(Arc::clone(&rig.fs), FILES).with_batch(512));
    let host = rig.start_provider(provider.clone());
    built(&host);
    refresh(&host, || provider.add_folder("refresh-0"));
    let before = host.table().read().unwrap().memory_bytes();

    let probe = Probe::start();
    let status = refresh(&host, || provider.add_folder("refresh-1"));
    let shared = host.table();
    let table = shared.read().unwrap();
    let refreshed = table.iter().any(|(_, name)| name == "refresh-1");
    assert!(
        refreshed,
        "the refreshed subtree is missing before the peak is measured"
    );
    assert_eq!(status.entries, table.len());
    drop(table);
    drop(shared);
    let peak = before + probe.read().peak;
    println!(
        "subtree refresh: peak {} KiB, before {} KiB, ratio {:.3}",
        peak >> 10,
        before >> 10,
        peak as f64 / before as f64
    );
    assert!(peak <= before * 5 / 2, "peak {peak} > {}", before * 5 / 2);
}

fn paths(table: &NameTable) -> HashSet<String> {
    table
        .iter()
        .filter_map(|(id, _)| table.path_with(id, '/'))
        .collect()
}

#[test]
fn a_refreshed_subtree_keeps_every_nested_path_and_the_unrelated_branch() {
    let rig = Rig::new();
    rig.fs.add_file("tree/big/deep/old.txt", 1);
    rig.fs.add_file("tree/keep/kept.txt", 1);
    let host = rig.start();
    built(&host);
    let status = refresh(&host, || rig.fs.add_folder("tree/big/added"));
    assert!(status.errors.is_empty());
    let shared = host.table();
    let table = shared.read().unwrap();
    assert_eq!(
        paths(&table),
        HashSet::from([
            "tree".to_owned(),
            "tree/big".to_owned(),
            "tree/big/added".to_owned(),
            "tree/big/deep".to_owned(),
            "tree/big/deep/old.txt".to_owned(),
            "tree/keep".to_owned(),
            "tree/keep/kept.txt".to_owned(),
        ])
    );
    assert!(
        table
            .iter()
            .all(|(id, _)| table.path_with(id, '/').is_some())
    );
    assert!(table.valid_structure());
}

#[test]
fn status_updates_without_a_reader_keep_one_value() {
    let rig = Rig::new();
    for index in 0..10_000 {
        rig.fs.add_file(&format!("tree/file-{index}.txt"), 1);
    }
    let host = rig.start();
    rig.tick(&host, 0);
    let status = host.statuses.take().unwrap();
    assert_eq!(status.entries, 10_001);
    assert!(host.statuses.latest().is_none());
}

#[test]
fn ten_thousand_status_updates_keep_only_the_newest() {
    let slot = Latest::default();
    for entries in 0..10_000 {
        slot.publish(HostStatus {
            entries,
            ..HostStatus::default()
        });
    }
    assert_eq!(slot.revision(), 10_000);
    assert_eq!(slot.take().unwrap().entries, 9_999);
    assert!(slot.latest().is_none());
}

/// A provider that counts metadata reads and whether the index lock was held.
struct Counting {
    fs: Arc<FakeFs>,
    table: Mutex<Option<Arc<RwLock<NameTable>>>>,
    calls: AtomicUsize,
    locked: AtomicUsize,
}

impl Counting {
    fn new(fs: Arc<FakeFs>) -> Self {
        Self {
            fs,
            table: Mutex::new(None),
            calls: AtomicUsize::new(0),
            locked: AtomicUsize::new(0),
        }
    }

    fn watch(&self, host: &Host) {
        *self.table.lock().unwrap() = Some(host.table());
    }

    fn reset(&self) {
        self.calls.store(0, Ordering::Relaxed);
        self.locked.store(0, Ordering::Relaxed);
    }
}

impl Provider for Counting {
    fn id(&self) -> ProviderId {
        self.fs.id()
    }

    fn capabilities(&self) -> Capabilities {
        self.fs.capabilities()
    }

    fn list(
        &self,
        folder: &Location,
        sink: &mut dyn ListSink,
        cancel: &CancelToken,
    ) -> Result<(), FsError> {
        self.fs.list(folder, sink, cancel)
    }

    fn metadata(&self, location: &Location) -> Result<FsEntry, FsError> {
        self.calls.fetch_add(1, Ordering::Relaxed);
        if let Some(table) = self.table.lock().unwrap().as_ref()
            && table.try_read().is_err()
        {
            self.locked.fetch_add(1, Ordering::Relaxed);
        }
        self.fs.metadata(location)
    }

    fn watch_tree(&self, folder: &Location, sink: WatchSink) -> Result<Watch, FsError> {
        self.fs.watch_tree(folder, sink)
    }
}

fn file(name: &str) -> FsEntry {
    FsEntry {
        name: ProviderPath::from_text(name),
        kind: EntryKind::File,
        size: 1,
        modified_ms: None,
        attributes: Attributes::default(),
    }
}

/// Live entries at or below `prefix`, computed independently of the index's own DFS.
fn subtree(table: &NameTable, prefix: &str) -> usize {
    table
        .iter()
        .filter(|(id, _)| {
            table.path_with(*id, '/').is_some_and(|path| {
                path == prefix
                    || path
                        .strip_prefix(prefix)
                        .is_some_and(|rest| rest.starts_with('/'))
            })
        })
        .count()
}

#[test]
fn a_two_hundred_file_batch_reads_metadata_before_the_write_lock() {
    const FILES: usize = 20_000;
    const BATCH: usize = 200;
    let rig = Rig::new();
    rig.fs.add_folder("tree/big");
    rig.fs.add_entries(
        "tree/big",
        (0..FILES).map(|index| file(&format!("file-{index:05}.txt"))),
    );
    let provider = Arc::new(Counting::new(Arc::clone(&rig.fs)));
    // Above tree, big, FILES, the new folder and BATCH files, so the merge is allowed.
    let limit = 20_500;
    let host = rig.start_provider_with_limit(provider.clone(), limit);
    provider.watch(&host);
    built(&host);
    provider.reset();
    let status = refresh(&host, || {
        rig.fs.add_folder("tree/big/batch");
        rig.fs.add_entries(
            "tree/big/batch",
            (0..BATCH).map(|index| file(&format!("file-{index:05}.txt"))),
        );
    });
    assert!(status.errors.is_empty(), "{:?}", status.errors);
    assert_eq!(provider.calls.load(Ordering::Relaxed), BATCH + 1);
    assert_eq!(
        provider.locked.load(Ordering::Relaxed),
        0,
        "metadata was read while the index write lock was held"
    );
    let shared = host.table();
    let table = shared.read().unwrap();
    assert_eq!(
        subtree(&table, "tree/big"),
        2 + FILES + BATCH,
        "subtree {}",
        subtree(&table, "tree/big")
    );
}

/// Every clock read moves a second, so each lookup deadline has passed when checked:
/// the removal must still land, through a rescan of its folder outside the lock.
#[test]
fn an_expired_lookup_rescans_the_folder_and_keeps_the_removal() {
    let rig = Rig::new();
    rig.fs.add_folder("tree/docs");
    rig.fs.add_file("tree/docs/gone.txt", 1);
    rig.fs.add_file("tree/docs/kept.txt", 1);
    let (ticks, base) = (Arc::new(AtomicU64::new(0)), rig.base);
    let clock = move || base + Duration::from_secs(ticks.fetch_add(1, Ordering::SeqCst));
    let host = Host::start_with_clock(rig.options(rig.fs.clone()), Arc::new(clock)).unwrap();
    built(&host);
    let lists = rig.fs.calls("tree/docs", FakeOp::List);
    let status = refresh(&host, || rig.fs.remove("tree/docs/gone.txt"));
    assert!(status.errors.is_empty(), "{:?}", status.errors);
    let found = names(&host.table().read().unwrap());
    assert!(
        !found.contains("gone.txt") && found.contains("kept.txt"),
        "{found:?}"
    );
    assert!(
        rig.fs.calls("tree/docs", FakeOp::List) > lists,
        "the expired removal was not reconciled by a folder rescan"
    );
}

#[test]
fn subfolder_access_denied_commits_walked_tree_and_does_not_loop_on_watch_events() {
    let rig = Rig::new();
    rig.fs.add_file("tree/ok/a.txt", 1);
    rig.fs.add_file("tree/denied/secret.txt", 1);
    for call in 1..=5 {
        rig.fs.fault(
            "tree/denied",
            FakeOp::List,
            call,
            Fault::Fail(FsErrorKind::AccessDenied),
        );
    }
    let host = rig.start();
    let initial = built(&host);
    assert!(
        initial.entries >= 4,
        "walked entries should be committed despite denied subfolder: {initial:?}"
    );
    let found = names(&host.table().read().unwrap());
    assert!(found.contains("a.txt"), "{found:?}");
    assert_eq!(rig.fs.calls("tree", FakeOp::List), 1);

    let after = refresh(&host, || rig.fs.add_file("tree/ok/b.txt", 1));
    assert!(
        names(&host.table().read().unwrap()).contains("b.txt"),
        "{after:?}"
    );
    assert_eq!(
        rig.fs.calls("tree", FakeOp::List),
        1,
        "watch event in readable folder must not trigger full-root rescan loop"
    );
}

#[test]
fn watch_event_in_missing_nested_subfolder_rescans_nearest_ancestor_not_root() {
    let rig = Rig::new();
    rig.fs.add_file("tree/temp/existing.txt", 1);
    rig.fs.add_file("tree/other/kept.txt", 1);
    let host = rig.start();
    built(&host);
    assert_eq!(rig.fs.calls("tree", FakeOp::List), 1);

    // Emit a single watch event for a deep nested file whose intermediate folders are not in the table.
    let status = refresh(&host, || {
        let fs_without_watch = rig.fs.clone();
        fs_without_watch.add_file("tree/temp/ephemeral/deep/new.tmp", 1);
        host.sender
            .send(Message::Watch(WatchEvent::Changed(vec![
                WatchChange::Created(ProviderPath::from_text("temp/ephemeral/deep/new.tmp")),
            ])))
            .unwrap();
    });
    assert!(status.errors.is_empty(), "{:?}", status.errors);
    assert_eq!(
        rig.fs.calls("tree", FakeOp::List),
        1,
        "missing nested subfolder must climb to tree/temp, not rescan the entire root"
    );
    assert_eq!(rig.fs.calls("tree/other", FakeOp::List), 1);
    assert!(rig.fs.calls("tree/temp", FakeOp::List) >= 2);
    assert!(names(&host.table().read().unwrap()).contains("new.tmp"));
}

#[test]
fn queued_overflows_coalesce_into_one_root_scan() {
    let rig = Rig::new();
    rig.fs.add_file("tree/a.txt", 1);
    let (gate, waiting, release) = rig.gate(true);
    let host = rig.start_provider(gate);
    waiting.recv_timeout(WAIT).unwrap();
    for _ in 0..5 {
        host.sender
            .send(Message::Watch(WatchEvent::Overflow))
            .unwrap();
    }
    release.send(()).unwrap();
    built(&host);
    assert_eq!(
        rig.fs.calls("tree", FakeOp::List),
        2,
        "five queued overflows must coalesce into one rescan"
    );
}

#[test]
fn modified_event_on_indexed_folder_with_unchanged_flags_triggers_zero_rescans() {
    let rig = Rig::new();
    rig.fs.add_file("tree/sub/a.txt", 1);
    rig.fs.add_file("tree/other/b.txt", 1);
    let host = rig.start();
    built(&host);
    assert_eq!(rig.fs.calls("tree", FakeOp::List), 1);
    assert_eq!(rig.fs.calls("tree/sub", FakeOp::List), 1);

    let status = refresh(&host, || {
        host.sender
            .send(Message::Watch(WatchEvent::Changed(vec![
                WatchChange::Modified(ProviderPath::from_text("sub")),
            ])))
            .unwrap();
    });
    assert!(status.errors.is_empty(), "{:?}", status.errors);
    assert_eq!(
        rig.fs.calls("tree", FakeOp::List),
        1,
        "folder Modified with unchanged flags must not rescan parent"
    );
    assert_eq!(
        rig.fs.calls("tree/sub", FakeOp::List),
        1,
        "folder Modified with unchanged flags must not rescan folder"
    );
}

#[test]
fn plain_file_rename_updates_in_place_without_rescan_while_folder_rename_updates_subtree() {
    let rig = Rig::new();
    rig.fs.add_file("tree/left/deep/old.txt", 1);
    rig.fs.add_file("tree/left/folder/inside.txt", 1);
    rig.fs.add_file("tree/unrelated/kept.txt", 1);
    let host = rig.start();
    built(&host);

    let status = refresh(&host, || {
        rig.fs
            .rename_entry("tree/left/deep/old.txt", "tree/left/deep/new.txt");
    });
    assert!(status.errors.is_empty(), "{:?}", status.errors);
    let found = names(&host.table().read().unwrap());
    assert!(found.contains("new.txt") && !found.contains("old.txt"));
    assert_eq!(
        rig.fs.calls("tree/left/deep", FakeOp::List),
        1,
        "plain file rename must update in-place without rescanning its parent"
    );
    assert_eq!(rig.fs.calls("tree", FakeOp::List), 1);

    let status = refresh(&host, || {
        rig.fs.rename_entry("tree/left/folder", "tree/left/moved");
    });
    assert!(status.errors.is_empty(), "{:?}", status.errors);
    let table = host.table();
    let table = table.read().unwrap();
    let indexed = paths(&table);
    assert!(
        indexed.contains("tree/left/moved/inside.txt"),
        "{indexed:?}"
    );
    assert!(
        !indexed.contains("tree/left/folder/inside.txt"),
        "{indexed:?}"
    );
}

#[test]
fn excluded_navo_data_dir_is_skipped_on_walk_and_watch_case_insensitively_on_windows() {
    let rig = Rig::new();
    rig.fs
        .add_file("tree/AppData/Local/Navo/index/walk.index", 1);
    rig.fs.add_file("tree/AppData/Local/Other/keep.txt", 1);
    let mut options = rig.options(rig.fs.clone());
    options.limits.exclude.push(
        rig.fs
            .location("tree/AppData/Local/Navo")
            .as_str()
            .to_owned(),
    );
    let (now, base) = (Arc::clone(&rig.now), rig.base);
    let host = Host::start_with_clock(
        options,
        Arc::new(move || base + Duration::from_millis(now.load(Ordering::SeqCst))),
    )
    .unwrap();
    built(&host);
    assert_eq!(rig.fs.calls("tree/AppData/Local/Navo", FakeOp::List), 0);
    assert!(!names(&host.table().read().unwrap()).contains("walk.index"));

    let status = refresh(&host, || {
        rig.fs.add_file("tree/AppData/Local/Navo/logs/navo.log", 1);
        rig.fs.rename_entry(
            "tree/AppData/Local/Navo/index/walk.index",
            "tree/AppData/Local/Navo/index/walk.index.new",
        );
    });
    assert!(status.errors.is_empty(), "{:?}", status.errors);
    assert_eq!(rig.fs.calls("tree", FakeOp::List), 1);
    assert_eq!(rig.fs.calls("tree/AppData/Local", FakeOp::List), 1);
    assert_eq!(rig.fs.calls("tree/AppData/Local/Navo", FakeOp::List), 0);
    assert_eq!(
        rig.fs
            .calls("tree/AppData/Local/Navo/logs/navo.log", FakeOp::Metadata),
        0
    );

    // Windows paths must also exclude case-insensitively regardless of host OS.
    let win_root = Location::new(r"C:\Users\admin").unwrap();
    let win_navo = Location::new(r"c:\users\ADMIN\appdata\local\navo").unwrap();
    let exclude = vec![r"C:\Users\admin\AppData\Local\Navo".to_owned()];
    let exclusions = Exclusions::compile(&exclude, win_root.folds_case());
    let worker = Worker {
        status: HostStatus::default(),
        slot: JobSlot {
            volume: volume_of(&win_root),
            priority: Priority::Idle,
            owner: rig.queue.owner().id(),
        },
        options: HostOptions {
            provider: rig.fs.clone(),
            queue: Arc::clone(&rig.queue),
            root: win_root,
            snapshot: rig.path(),
            limits: Limits {
                max_entries: 100_000,
                exclude,
            },
        },
        exclusions,
        clock: Arc::new(Instant::now),
        events: mpsc::channel().1,
        statuses: Arc::new(Latest::default()),
        table: Arc::new(RwLock::new(NameTable::new())),
        cancel: CancelToken::new(),
        dirty: None,
        rescan: Vec::new(),
        retrying: false,
    };
    assert!(
        worker.excluded(&win_navo, "navo"),
        "Windows exclusion must match case-insensitively"
    );
    assert!(
        worker
            .resolve(&ProviderPath::from_text(
                r"appdata\local\navo\index\walk.index"
            ))
            .is_none(),
        "Windows watcher path inside excluded StoreDirs::data must resolve to None"
    );
}
