//! Deterministic Seeded Fault-Injection Simulation Testing (DST) for Navo's file-operation and
//! rollback/undo engine (`plan` -> `run_job` / `run_rename` -> `clean_up` -> `roll_back`).
//!
//! Runs thousands of `u64`-seeded crash, I/O error, sharing-violation, concurrent-modification,
//! source-deletion, case-folding, and nested-directory scenarios with zero sleeps and asserts on
//! every seed that zero bytes of pre-existing or externally modified user data are ever lost.

use std::collections::{BTreeMap, HashMap};
use std::ops::ControlFlow;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};

use navo_core::rename::check::{Existing, ExistingName, Fold, Row};
use navo_core::rename::plan_batch;
use navo_core::{
    ConflictPolicy, ExistingItem, FsError, FsErrorKind, ItemKind, Location, OpKind, OperationPlan,
    PlanRequest, ProviderId, ProviderPath, ScannedItem, plan,
};

use super::{FakeFs, FakeOp, Fault};
use crate::job::{
    FileStamp, HELD_PREFIX, HeldFile, JobContext, JobLog, JobOutcome, Journaled, KeptCopy,
    KeptSource, PlacedFile, RenameOutcome, StepOutcome, TEMP_SUFFIX, clean_up, release_held,
    roll_back, run_job, run_rename, unmarked_removals,
};
use crate::{
    Attributes, CancelToken, Capabilities, CopiedSource, CopyControl, EntryBatch, EntryKind,
    FileIdentity, FsEntry, GitPauseGuard, ListSink, MoveCopy, MoveProof, OwnedCopy, Provider,
    ProviderOps, UnixAccess, Watch, WatchSink,
};

/// Fast, portable SplitMix64 PRNG for deterministic seeded DST.
#[derive(Clone, Copy)]
struct Rng(u64);

impl Rng {
    fn new(seed: u64) -> Self {
        Self(seed.wrapping_add(0x9E37_79B9_7F4A_7C15))
    }

    fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    fn range(&mut self, upper: usize) -> usize {
        if upper <= 1 {
            return 0;
        }
        (self.next_u64() as usize) % upper
    }

    fn chance(&mut self, num: u64, den: u64) -> bool {
        (self.next_u64() % den) < num
    }

    fn pick<'a, T>(&mut self, items: &'a [T]) -> &'a T {
        &items[self.range(items.len())]
    }
}

/// Unique deterministic content signature for a virtual file in `FakeFs`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct FileSig {
    size: u64,
    modified_ms: Option<i64>,
    hash: [u8; 32],
}

fn make_hash(tag: u64, salt: u64) -> [u8; 32] {
    let mut out = [0_u8; 32];
    let mut rng = Rng::new(tag ^ salt.rotate_left(17));
    for chunk in out.as_chunks_mut::<8>().0 {
        *chunk = rng.next_u64().to_le_bytes();
    }
    out
}

fn add_tracked_file(fs: &FakeFs, path: &str, sig: FileSig) {
    let (folder, name) = path.rsplit_once('/').unwrap_or(("", path));
    fs.add_entry(
        folder,
        FsEntry {
            name: ProviderPath::from_text(name),
            kind: EntryKind::File,
            size: sig.size,
            modified_ms: sig.modified_ms,
            attributes: Attributes::default(),
        },
    );
    fs.set_hash(path, sig.hash);
}

fn list_children(fs: &FakeFs, path: &str) -> Vec<FsEntry> {
    let mut entries = Vec::new();
    let mut sink = |batch: EntryBatch| {
        entries.extend(batch.entries);
        ControlFlow::Continue(())
    };
    let _ = fs.list(&fs.location(path), &mut sink, &CancelToken::new());
    entries
}

fn join_path(folder: &str, name: &str) -> String {
    if folder.is_empty() {
        name.to_owned()
    } else {
        format!("{folder}/{name}")
    }
}

fn walk_tree(fs: &FakeFs, root: &str, out: &mut Vec<(String, EntryKind, FileSig)>) {
    let cancel = CancelToken::new();
    for entry in list_children(fs, root) {
        let path = join_path(root, &entry.name.to_text());
        let hash = if entry.kind == EntryKind::File {
            fs.content_hash(&fs.location(&path), &cancel)
                .unwrap_or_default()
        } else {
            [0_u8; 32]
        };
        out.push((
            path.clone(),
            entry.kind,
            FileSig {
                size: entry.size,
                modified_ms: entry.modified_ms,
                hash,
            },
        ));
        if entry.kind == EntryKind::Folder {
            walk_tree(fs, &path, out);
        }
    }
}

fn snapshot_files(fs: &FakeFs) -> BTreeMap<String, FileSig> {
    let mut all = Vec::new();
    walk_tree(fs, "", &mut all);
    all.into_iter()
        .filter(|(_, kind, _)| *kind == EntryKind::File)
        .map(|(path, _, sig)| (path, sig))
        .collect()
}

fn snapshot_all_paths(fs: &FakeFs) -> Vec<(String, EntryKind)> {
    let mut all = Vec::new();
    walk_tree(fs, "", &mut all);
    all.into_iter()
        .map(|(path, kind, _)| (path, kind))
        .collect()
}

fn stray_artifacts(fs: &FakeFs) -> Vec<String> {
    snapshot_all_paths(fs)
        .into_iter()
        .map(|(path, _)| path)
        .filter(|path| path.ends_with(TEMP_SUFFIX) || path.contains(HELD_PREFIX))
        .collect()
}

/// Fault schedule injected at numbered mutating syscalls by [`FaultyFs`].
#[derive(Clone, Copy, Debug)]
enum FaultSchedule {
    None,
    FailAt {
        step: u64,
        kind: FsErrorKind,
        partial_bytes: Option<u64>,
        persistent: bool,
    },
    TransientBurst {
        start_step: u64,
        count: u64,
        kind: FsErrorKind,
        copy_only: bool,
    },
}

/// Syscall-counting deterministic fault-injecting wrapper over [`FakeFs`].
struct FaultyFs<'a> {
    fs: &'a FakeFs,
    schedule: FaultSchedule,
    syscalls: AtomicU64,
    dead: AtomicBool,
}

impl<'a> FaultyFs<'a> {
    fn new(fs: &'a FakeFs, schedule: FaultSchedule) -> Self {
        Self {
            fs,
            schedule,
            syscalls: AtomicU64::new(0),
            dead: AtomicBool::new(false),
        }
    }

    fn syscall_count(&self) -> u64 {
        self.syscalls.load(Ordering::SeqCst)
    }

    fn fault_err(kind: FsErrorKind, location: &Location) -> FsError {
        FsError {
            location: Some(location.clone()),
            ..FsError::new(kind)
        }
    }

    fn check_alive(&self, location: &Location) -> Result<(), FsError> {
        if self.dead.load(Ordering::SeqCst) {
            return Err(Self::fault_err(FsErrorKind::DiskFull, location));
        }
        Ok(())
    }

    fn next_syscall(
        &self,
        location: &Location,
        is_copy: bool,
    ) -> Result<Option<(FsErrorKind, u64)>, FsError> {
        self.check_alive(location)?;
        let n = self.syscalls.fetch_add(1, Ordering::SeqCst) + 1;
        match self.schedule {
            FaultSchedule::None => Ok(None),
            FaultSchedule::FailAt {
                step,
                kind,
                partial_bytes,
                persistent,
            } if n == step => {
                if persistent {
                    self.dead.store(true, Ordering::SeqCst);
                }
                if is_copy && let Some(bytes) = partial_bytes {
                    return Ok(Some((kind, bytes)));
                }
                Err(Self::fault_err(kind, location))
            }
            FaultSchedule::TransientBurst {
                start_step,
                count,
                kind,
                copy_only,
            } if n >= start_step && n < start_step.saturating_add(count) => {
                if copy_only && !is_copy {
                    return Ok(None);
                }
                Err(Self::fault_err(kind, location))
            }
            _ => Ok(None),
        }
    }

    fn inject_partial_copy(&self, source: &Location, kind: FsErrorKind, bytes: u64) {
        let raw = source.path().to_text();
        let path = raw.trim_start_matches('/');
        let next_call = self.fs.calls(path, FakeOp::Copy) + 1;
        self.fs.fault(
            path,
            FakeOp::Copy,
            next_call,
            Fault::FailAfterBytes { kind, bytes },
        );
    }
}

impl Provider for FaultyFs<'_> {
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
        self.check_alive(folder)?;
        self.fs.list(folder, sink, cancel)
    }

    fn metadata(&self, location: &Location) -> Result<FsEntry, FsError> {
        self.check_alive(location)?;
        self.fs.metadata(location)
    }

    fn watch(&self, folder: &Location, sink: WatchSink) -> Result<Watch, FsError> {
        self.fs.watch(folder, sink)
    }
}

impl ProviderOps for FaultyFs<'_> {
    fn wait_to_retry(&self, delay: Duration, cancel: &CancelToken) -> bool {
        self.fs.wait_to_retry(delay, cancel)
    }

    fn now(&self) -> Instant {
        self.fs.now()
    }

    fn copied_source_at(&self, location: &Location) -> Result<Option<CopiedSource>, FsError> {
        self.check_alive(location)?;
        self.fs.copied_source_at(location)
    }

    fn pause_git(&self, location: &Location) -> Result<Option<GitPauseGuard>, FsError> {
        self.fs.pause_git(location)
    }

    fn available_space(&self, location: &Location) -> Result<Option<u64>, FsError> {
        self.fs.available_space(location)
    }

    fn supports_atomic_rename(&self) -> bool {
        self.fs.supports_atomic_rename()
    }

    fn rename_atomic(&self, source: &Location, target: &Location) -> Result<(), FsError> {
        let _ = self.next_syscall(source, false)?;
        self.fs.rename_atomic(source, target)
    }

    fn mount_identity(&self, location: &Location) -> Result<Option<u64>, FsError> {
        self.check_alive(location)?;
        self.fs.mount_identity(location)
    }

    fn file_identity(&self, location: &Location) -> Result<Option<FileIdentity>, FsError> {
        self.check_alive(location)?;
        self.fs.file_identity(location)
    }

    fn hide_retained(&self, location: &Location, identity: FileIdentity) -> Result<(), FsError> {
        let _ = self.next_syscall(location, false)?;
        self.fs.hide_retained(location, identity)
    }

    fn unix_access(&self, location: &Location) -> Result<Option<UnixAccess>, FsError> {
        self.fs.unix_access(location)
    }

    fn restrict_to_owner(&self, location: &Location) -> Result<(), FsError> {
        self.fs.restrict_to_owner(location)
    }

    fn owned_by_current_user(&self, location: &Location) -> Result<Option<bool>, FsError> {
        self.fs.owned_by_current_user(location)
    }

    fn create_folder(&self, location: &Location) -> Result<(), FsError> {
        let _ = self.next_syscall(location, false)?;
        self.fs.create_folder(location)
    }

    fn create_file(&self, location: &Location) -> Result<(), FsError> {
        let _ = self.next_syscall(location, false)?;
        self.fs.create_file(location)
    }

    fn copy_file(
        &self,
        source: &Location,
        target: &Location,
        progress: &mut dyn FnMut(u64),
        cancel: &CancelToken,
    ) -> Result<u64, FsError> {
        if let Some((kind, bytes)) = self.next_syscall(source, true)? {
            self.inject_partial_copy(source, kind, bytes);
        }
        self.fs.copy_file(source, target, progress, cancel)
    }

    fn copy_file_owned(
        &self,
        request: OwnedCopy<'_>,
        control: CopyControl<'_>,
    ) -> Result<u64, FsError> {
        if let Some((kind, bytes)) = self.next_syscall(request.source, true)? {
            self.inject_partial_copy(request.source, kind, bytes);
        }
        self.fs.copy_file_owned(request, control)
    }

    fn copy_moved_file(
        &self,
        request: MoveCopy<'_>,
        control: CopyControl<'_>,
    ) -> Result<(u64, Option<CopiedSource>), FsError> {
        if let Some((kind, bytes)) = self.next_syscall(request.source, true)? {
            self.inject_partial_copy(request.source, kind, bytes);
        }
        self.fs.copy_moved_file(request, control)
    }

    fn rename(&self, source: &Location, target: &Location) -> Result<(), FsError> {
        let _ = self.next_syscall(source, false)?;
        self.fs.rename(source, target)
    }

    fn replace(&self, source: &Location, target: &Location) -> Result<(), FsError> {
        let _ = self.next_syscall(source, false)?;
        self.fs.replace(source, target)
    }

    fn remove_file(&self, location: &Location) -> Result<(), FsError> {
        let _ = self.next_syscall(location, false)?;
        self.fs.remove_file(location)
    }

    fn remove_link(&self, location: &Location) -> Result<(), FsError> {
        let _ = self.next_syscall(location, false)?;
        self.fs.remove_link(location)
    }

    fn remove_empty_folder(&self, location: &Location) -> Result<(), FsError> {
        let _ = self.next_syscall(location, false)?;
        self.fs.remove_empty_folder(location)
    }

    fn make_link(&self, target_of: &Location, at: &Location) -> Result<(), FsError> {
        let _ = self.next_syscall(at, false)?;
        self.fs.make_link(target_of, at)
    }

    fn link_target(&self, at: &Location) -> Result<Option<Location>, FsError> {
        ProviderOps::link_target(self.fs, at)
    }

    fn canonical(&self, location: &Location) -> Result<Option<Location>, FsError> {
        self.fs.canonical(location)
    }

    fn volume_serial(&self, location: &Location) -> Result<Option<u64>, FsError> {
        self.fs.volume_serial(location)
    }

    fn flush(&self, location: &Location) -> Result<(), FsError> {
        let _ = self.next_syscall(location, false)?;
        self.fs.flush(location)
    }

    fn content_hash(&self, location: &Location, cancel: &CancelToken) -> Result<[u8; 32], FsError> {
        self.check_alive(location)?;
        self.fs.content_hash(location, cancel)
    }

    fn recycle(&self, location: &Location) -> Result<(), FsError> {
        let _ = self.next_syscall(location, false)?;
        self.fs.recycle(location)
    }
}

/// Complete in-memory [`JobLog`] capturing every durability/rollback record emitted by Navo's engine.
#[derive(Default)]
struct DstLog {
    done: Vec<u32>,
    undone: Vec<(u32, StepOutcome)>,
    held: Vec<HeldFile>,
    placed: Vec<PlacedFile>,
    rename_ids: HashMap<u32, FileIdentity>,
    rename_stamps: HashMap<u32, FileStamp>,
    beside: Vec<(Location, Location)>,
    kept_sources: Vec<KeptSource>,
    kept_copies: Vec<KeptCopy>,
}

impl JobLog for DstLog {
    fn prepare_rename(&mut self, seq: u32, identity: FileIdentity) -> Result<(), FsError> {
        self.rename_ids.insert(seq, identity);
        Ok(())
    }

    fn rename_identity(&self, seq: u32) -> Result<Option<FileIdentity>, FsError> {
        Ok(self.rename_ids.get(&seq).copied())
    }

    fn prepare_move(&mut self, seq: u32, proof: MoveProof) -> Result<(), FsError> {
        self.rename_ids.insert(seq, proof.identity());
        if let Some(stamp) = proof.stamp() {
            self.rename_stamps.insert(seq, stamp);
        }
        Ok(())
    }

    fn rename_stamp(&self, seq: u32) -> Result<Option<FileStamp>, FsError> {
        Ok(self.rename_stamps.get(&seq).copied())
    }

    fn step(&mut self, seq: u32, outcome: StepOutcome) -> Result<(), FsError> {
        if outcome == StepOutcome::Done {
            self.done.push(seq);
        }
        Ok(())
    }

    fn undone(&mut self, seq: u32, outcome: StepOutcome) -> Result<(), FsError> {
        self.undone.push((seq, outcome));
        Ok(())
    }

    fn journal_held(&mut self, held: &HeldFile) -> Result<bool, FsError> {
        self.held.push(held.clone());
        Ok(true)
    }

    fn journal_placed(&mut self, placed: &PlacedFile) -> Result<(), FsError> {
        self.placed.push(placed.clone());
        Ok(())
    }

    fn kept_beside(&mut self, held: &HeldFile, beside: &Location) {
        self.beside.push((held.original.clone(), beside.clone()));
    }

    fn kept_source(&mut self, kept: &KeptSource) {
        self.kept_sources.push(kept.clone());
    }

    fn kept_copy(&mut self, kept: &KeptCopy) {
        self.kept_copies.push(kept.clone());
    }
}

fn item_kind(kind: EntryKind) -> ItemKind {
    match kind {
        EntryKind::File => ItemKind::File,
        EntryKind::Folder => ItemKind::Folder,
        EntryKind::Link => ItemKind::Link,
    }
}

fn scan_item(fs: &FakeFs, path: &str, depth: u32, out: &mut Vec<ScannedItem>) {
    let entry = fs.metadata(&fs.location(path)).unwrap();
    out.push(ScannedItem {
        location: fs.location(path),
        depth,
        kind: item_kind(entry.kind),
        size: entry.size,
        modified_ms: entry.modified_ms,
    });
    if entry.kind == EntryKind::Folder {
        for child in list_children(fs, path) {
            scan_item(fs, &join_path(path, &child.name.to_text()), depth + 1, out);
        }
    }
}

fn build_plan(
    fs: &FakeFs,
    kind: OpKind,
    sources: &[String],
    target: &str,
    policy: ConflictPolicy,
    same_volume: bool,
) -> OperationPlan {
    let mut items = Vec::new();
    for source in sources {
        scan_item(fs, source, 0, &mut items);
    }
    let mut existing_raw = Vec::new();
    walk_tree(fs, target, &mut existing_raw);
    let existing: Vec<ExistingItem> = existing_raw
        .into_iter()
        .map(|(path, entry_kind, sig)| ExistingItem {
            location: fs.location(&path),
            kind: item_kind(entry_kind),
            size: sig.size,
            modified_ms: sig.modified_ms,
        })
        .collect();
    plan(&PlanRequest {
        kind,
        items,
        target: Some(fs.location(target)),
        existing,
        policy,
        same_volume,
        protected: Vec::new(),
    })
}

fn run_with_log(ops: &dyn ProviderOps, plan: &OperationPlan, log: &mut DstLog) -> JobOutcome {
    let cancel = CancelToken::new();
    let mut progress = |_: &crate::job::Progress| {};
    let mut ctx = JobContext {
        ops,
        log,
        cancel: &cancel,
        progress: &mut progress,
    };
    run_job(plan, &[], &mut ctx)
}

fn recover_and_rollback(fs: &FakeFs, plan: &OperationPlan, log: &mut DstLog) -> JobOutcome {
    let _ = clean_up(plan, &log.done, fs);
    let pending: Vec<u32> = (0_u32..plan.steps.len() as u32)
        .filter(|seq| !log.done.contains(seq))
        .collect();
    let unmarked = unmarked_removals(plan, pending);
    let done = log.done.clone();
    let held = log.held.clone();
    let placed = log.placed.clone();
    let job = Journaled {
        plan,
        done: &done,
        held: &held,
        placed: &placed,
        held_unreadable: false,
        unsure: None,
        unmarked_removals: Some(unmarked),
    };
    let cancel = CancelToken::new();
    let mut progress = |_: &crate::job::Progress| {};
    let mut ctx = JobContext {
        ops: fs,
        log,
        cancel: &cancel,
        progress: &mut progress,
    };
    let outcome = roll_back(&job, &mut ctx);
    let _ = release_held(&held, fs);
    outcome
}

/// Generated DST workspace fixture with tracked pre-existing source and destination signatures.
struct SeededWorld {
    fs: FakeFs,
    sources: Vec<String>,
    src_files: BTreeMap<String, FileSig>,
    dst_files: BTreeMap<String, FileSig>,
}

fn build_seeded_world(seed: u64, case_insensitive: bool) -> SeededWorld {
    let mut rng = Rng::new(seed);
    let fs = if case_insensitive {
        FakeFs::new().case_insensitive()
    } else {
        FakeFs::new()
    };
    fs.add_folder("src");
    fs.add_folder("dst");

    let mut src_files = BTreeMap::new();
    let mut dst_files = BTreeMap::new();
    let mut sources = Vec::new();
    let mut next_id = 1_u64;

    // Pre-existing sentinel in dst that is never part of the plan and must remain untouched.
    let sentinel_sig = FileSig {
        size: 137 + (rng.next_u64() % 4_096),
        modified_ms: Some(1_000),
        hash: make_hash(seed, next_id),
    };
    next_id += 1;
    add_tracked_file(&fs, "dst/sentinel.txt", sentinel_sig);
    dst_files.insert("dst/sentinel.txt".to_owned(), sentinel_sig);

    let root_count = 1 + rng.range(3);
    for idx in 0..root_count {
        let name = format!("f{idx}.txt");
        let src_path = format!("src/{name}");
        let sig = FileSig {
            size: 1_024 + (rng.next_u64() % 14_000),
            modified_ms: Some(2_000 + (idx as i64) * 10),
            hash: make_hash(seed, next_id),
        };
        next_id += 1;
        add_tracked_file(&fs, &src_path, sig);
        src_files.insert(src_path.clone(), sig);
        sources.push(src_path);

        if rng.chance(1, 2) {
            let dst_name = if case_insensitive && rng.chance(1, 2) {
                name.to_uppercase()
            } else {
                name
            };
            let dst_path = format!("dst/{dst_name}");
            let old_sig = FileSig {
                size: 512 + (rng.next_u64() % 2_048),
                modified_ms: Some(1_500 + (idx as i64) * 10),
                hash: make_hash(seed, next_id),
            };
            next_id += 1;
            add_tracked_file(&fs, &dst_path, old_sig);
            dst_files.insert(dst_path, old_sig);
        }
    }

    if rng.chance(2, 3) {
        fs.add_folder("src/sub");
        let nested_count = 1 + rng.range(2);
        for idx in 0..nested_count {
            let rel = if idx == 0 {
                format!("sub/n{idx}.bin")
            } else {
                format!("sub/deep/n{idx}.bin")
            };
            let src_path = format!("src/{rel}");
            let sig = FileSig {
                size: 2_048 + (rng.next_u64() % 12_000),
                modified_ms: Some(3_000 + (idx as i64) * 10),
                hash: make_hash(seed, next_id),
            };
            next_id += 1;
            add_tracked_file(&fs, &src_path, sig);
            src_files.insert(src_path, sig);
        }
        sources.push("src/sub".to_owned());
    }

    SeededWorld {
        fs,
        sources,
        src_files,
        dst_files,
    }
}

fn contains_sig(files: &BTreeMap<String, FileSig>, expected: FileSig) -> bool {
    files.values().any(|sig| *sig == expected)
}

fn assert_zero_data_loss(
    seed: u64,
    label: &str,
    world: &SeededWorld,
    after: &BTreeMap<String, FileSig>,
) {
    assert_eq!(
        after.get("dst/sentinel.txt"),
        world.dst_files.get("dst/sentinel.txt"),
        "seed={seed} ({label}): untouched dst/sentinel.txt was altered or lost"
    );
    for (dst_path, old_sig) in &world.dst_files {
        assert!(
            contains_sig(after, *old_sig),
            "seed={seed} ({label}): pre-existing dst file {dst_path} lost! after={after:?}"
        );
    }
    for (src_path, src_sig) in &world.src_files {
        assert!(
            contains_sig(after, *src_sig),
            "seed={seed} ({label}): pre-existing src file {src_path} lost! after={after:?}"
        );
    }
}

fn assert_clean_artifacts(seed: u64, label: &str, fs: &FakeFs) {
    let stray = stray_artifacts(fs);
    assert!(
        stray.is_empty(),
        "seed={seed} ({label}): stray temp/held artifacts after rollback: {stray:?}"
    );
}

fn run_single_sweep_step(
    seed: u64,
    step: u64,
    kind: OpKind,
    same_volume: bool,
    policy: ConflictPolicy,
    rng: &mut Rng,
) {
    let fault_kinds = [
        FsErrorKind::DiskFull,
        FsErrorKind::Unknown,
        FsErrorKind::AccessDenied,
    ];
    let world = build_seeded_world(seed, false);
    let plan = build_plan(&world.fs, kind, &world.sources, "dst", policy, same_volume);
    let faulty = FaultyFs::new(
        &world.fs,
        FaultSchedule::FailAt {
            step,
            kind: *rng.pick(&fault_kinds),
            partial_bytes: rng.chance(1, 2).then_some(4_096),
            persistent: rng.chance(2, 3),
        },
    );
    let mut log = DstLog::default();
    let _ = run_with_log(&faulty, &plan, &mut log);
    let undo_outcome = recover_and_rollback(&world.fs, &plan, &mut log);
    assert_eq!(
        undo_outcome,
        JobOutcome::Done,
        "seed={seed} step={step} kind={kind:?} same_vol={same_volume}"
    );

    let after = snapshot_files(&world.fs);
    assert_zero_data_loss(seed, "enospc_io_sweep", &world, &after);
    assert_clean_artifacts(seed, "enospc_io_sweep", &world.fs);
    if kind == OpKind::Copy {
        let mut expected = world.src_files;
        expected.extend(world.dst_files);
        assert_eq!(
            after, expected,
            "seed={seed} step={step}: copy rollback left unexpected files"
        );
    }
}

#[test]
fn dst_enospc_and_io_fault_sweep_copy_and_move() {
    let policies = [
        ConflictPolicy::OverwriteAll,
        ConflictPolicy::Rename,
        ConflictPolicy::Skip,
    ];
    let mut executed_scenarios = 0_usize;

    for seed in 0_u64..180 {
        let mut rng = Rng::new(seed ^ 0xA11C_E001);
        let kind = if rng.chance(1, 2) {
            OpKind::Copy
        } else {
            OpKind::Move
        };
        let same_volume = kind == OpKind::Move && rng.chance(1, 2);
        let policy = rng.pick(&policies).clone();

        let probe_world = build_seeded_world(seed, false);
        let probe_plan = build_plan(
            &probe_world.fs,
            kind,
            &probe_world.sources,
            "dst",
            policy.clone(),
            same_volume,
        );
        let probe_fs = FaultyFs::new(&probe_world.fs, FaultSchedule::None);
        let mut probe_log = DstLog::default();
        let _ = run_with_log(&probe_fs, &probe_plan, &mut probe_log);
        let total_syscalls = probe_fs.syscall_count().max(1);

        let step_stride = (total_syscalls / 12).max(1);
        let mut step = 1_u64;
        while step <= total_syscalls {
            run_single_sweep_step(seed, step, kind, same_volume, policy.clone(), &mut rng);
            executed_scenarios += 1;
            step += step_stride;
        }
    }
    assert!(
        executed_scenarios >= 1_000,
        "expected >= 1000 sweep scenarios, ran {executed_scenarios}"
    );
}

#[test]
fn dst_transient_eacces_and_sharing_violation_matrix() {
    let mut executed = 0_usize;
    for seed in 10_000_u64..10_600 {
        let mut rng = Rng::new(seed);
        let kind = if rng.chance(2, 3) {
            OpKind::Copy
        } else {
            OpKind::Move
        };
        let policy = if rng.chance(1, 2) {
            ConflictPolicy::OverwriteAll
        } else {
            ConflictPolicy::Rename
        };
        let world = build_seeded_world(seed, false);
        let plan = build_plan(&world.fs, kind, &world.sources, "dst", policy, false);

        let is_sharing = rng.chance(3, 5);
        let burst_len = if is_sharing {
            1 + (rng.next_u64() % 4)
        } else {
            1 + (rng.next_u64() % 2)
        };
        let start_step = 1 + (rng.next_u64() % 6);
        let schedule = FaultSchedule::TransientBurst {
            start_step,
            count: burst_len,
            kind: if is_sharing {
                FsErrorKind::SharingViolation
            } else {
                FsErrorKind::AccessDenied
            },
            copy_only: is_sharing,
        };
        let faulty = FaultyFs::new(&world.fs, schedule);
        let mut log = DstLog::default();
        let outcome = run_with_log(&faulty, &plan, &mut log);

        if outcome == JobOutcome::Done {
            let mid = snapshot_files(&world.fs);
            for (src_path, sig) in &world.src_files {
                assert!(
                    contains_sig(&mid, *sig),
                    "seed={seed}: completed job missing src {src_path}"
                );
            }
        }

        let undo_outcome = recover_and_rollback(&world.fs, &plan, &mut log);
        assert_eq!(undo_outcome, JobOutcome::Done, "seed={seed}");
        let after = snapshot_files(&world.fs);
        assert_zero_data_loss(seed, "transient_burst", &world, &after);
        assert_clean_artifacts(seed, "transient_burst", &world.fs);
        executed += 1;
    }
    assert_eq!(executed, 600);
}

fn mutate_placed_target(
    fs: &FakeFs,
    placed: &PlacedFile,
    seed: u64,
    idx: usize,
    same_size: bool,
) -> (String, FileSig) {
    let raw = placed.target.path().to_text();
    let path = raw.trim_start_matches('/').to_owned();
    let size = if same_size {
        placed.stamp.size
    } else {
        placed.stamp.size + 77 + (idx as u64)
    };
    let new_sig = FileSig {
        size,
        modified_ms: Some(placed.stamp.modified_ms.unwrap_or(1_000) + 1),
        hash: make_hash(seed ^ 0xED17, (idx as u64) + 1),
    };
    fs.remove(&path);
    add_tracked_file(fs, &path, new_sig);
    (path, new_sig)
}

fn assert_external_mod_invariants(
    seed: u64,
    world: &SeededWorld,
    after: &BTreeMap<String, FileSig>,
    external_edits: &BTreeMap<String, FileSig>,
    unmodified_targets: &[String],
    extra_user_file: Option<&(String, FileSig)>,
) {
    assert_zero_data_loss(seed, "external_mod", world, after);
    assert_clean_artifacts(seed, "external_mod", &world.fs);
    for (path, expected_sig) in external_edits {
        assert_eq!(
            after.get(path),
            Some(expected_sig),
            "seed={seed}: rollback clobbered externally modified {path}"
        );
    }
    if let Some((path, expected_sig)) = extra_user_file {
        assert_eq!(
            after.get(path),
            Some(expected_sig),
            "seed={seed}: rollback deleted user file inside created dir {path}"
        );
    }
    for path in unmodified_targets {
        if let Some(old_sig) = world.dst_files.get(path) {
            assert_eq!(
                after.get(path),
                Some(old_sig),
                "seed={seed}: unmodified overwritten {path} was not restored"
            );
        } else {
            assert!(
                !after.contains_key(path),
                "seed={seed}: unmodified new copy {path} was not cleaned up"
            );
        }
    }
}

#[test]
fn dst_concurrent_external_modification_and_stamp_guard() {
    let mut executed = 0_usize;
    for seed in 20_000_u64..20_600 {
        let mut rng = Rng::new(seed);
        let policy = if rng.chance(1, 2) {
            ConflictPolicy::OverwriteAll
        } else {
            ConflictPolicy::Rename
        };
        let world = build_seeded_world(seed, false);
        let plan = build_plan(
            &world.fs,
            OpKind::Copy,
            &world.sources,
            "dst",
            policy,
            false,
        );

        let schedule = if rng.chance(1, 2) {
            FaultSchedule::None
        } else {
            FaultSchedule::FailAt {
                step: 3 + (rng.next_u64() % 8),
                kind: FsErrorKind::DiskFull,
                partial_bytes: Some(4_096),
                persistent: true,
            }
        };
        let faulty = FaultyFs::new(&world.fs, schedule);
        let mut log = DstLog::default();
        let _ = run_with_log(&faulty, &plan, &mut log);

        let mut external_edits: BTreeMap<String, FileSig> = BTreeMap::new();
        let mut unmodified_targets: Vec<String> = Vec::new();
        for (idx, placed) in log.placed.iter().enumerate() {
            if rng.chance(1, 2) {
                let same_size = rng.chance(1, 2);
                let (path, new_sig) = mutate_placed_target(&world.fs, placed, seed, idx, same_size);
                external_edits.insert(path, new_sig);
            } else {
                let raw = placed.target.path().to_text();
                unmodified_targets.push(raw.trim_start_matches('/').to_owned());
            }
        }

        let mut extra_user_file = None;
        if world.fs.metadata(&world.fs.location("dst/sub")).is_ok() && rng.chance(1, 3) {
            let sig = FileSig {
                size: 333,
                modified_ms: Some(9_999),
                hash: make_hash(seed ^ 0xF01D, 1),
            };
            add_tracked_file(&world.fs, "dst/sub/user_note.txt", sig);
            extra_user_file = Some(("dst/sub/user_note.txt".to_owned(), sig));
        }

        let undo_outcome = recover_and_rollback(&world.fs, &plan, &mut log);
        assert_eq!(undo_outcome, JobOutcome::Done, "seed={seed}");
        let after = snapshot_files(&world.fs);
        assert_external_mod_invariants(
            seed,
            &world,
            &after,
            &external_edits,
            &unmodified_targets,
            extra_user_file.as_ref(),
        );
        executed += 1;
    }
    assert_eq!(executed, 600);
}

struct PerturbedSources {
    deleted: Vec<(String, FileSig)>,
    swapped: Vec<(String, FileSig, FileSig)>,
}

fn perturb_source_before_undo(
    fs: &FakeFs,
    kind: OpKind,
    seed: u64,
    src_files: &BTreeMap<String, FileSig>,
    rng: &mut Rng,
) -> PerturbedSources {
    let mut deleted = Vec::new();
    let mut swapped = Vec::new();
    for (idx, (src_path, orig_sig)) in src_files.iter().enumerate() {
        if fs.metadata(&fs.location(src_path)).is_err() {
            deleted.push((src_path.clone(), *orig_sig));
            continue;
        }
        if !rng.chance(1, 2) {
            continue;
        }
        fs.remove(src_path);
        if kind == OpKind::Move && rng.chance(1, 2) {
            let replacement = FileSig {
                size: orig_sig.size + 19,
                modified_ms: Some(8_888 + idx as i64),
                hash: make_hash(seed ^ 0x5A0B, idx as u64 + 1),
            };
            add_tracked_file(fs, src_path, replacement);
            swapped.push((src_path.clone(), *orig_sig, replacement));
        } else {
            deleted.push((src_path.clone(), *orig_sig));
        }
    }
    PerturbedSources { deleted, swapped }
}

#[test]
fn dst_source_deletion_between_copy_and_undo_guard() {
    let mut executed = 0_usize;
    for seed in 30_000_u64..30_500 {
        let mut rng = Rng::new(seed);
        let kind = if rng.chance(1, 2) {
            OpKind::Copy
        } else {
            OpKind::Move
        };
        let policy = if rng.chance(1, 2) {
            ConflictPolicy::OverwriteAll
        } else {
            ConflictPolicy::Rename
        };
        let world = build_seeded_world(seed, false);
        let plan = build_plan(&world.fs, kind, &world.sources, "dst", policy, false);

        let faulty = FaultyFs::new(&world.fs, FaultSchedule::None);
        let mut log = DstLog::default();
        let outcome = run_with_log(&faulty, &plan, &mut log);
        assert_eq!(outcome, JobOutcome::Done, "seed={seed}");

        let perturbed =
            perturb_source_before_undo(&world.fs, kind, seed, &world.src_files, &mut rng);
        let deleted_sources = perturbed.deleted;
        let swapped_sources = perturbed.swapped;

        let undo_outcome = recover_and_rollback(&world.fs, &plan, &mut log);
        assert_eq!(undo_outcome, JobOutcome::Done, "seed={seed}");
        let after = snapshot_files(&world.fs);

        assert_clean_artifacts(seed, "source_gone", &world.fs);
        assert_eq!(
            after.get("dst/sentinel.txt"),
            world.dst_files.get("dst/sentinel.txt"),
            "seed={seed}: sentinel altered"
        );
        // Every pre-existing dst file survives (in-place or beside).
        for (dst_path, old_sig) in &world.dst_files {
            assert!(
                contains_sig(&after, *old_sig),
                "seed={seed}: pre-existing dst {dst_path} lost under source_gone"
            );
        }
        // Every deleted source's copy MUST survive in dst (`source_gone` guard).
        for (src_path, orig_sig) in &deleted_sources {
            assert!(
                contains_sig(&after, *orig_sig),
                "seed={seed}: deleted source {src_path} lost its sole remaining copy!"
            );
        }
        // Every swapped source keeps BOTH the replacement and the original copy (`only_copy` guard).
        for (src_path, orig_sig, replacement_sig) in &swapped_sources {
            assert_eq!(
                after.get(src_path),
                Some(replacement_sig),
                "seed={seed}: replacement at {src_path} was lost"
            );
            assert!(
                contains_sig(&after, *orig_sig),
                "seed={seed}: original moved copy of {src_path} was deleted despite source swap"
            );
        }
        executed += 1;
    }
    assert_eq!(executed, 500);
}

#[test]
fn dst_case_folding_copy_move_collisions_and_nested_dirs() {
    let mut executed = 0_usize;
    let policies = [
        ConflictPolicy::OverwriteAll,
        ConflictPolicy::Rename,
        ConflictPolicy::Skip,
    ];

    for seed in 40_000_u64..40_300 {
        let mut rng = Rng::new(seed);
        let kind = if rng.chance(1, 2) {
            OpKind::Copy
        } else {
            OpKind::Move
        };
        let policy = rng.pick(&policies).clone();
        let world = build_seeded_world(seed, true);
        let plan = build_plan(&world.fs, kind, &world.sources, "dst", policy, false);

        let schedule = FaultSchedule::FailAt {
            step: 1 + (rng.next_u64() % 10),
            kind: if rng.chance(1, 2) {
                FsErrorKind::DiskFull
            } else {
                FsErrorKind::AccessDenied
            },
            partial_bytes: rng.chance(1, 2).then_some(4_096),
            persistent: rng.chance(1, 2),
        };
        let faulty = FaultyFs::new(&world.fs, schedule);
        let mut log = DstLog::default();
        let _ = run_with_log(&faulty, &plan, &mut log);
        let undo_outcome = recover_and_rollback(&world.fs, &plan, &mut log);
        assert_eq!(undo_outcome, JobOutcome::Done, "seed={seed}");

        let after = snapshot_files(&world.fs);
        assert_zero_data_loss(seed, "case_fold_copy_move", &world, &after);
        assert_clean_artifacts(seed, "case_fold_copy_move", &world.fs);
        executed += 1;
    }
    assert_eq!(executed, 300);
}

fn build_case_rename_fixture(
    seed: u64,
    rng: &mut Rng,
) -> (FakeFs, BTreeMap<String, FileSig>, OperationPlan) {
    let fs = FakeFs::new().case_insensitive();
    fs.add_folder("d");
    let names = ["Alpha.txt", "Beta.txt", "Gamma.txt"];
    let mut originals = BTreeMap::new();
    for (idx, name) in names.iter().enumerate() {
        let path = format!("d/{name}");
        let sig = FileSig {
            size: 500 + (idx as u64) * 300,
            modified_ms: Some(4_000 + (idx as i64) * 10),
            hash: make_hash(seed, idx as u64 + 1),
        };
        add_tracked_file(&fs, &path, sig);
        originals.insert(path, sig);
    }
    let targets = if rng.chance(1, 2) {
        ["alpha.txt", "BETA.TXT", "gAmMa.TxT"]
    } else {
        ["beta.txt", "gamma.txt", "alpha.txt"]
    };
    let rows: Vec<Row> = names
        .iter()
        .zip(targets)
        .map(|(old, new)| Row {
            parent: fs.location("d"),
            old: (*old).to_owned(),
            new: new.to_owned(),
            excluded: false,
        })
        .collect();
    let existing: Vec<ExistingName> = names
        .iter()
        .map(|name| ExistingName {
            parent: fs.location("d"),
            name: (*name).to_owned(),
        })
        .collect();
    let plan = plan_batch(
        &rows,
        &Existing::new(existing),
        Fold::Insensitive,
        seed as u32,
    )
    .plan
    .unwrap();
    (fs, originals, plan)
}

#[test]
fn dst_case_only_and_cyclic_batch_renames() {
    let mut executed = 0_usize;
    for seed in 40_300_u64..40_550 {
        let mut rng = Rng::new(seed);
        let (fs, originals, plan) = build_case_rename_fixture(seed, &mut rng);
        let fail_step = 1 + (rng.next_u64() % (plan.steps.len() as u64 + 1));
        let faulty = FaultyFs::new(
            &fs,
            FaultSchedule::FailAt {
                step: fail_step,
                kind: if rng.chance(1, 2) {
                    FsErrorKind::AccessDenied
                } else {
                    FsErrorKind::DiskFull
                },
                partial_bytes: None,
                persistent: false,
            },
        );
        let mut log = DstLog::default();
        let cancel = CancelToken::new();
        let mut progress = |_: &crate::job::Progress| {};
        let mut ctx = JobContext {
            ops: &faulty,
            log: &mut log,
            cancel: &cancel,
            progress: &mut progress,
        };
        let outcome = run_rename(&plan, &mut ctx);
        assert!(
            matches!(outcome, RenameOutcome::Done | RenameOutcome::PutBack { .. }),
            "seed={seed}: unexpected rename outcome {outcome:?}"
        );

        let after = snapshot_files(&fs);
        assert_eq!(
            after.len(),
            originals.len(),
            "seed={seed}: file count changed"
        );
        for (orig_path, sig) in &originals {
            assert!(
                contains_sig(&after, *sig),
                "seed={seed}: case-only batch rename lost {orig_path}"
            );
        }
        if matches!(outcome, RenameOutcome::PutBack { .. }) {
            assert_eq!(
                after, originals,
                "seed={seed}: PutBack did not restore exact original names"
            );
        }
        executed += 1;
    }
    assert_eq!(executed, 250);
}
