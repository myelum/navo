//! Tests for verify-after-copy in `write()`: a copy is hashed against its source before it is
//! placed, and a mismatch fails the step so a move keeps its source.

use navo_core::Totals;

use super::crashing::Crashing;
use super::*;
use crate::LocalFs;

const SOURCE_HASH: [u8; 32] = [7; 32];

/// Runs `plan` on `ops` with `workers` and the counter `count` switched on (`None` = verify off).
fn run_verified(
    harness: &mut Harness,
    ops: &dyn ProviderOps,
    (plan, workers): (&OperationPlan, usize),
    count: Option<&VerifyCount>,
) -> JobOutcome {
    harness.with(ops, |ctx| {
        let options = JobOptions {
            workers,
            sources: None,
            verify: count,
            speed_cap: None,
        };
        run_job_with(plan, &[], ctx, options)
    })
}

/// A fake tree with two hashed source files under `src/b`.
fn hashed() -> FakeFs {
    let fs = fixture(&[("src/b/c.txt", BIG), ("src/b/d.txt", 6_000)]);
    fs.set_hash("src/b/c.txt", SOURCE_HASH);
    fs.set_hash("src/b/d.txt", SOURCE_HASH);
    fs
}

/// The non-strict temporary path of `target` as the fake tree spells it (no leading slash).
fn temp_path(fs: &FakeFs, target: &str) -> String {
    let temp = navo_core::retention::copy_temporary(&fs.location(target), 0, None).unwrap();
    temp.path().to_text().trim_start_matches('/').to_owned()
}

/// True when any `.navo-part` file is left under `root`.
fn has_part(fs: &FakeFs, root: &str) -> bool {
    tree_of(fs, root)
        .iter()
        .any(|(path, _, _)| path.contains(navo_core::brand::TEMP_SUFFIX))
}

#[test]
fn a_verified_copy_through_the_cache_ends_done_and_counts_unverified() {
    for workers in MODES {
        let fs = hashed();
        let plan = copy_plan(&fs, &["src/b"], "dst");
        let count = VerifyCount::default();
        let outcome = run_verified(&mut Harness::default(), &fs, (&plan, workers), Some(&count));
        assert_eq!(outcome, JobOutcome::Done);
        assert_eq!((count.verified(), count.unverified()), (0, 2));
        assert_eq!(size(&fs, "dst/b/d.txt"), Some(6_000));
        assert!(!count.verifying());
    }
}

#[test]
fn a_copy_with_verify_off_reads_no_source() {
    for workers in MODES {
        let fs = hashed();
        let plan = copy_plan(&fs, &["src/b"], "dst");
        let outcome = run_verified(&mut Harness::default(), &fs, (&plan, workers), None);
        assert_eq!(outcome, JobOutcome::Done);
        assert_eq!(fs.calls("src/b/d.txt", FakeOp::Read), 0);
    }
}

#[test]
fn a_move_whose_copy_differs_keeps_its_source() {
    for workers in MODES {
        let fs = hashed();
        let plan = plan(&request(&fs, OpKind::Move, &["src/b"], "dst"));
        let before = tree_of(&fs, "src");
        let temp = temp_path(&fs, "dst/b/d.txt");
        let flipped = temp.clone();
        let ops = Crashing::meddling(&fs, (&temp, FakeOp::Read), move |fs| {
            fs.set_hash(&flipped, [9; 32]);
        });
        let count = VerifyCount::default();
        let outcome = run_verified(
            &mut Harness::default(),
            &ops,
            (&plan, workers),
            Some(&count),
        );
        assert_eq!(failure(&outcome), Some((2, FsErrorKind::VerifyFailed)));
        assert_eq!(tree_of(&fs, "src"), before);
        assert!(!has_part(&fs, "dst"), "{:?}", tree_of(&fs, "dst"));
    }
}

#[test]
fn a_source_changed_before_the_target_read_fails_the_step() {
    for workers in MODES {
        let fs = hashed();
        let plan = copy_plan(&fs, &["src/b"], "dst");
        let ops = Crashing::meddling(&fs, ("src/b/d.txt", FakeOp::Read), |fs| {
            fs.set_hash("src/b/d.txt", [8; 32]);
        });
        let count = VerifyCount::default();
        let outcome = run_verified(
            &mut Harness::default(),
            &ops,
            (&plan, workers),
            Some(&count),
        );
        assert_eq!(failure(&outcome), Some((2, FsErrorKind::VerifyFailed)));
        assert_eq!(size(&fs, "dst/b/d.txt"), None);
        assert!(!has_part(&fs, "dst"), "{:?}", tree_of(&fs, "dst"));
    }
}

#[test]
fn a_cancel_during_the_target_hash_cancels_and_leaves_no_temporary() {
    for workers in MODES {
        let fs = hashed();
        let plan = copy_plan(&fs, &["src/b"], "dst");
        let temp = temp_path(&fs, "dst/b/d.txt");
        let mut harness = Harness::default();
        let ops = Crashing::cancelling(&fs, &temp, FakeOp::Read, &harness.cancel);
        let count = VerifyCount::default();
        let outcome = run_verified(&mut harness, &ops, (&plan, workers), Some(&count));
        assert_eq!(outcome, JobOutcome::Cancelled);
        assert!(!has_part(&fs, "dst"), "{:?}", tree_of(&fs, "dst"));
        assert!(!count.verifying());
    }
}

/// A one-file local-to-local copy plan from `source` to `target`.
fn local_plan(source: &std::path::Path, target: &std::path::Path, size: u64) -> OperationPlan {
    OperationPlan {
        kind: OpKind::Copy,
        steps: vec![Step::CopyFile {
            source: super::cross_provider::local(source),
            target: super::cross_provider::local(target),
            size,
        }],
        totals: Totals {
            files: 1,
            folders: 0,
            bytes: size,
        },
        conflicts: Vec::new(),
        risks: Vec::new(),
    }
}

#[test]
fn a_local_copy_reads_its_target_from_the_device_and_counts_verified() {
    // Under target/, not /tmp: tmpfs may refuse the Linux cache-drop hint.
    let exe = std::env::current_exe().unwrap();
    let dir = tempfile::tempdir_in(exe.parent().unwrap()).unwrap();
    let bytes: Vec<u8> = (0..70_000_u32).map(|at| (at % 251) as u8).collect();
    let (source, target) = (dir.path().join("a.bin"), dir.path().join("b.bin"));
    std::fs::write(&source, &bytes).unwrap();
    let plan = local_plan(&source, &target, bytes.len() as u64);
    let count = VerifyCount::default();
    let outcome = run_verified(
        &mut Harness::default(),
        &LocalFs::new(),
        (&plan, 0),
        Some(&count),
    );
    assert_eq!(outcome, JobOutcome::Done);
    assert_eq!(std::fs::read(&target).unwrap(), bytes);
    assert_eq!(
        (count.verified(), count.unverified()),
        (1, 0),
        "the uncached target read fell back to the cache: the volume under {} refused the \
         cache-drop hint (Linux) or the unbuffered open (Windows)",
        dir.path().display()
    );
}

#[test]
fn a_verified_copy_of_a_read_only_file_ends_done_and_stays_read_only() {
    // Windows: the copy keeps the read-only attribute, so the flush before the hash must cope.
    let exe = std::env::current_exe().unwrap();
    let dir = tempfile::tempdir_in(exe.parent().unwrap()).unwrap();
    let (source, target) = (dir.path().join("a.bin"), dir.path().join("b.bin"));
    std::fs::write(&source, b"read-only source").unwrap();
    let mut read_only = std::fs::metadata(&source).unwrap().permissions();
    read_only.set_readonly(true);
    std::fs::set_permissions(&source, read_only).unwrap();
    let plan = local_plan(&source, &target, 16);
    let count = VerifyCount::default();
    let outcome = run_verified(
        &mut Harness::default(),
        &LocalFs::new(),
        (&plan, 0),
        Some(&count),
    );
    assert_eq!(outcome, JobOutcome::Done);
    assert_eq!(std::fs::read(&target).unwrap(), b"read-only source");
    let placed = std::fs::metadata(&target).unwrap().permissions();
    assert!(
        placed.readonly(),
        "the copy must keep the source's read-only flag"
    );
    for path in [&source, &target] {
        let mut writable = std::fs::metadata(path).unwrap().permissions();
        #[expect(
            clippy::permissions_set_readonly_false,
            reason = "test cleanup: lets the temp folder be removed on Windows"
        )]
        writable.set_readonly(false);
        std::fs::set_permissions(path, writable).expect("restore writable");
    }
}

/// Wraps `LocalFs` to count `content_hash` / `content_hash_uncached` calls and optionally corrupt
/// a target file right before uncached verification reads it.
struct CountingLocalFs {
    inner: LocalFs,
    source_path: String,
    #[cfg(not(windows))]
    source_os_path: std::path::PathBuf,
    source_hash_calls: std::sync::atomic::AtomicUsize,
    target_uncached_calls: std::sync::atomic::AtomicUsize,
    corrupt_target_on_verify: std::sync::atomic::AtomicBool,
    #[cfg(not(windows))]
    mutate_source_on_progress: std::sync::atomic::AtomicBool,
}

impl CountingLocalFs {
    fn new(source: &std::path::Path) -> Self {
        Self {
            inner: LocalFs::new(),
            source_path: super::cross_provider::local(source)
                .path()
                .to_text()
                .to_owned(),
            #[cfg(not(windows))]
            source_os_path: source.to_path_buf(),
            source_hash_calls: std::sync::atomic::AtomicUsize::new(0),
            target_uncached_calls: std::sync::atomic::AtomicUsize::new(0),
            corrupt_target_on_verify: std::sync::atomic::AtomicBool::new(false),
            #[cfg(not(windows))]
            mutate_source_on_progress: std::sync::atomic::AtomicBool::new(false),
        }
    }

    #[cfg(not(windows))]
    fn maybe_mutate_source_in_place(&self, written: u64) {
        use std::io::{Seek, SeekFrom, Write};
        if written > 0
            && self
                .mutate_source_on_progress
                .swap(false, std::sync::atomic::Ordering::SeqCst)
        {
            let mut file = std::fs::OpenOptions::new()
                .write(true)
                .open(&self.source_os_path)
                .expect("open source for in-place edit");
            file.seek(SeekFrom::Start(0)).expect("seek source");
            file.write_all(b"TORN_IN_PLACE!").expect("write torn bytes");
            file.sync_all().expect("sync torn source");
        }
    }

    #[cfg(windows)]
    fn maybe_mutate_source_in_place(&self, _written: u64) {}

    fn source_hashes(&self) -> usize {
        self.source_hash_calls
            .load(std::sync::atomic::Ordering::SeqCst)
    }

    fn target_uncached_hashes(&self) -> usize {
        self.target_uncached_calls
            .load(std::sync::atomic::Ordering::SeqCst)
    }
}

impl crate::Provider for CountingLocalFs {
    fn id(&self) -> navo_core::ProviderId {
        self.inner.id()
    }

    fn capabilities(&self) -> crate::Capabilities {
        self.inner.capabilities()
    }

    fn list(
        &self,
        folder: &navo_core::Location,
        sink: &mut dyn crate::ListSink,
        cancel: &CancelToken,
    ) -> Result<(), FsError> {
        self.inner.list(folder, sink, cancel)
    }

    fn metadata(&self, location: &navo_core::Location) -> Result<crate::FsEntry, FsError> {
        self.inner.metadata(location)
    }
}

impl ProviderOps for CountingLocalFs {
    fn create_folder(&self, location: &navo_core::Location) -> Result<(), FsError> {
        self.inner.create_folder(location)
    }

    fn create_file(&self, location: &navo_core::Location) -> Result<(), FsError> {
        self.inner.create_file(location)
    }

    fn copy_file(
        &self,
        source: &navo_core::Location,
        target: &navo_core::Location,
        progress: &mut dyn FnMut(u64),
        cancel: &CancelToken,
    ) -> Result<u64, FsError> {
        let mut hook = |written: u64| {
            self.maybe_mutate_source_in_place(written);
            progress(written);
        };
        self.inner.copy_file(source, target, &mut hook, cancel)
    }

    fn copy_file_owned(
        &self,
        request: crate::OwnedCopy<'_>,
        control: crate::CopyControl<'_>,
    ) -> Result<u64, FsError> {
        self.inner.copy_file_owned(request, control)
    }

    fn copy_moved_file(
        &self,
        request: crate::MoveCopy<'_>,
        control: crate::CopyControl<'_>,
    ) -> Result<(u64, Option<crate::CopiedSource>), FsError> {
        self.inner.copy_moved_file(request, control)
    }

    fn copy_file_verified(
        &self,
        request: crate::MoveCopy<'_>,
        control: crate::CopyControl<'_>,
    ) -> Result<crate::VerifiedCopy, FsError> {
        let mut hook = |written: u64| {
            self.maybe_mutate_source_in_place(written);
            (control.progress)(written);
        };
        self.inner.copy_file_verified(
            request,
            crate::CopyControl {
                progress: &mut hook,
                cancel: control.cancel,
            },
        )
    }

    fn copy_moved_file_verified(
        &self,
        request: crate::MoveCopy<'_>,
        control: crate::CopyControl<'_>,
    ) -> Result<crate::VerifiedCopy, FsError> {
        self.inner.copy_moved_file_verified(request, control)
    }

    fn remove_copied_source(
        &self,
        location: &navo_core::Location,
        expected: crate::CopiedSource,
    ) -> Result<(), FsError> {
        self.inner.remove_copied_source(location, expected)
    }

    fn copied_source_at(
        &self,
        location: &navo_core::Location,
    ) -> Result<Option<crate::CopiedSource>, FsError> {
        self.inner.copied_source_at(location)
    }

    fn rename(
        &self,
        source: &navo_core::Location,
        target: &navo_core::Location,
    ) -> Result<(), FsError> {
        self.inner.rename(source, target)
    }

    fn replace(
        &self,
        source: &navo_core::Location,
        target: &navo_core::Location,
    ) -> Result<(), FsError> {
        self.inner.replace(source, target)
    }

    fn remove_file(&self, location: &navo_core::Location) -> Result<(), FsError> {
        self.inner.remove_file(location)
    }

    fn remove_link(&self, location: &navo_core::Location) -> Result<(), FsError> {
        self.inner.remove_link(location)
    }

    fn remove_empty_folder(&self, location: &navo_core::Location) -> Result<(), FsError> {
        self.inner.remove_empty_folder(location)
    }

    fn recycle(&self, location: &navo_core::Location) -> Result<(), FsError> {
        self.inner.recycle(location)
    }

    fn file_identity(
        &self,
        location: &navo_core::Location,
    ) -> Result<Option<crate::FileIdentity>, FsError> {
        self.inner.file_identity(location)
    }

    fn volume_serial(&self, location: &navo_core::Location) -> Result<Option<u64>, FsError> {
        self.inner.volume_serial(location)
    }

    fn canonical(
        &self,
        location: &navo_core::Location,
    ) -> Result<Option<navo_core::Location>, FsError> {
        self.inner.canonical(location)
    }

    fn flush(&self, location: &navo_core::Location) -> Result<(), FsError> {
        self.inner.flush(location)
    }

    fn content_hash(
        &self,
        location: &navo_core::Location,
        cancel: &CancelToken,
    ) -> Result<[u8; 32], FsError> {
        if location.path().to_text() == self.source_path {
            self.source_hash_calls
                .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        }
        self.inner.content_hash(location, cancel)
    }

    fn content_hash_uncached(
        &self,
        location: &navo_core::Location,
        cancel: &CancelToken,
    ) -> Result<crate::UncachedHash, FsError> {
        self.target_uncached_calls
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        if self
            .corrupt_target_on_verify
            .swap(false, std::sync::atomic::Ordering::SeqCst)
        {
            let path = crate::os_path(location)?;
            let mut data = std::fs::read(&path).expect("read target to corrupt");
            if let Some(first) = data.first_mut() {
                *first ^= 0xFF;
            }
            std::fs::write(&path, &data).expect("write corrupted target");
        }
        self.inner.content_hash_uncached(location, cancel)
    }
}

#[test]
fn verified_local_copy_streams_source_digest_without_rereading_source() {
    let exe = std::env::current_exe().expect("current_exe");
    let dir = tempfile::tempdir_in(exe.parent().expect("exe parent")).expect("tempdir");
    let bytes: Vec<u8> = (0..131_072_u32).map(|at| ((at * 13) % 251) as u8).collect();
    let (source, target) = (dir.path().join("src.bin"), dir.path().join("dst.bin"));
    std::fs::write(&source, &bytes).expect("write source");
    let plan = local_plan(&source, &target, bytes.len() as u64);
    let spy = CountingLocalFs::new(&source);
    let count = VerifyCount::default();

    let outcome = run_verified(&mut Harness::default(), &spy, (&plan, 0), Some(&count));
    assert_eq!(outcome, JobOutcome::Done);
    assert_eq!(std::fs::read(&target).expect("read target"), bytes);
    assert_eq!((count.verified(), count.unverified()), (1, 0));
    assert_eq!(
        spy.source_hashes(),
        usize::from(cfg!(windows)),
        "Unix verified local copy streams SourceDigest without re-reading source; Windows preserves CopyFile2"
    );
    assert_eq!(spy.target_uncached_hashes(), 1);
}

#[test]
fn verified_local_copy_detects_destination_corruption_without_rereading_source() {
    let exe = std::env::current_exe().expect("current_exe");
    let dir = tempfile::tempdir_in(exe.parent().expect("exe parent")).expect("tempdir");
    let bytes: Vec<u8> = (0..65_536_u32).map(|at| ((at * 7) % 251) as u8).collect();
    let (source, target) = (dir.path().join("src.bin"), dir.path().join("dst.bin"));
    std::fs::write(&source, &bytes).expect("write source");
    let plan = local_plan(&source, &target, bytes.len() as u64);
    let spy = CountingLocalFs::new(&source);
    spy.corrupt_target_on_verify
        .store(true, std::sync::atomic::Ordering::SeqCst);
    let count = VerifyCount::default();

    let outcome = run_verified(&mut Harness::default(), &spy, (&plan, 0), Some(&count));
    assert_eq!(failure(&outcome), Some((0, FsErrorKind::VerifyFailed)));
    assert!(!target.exists(), "corrupted target must not be placed");
    assert_eq!(spy.source_hashes(), usize::from(cfg!(windows)));
    assert_eq!(spy.target_uncached_hashes(), 1);
    assert_eq!((count.verified(), count.unverified()), (0, 0));
}

#[test]
fn verified_local_move_streams_source_digest_and_keeps_source_on_corruption() {
    let exe = std::env::current_exe().expect("current_exe");
    let dir = tempfile::tempdir_in(exe.parent().expect("exe parent")).expect("tempdir");
    let bytes: Vec<u8> = (0..98_304_u32).map(|at| ((at * 11) % 251) as u8).collect();
    let (source, target) = (
        dir.path().join("move_src.bin"),
        dir.path().join("move_dst.bin"),
    );
    std::fs::write(&source, &bytes).expect("write source");
    let move_plan = OperationPlan {
        kind: OpKind::Move,
        steps: vec![
            Step::CopyFile {
                source: super::cross_provider::local(&source),
                target: super::cross_provider::local(&target),
                size: bytes.len() as u64,
            },
            Step::RemoveFile {
                location: super::cross_provider::local(&source),
            },
        ],
        totals: Totals {
            files: 1,
            folders: 0,
            bytes: bytes.len() as u64,
        },
        conflicts: Vec::new(),
        risks: Vec::new(),
    };

    // Corrupted destination must fail VerifyFailed and preserve source with zero source re-reads.
    let corrupt_spy = CountingLocalFs::new(&source);
    corrupt_spy
        .corrupt_target_on_verify
        .store(true, std::sync::atomic::Ordering::SeqCst);
    let count = VerifyCount::default();
    let failed = run_verified(
        &mut Harness::default(),
        &corrupt_spy,
        (&move_plan, 0),
        Some(&count),
    );
    assert_eq!(failure(&failed), Some((0, FsErrorKind::VerifyFailed)));
    assert_eq!(std::fs::read(&source).expect("source preserved"), bytes);
    assert!(!target.exists());
    assert_eq!(corrupt_spy.source_hashes(), usize::from(cfg!(windows)));

    // Clean move succeeds, removes source, and computes source digest in-flight.
    let ok_spy = CountingLocalFs::new(&source);
    let ok_count = VerifyCount::default();
    let done = run_verified(
        &mut Harness::default(),
        &ok_spy,
        (&move_plan, 0),
        Some(&ok_count),
    );
    assert_eq!(done, JobOutcome::Done);
    assert_eq!(std::fs::read(&target).expect("moved target"), bytes);
    assert!(!source.exists(), "unchanged move source must be removed");
    assert_eq!((ok_count.verified(), ok_count.unverified()), (1, 0));
    assert_eq!(ok_spy.source_hashes(), usize::from(cfg!(windows)));
    assert_eq!(ok_spy.target_uncached_hashes(), 1);
}

#[test]
fn verified_local_strict_copy_and_empty_file_avoid_source_reread() {
    let exe = std::env::current_exe().expect("current_exe");
    let dir = tempfile::tempdir_in(exe.parent().expect("exe parent")).expect("tempdir");

    for (name, payload) in [
        ("strict.bin", vec![42u8; 40_960]),
        ("empty.bin", Vec::new()),
    ] {
        let source = dir.path().join(format!("src_{name}"));
        let target = dir.path().join(format!("dst_{name}"));
        std::fs::write(&source, &payload).expect("write source");
        let plan = local_plan(&source, &target, payload.len() as u64);
        let spy = CountingLocalFs::new(&source);
        let count = VerifyCount::default();
        let mut harness = Harness {
            keeps_held: true,
            ..Harness::default()
        };
        let outcome = run_verified(&mut harness, &spy, (&plan, 0), Some(&count));
        assert_eq!(outcome, JobOutcome::Done);
        assert_eq!(std::fs::read(&target).expect("read target"), payload);
        assert_eq!((count.verified(), count.unverified()), (1, 0));
        assert_eq!(spy.source_hashes(), usize::from(cfg!(windows)));
        assert_eq!(spy.target_uncached_hashes(), 1);
    }
}

// On Windows, LocalFs delegates verified copies to CopyFile2 (which denies concurrent writers via
// share mode and always returns `digest: None` / `ReadAgain`), so opening the source for in-place
// mutation inside the progress callback would fail with `ERROR_SHARING_VIOLATION`.
#[cfg(not(windows))]
#[test]
fn verified_local_copy_catches_in_place_same_size_source_edit() {
    let exe = std::env::current_exe().expect("current_exe");
    let dir = tempfile::tempdir_in(exe.parent().expect("exe parent")).expect("tempdir");
    let bytes = vec![b'A'; 2 * 1024 * 1024 + 4096];
    let (source, target) = (
        dir.path().join("torn_src.bin"),
        dir.path().join("torn_dst.bin"),
    );
    std::fs::write(&source, &bytes).expect("write source");
    let plan = local_plan(&source, &target, bytes.len() as u64);
    let spy = CountingLocalFs::new(&source);
    spy.mutate_source_on_progress
        .store(true, std::sync::atomic::Ordering::SeqCst);
    let count = VerifyCount::default();

    let outcome = run_verified(&mut Harness::default(), &spy, (&plan, 0), Some(&count));
    assert!(
        !spy.mutate_source_on_progress
            .load(std::sync::atomic::Ordering::SeqCst),
        "progress hook must have mutated source mid-copy"
    );
    assert_eq!(failure(&outcome), Some((0, FsErrorKind::VerifyFailed)));
    assert!(!target.exists(), "torn copy must never be placed");
    assert_eq!(spy.source_hashes(), 1);
    assert_eq!(count.verified(), 0);
}
