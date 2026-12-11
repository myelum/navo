use std::fs;
use std::io::Read;
use std::path::Path;

use navo_core::{FsError, Location, ProviderPath};
use tempfile::TempDir;

use crate::archive::compress::{CompressHooks, compress_to_zip_with_hooks};
use crate::archive::{
    ArchiveFs, CompressError, CompressLimits, CompressRequest, archive_root, compress_plan,
    compress_to_zip, location as archive_location, run_compress_job,
};
use crate::{
    CancelToken, HeldFile, JobContext, JobLog, JobOutcome, Journaled, LocalFs, PlacedFile,
    StepOutcome, TEMP_SUFFIX, roll_back,
};

fn local(path: &Path) -> Location {
    Location::local(ProviderPath::from_text(path.to_str().expect("utf-8"))).expect("local")
}

fn temp_leftovers(dir: &Path) -> Vec<String> {
    fs::read_dir(dir)
        .expect("read_dir")
        .filter_map(Result::ok)
        .filter_map(|e| e.file_name().into_string().ok())
        .filter(|name| name.ends_with(TEMP_SUFFIX) || name.starts_with(".navo-zip-"))
        .collect()
}

#[derive(Default)]
struct RecordingLog {
    done: Vec<u32>,
    placed: Vec<PlacedFile>,
    undone: Vec<(u32, StepOutcome)>,
}

impl JobLog for RecordingLog {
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

    fn journal_held(&mut self, _: &HeldFile) -> Result<bool, FsError> {
        Ok(false)
    }

    fn journal_placed(&mut self, placed: &PlacedFile) -> Result<(), FsError> {
        self.placed.push(placed.clone());
        Ok(())
    }
}

#[test]
fn round_trip_files_and_nested_dirs_verified_by_read_only_archive_fs() {
    let dir = TempDir::new().expect("dir");
    let src_file = dir.path().join("top.txt");
    let nested_dir = dir.path().join("project");
    let deep_dir = nested_dir.join("nested/deep");
    let empty_dir = nested_dir.join("empty_sub");
    fs::create_dir_all(&deep_dir).expect("deep");
    fs::create_dir_all(&empty_dir).expect("empty");

    let top_bytes = b"hello from top-level file\n".to_vec();
    let binary_bytes: Vec<u8> = (0..150_000_u32).map(|i| (i % 251) as u8).collect();
    fs::write(&src_file, &top_bytes).expect("write top");
    fs::write(deep_dir.join("payload.bin"), &binary_bytes).expect("write bin");

    let zip_path = dir.path().join("bundle.zip");
    let request =
        CompressRequest::new(vec![local(&src_file), local(&nested_dir)], local(&zip_path));
    let mut progress_updates = 0_usize;
    let result = compress_to_zip(
        &request,
        &mut |_| progress_updates += 1,
        &CancelToken::new(),
    )
    .expect("compress succeeds");

    assert!(zip_path.is_file());
    assert!(progress_updates > 0);
    assert_eq!(
        result.bytes_read,
        (top_bytes.len() + binary_bytes.len()) as u64
    );
    assert!(temp_leftovers(dir.path()).is_empty());

    // Reopen strictly via read-only ArchiveFs and verify exact byte-for-byte contents.
    let archives = ArchiveFs::new();
    let root = archive_root(&local(&zip_path)).expect("archive root");
    let scan = archives
        .scan_extract(&root, Some(result.stamp), &CancelToken::new())
        .expect("read-only ArchiveFs scan succeeds");
    assert!(scan.skipped.is_empty());

    let mut read_top = Vec::new();
    archives
        .read(&archive_location(&zip_path, "top.txt").expect("loc"))
        .expect("open top.txt")
        .read_to_end(&mut read_top)
        .expect("read top.txt");
    assert_eq!(read_top, top_bytes);

    let mut read_bin = Vec::new();
    archives
        .read(&archive_location(&zip_path, "project/nested/deep/payload.bin").expect("loc"))
        .expect("open payload.bin")
        .read_to_end(&mut read_bin)
        .expect("read payload.bin");
    assert_eq!(read_bin, binary_bytes);

    // Empty subfolder round-trips cleanly.
    assert!(
        scan.items
            .iter()
            .any(|item| item.location
                == archive_location(&zip_path, "project/empty_sub").expect("e"))
    );

    // ArchiveFs remains strictly read-only.
    use crate::ProviderOps as _;
    let write_attempt = archives.create_file(&archive_location(&zip_path, "new.txt").expect("new"));
    assert!(
        write_attempt.is_err(),
        "ArchiveFs must remain strictly read-only"
    );
}

#[test]
fn exclusive_publish_preserves_preexisting_and_concurrent_destination_files() {
    let dir = TempDir::new().expect("dir");
    let src = dir.path().join("notes.txt");
    fs::write(&src, b"new content to compress").expect("src");

    // 1. Pre-existing destination fails up front without touching it.
    let preexisting = dir.path().join("already.zip");
    fs::write(&preexisting, b"original-keep-me").expect("pre");
    let err = compress_to_zip(
        &CompressRequest::new(vec![local(&src)], local(&preexisting)),
        &mut |_| {},
        &CancelToken::new(),
    )
    .expect_err("must refuse pre-existing destination");
    assert!(matches!(err, CompressError::AlreadyExists(_)));
    assert_eq!(fs::read(&preexisting).expect("kept"), b"original-keep-me");
    assert!(temp_leftovers(dir.path()).is_empty());

    // 2. Concurrent destination created right before exclusive publish is preserved intact.
    let raced = dir.path().join("raced.zip");
    let raced_dir = fs::canonicalize(dir.path()).expect("canon dir");
    let raced_name = raced.file_name().expect("raced name").to_os_string();
    let mut hook = |dest: &Path| {
        assert_eq!(
            fs::canonicalize(dest.parent().expect("dest parent")).expect("canon dest parent"),
            raced_dir
        );
        assert_eq!(dest.file_name(), Some(raced_name.as_os_str()));
        fs::write(dest, b"concurrent-winner-bytes").expect("create concurrent file");
    };
    let err = compress_to_zip_with_hooks(
        &CompressRequest::new(vec![local(&src)], local(&raced)),
        &mut |_| {},
        &CancelToken::new(),
        CompressHooks {
            before_publish: Some(&mut hook),
            on_chunk: None,
        },
    )
    .expect_err("must refuse concurrent destination");
    assert!(matches!(err, CompressError::AlreadyExists(_)));
    assert_eq!(
        fs::read(&raced).expect("winner kept"),
        b"concurrent-winner-bytes"
    );
    assert!(
        temp_leftovers(dir.path()).is_empty(),
        "owned temp must be cleaned up on publish race"
    );
}

#[test]
fn cancellation_mid_stream_leaves_no_final_zip_and_no_temp_file() {
    let dir = TempDir::new().expect("dir");
    let big = dir.path().join("large.bin");
    // > 2 chunks (192 KiB) so cancel fires mid-stream during pumping.
    fs::write(&big, vec![0x5A_u8; 192 * 1024]).expect("big");
    let zip_path = dir.path().join("cancelled.zip");

    let cancel = CancelToken::new();
    let cancel_hook = cancel.clone();
    let mut on_chunk = |bytes: u64| {
        if bytes > 0 {
            cancel_hook.cancel();
        }
    };
    let err = compress_to_zip_with_hooks(
        &CompressRequest::new(vec![local(&big)], local(&zip_path)),
        &mut |_| {},
        &cancel,
        CompressHooks {
            before_publish: None,
            on_chunk: Some(&mut on_chunk),
        },
    )
    .expect_err("mid-stream cancel must stop");
    assert_eq!(err, CompressError::Cancelled);
    assert!(
        !zip_path.exists(),
        "cancelled compress must not leave final ZIP"
    );
    assert!(
        temp_leftovers(dir.path()).is_empty(),
        "cancelled compress must clean up owned temp file"
    );
}

#[test]
fn safety_refusals_block_symlinks_special_files_and_recursion() {
    let dir = TempDir::new().expect("dir");
    let outside = TempDir::new().expect("outside");
    let secret = outside.path().join("secret.txt");
    fs::write(&secret, b"do not read").expect("secret");

    let tree = dir.path().join("tree");
    fs::create_dir_all(tree.join("sub")).expect("tree");
    fs::write(tree.join("ok.txt"), b"ok").expect("ok");

    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(&secret, tree.join("link.txt")).expect("symlink");
        let out = dir.path().join("with_link.zip");
        let err = compress_to_zip(
            &CompressRequest::new(vec![local(&tree)], local(&out)),
            &mut |_| {},
            &CancelToken::new(),
        )
        .expect_err("symlink inside tree must be refused");
        assert!(matches!(err, CompressError::SymlinkRefused(_)));
        assert!(!out.exists());
        assert!(temp_leftovers(dir.path()).is_empty());
        fs::remove_file(tree.join("link.txt")).expect("rm link");

        let fifo_path = tree.join("pipe.fifo");
        if std::process::Command::new("mkfifo")
            .arg(&fifo_path)
            .status()
            .is_ok_and(|s| s.success())
        {
            let out = dir.path().join("with_fifo.zip");
            let err_fifo = compress_to_zip(
                &CompressRequest::new(vec![local(&tree)], local(&out)),
                &mut |_| {},
                &CancelToken::new(),
            )
            .expect_err("FIFO special file must be refused");
            assert!(matches!(err_fifo, CompressError::SpecialFileRefused(_)));
            assert!(!out.exists());
            let _ = fs::remove_file(&fifo_path);
        }
    }

    for recursive_dest in [tree.join("out.zip"), tree.join("sub/deep.zip")] {
        let err = compress_to_zip(
            &CompressRequest::new(vec![local(&tree)], local(&recursive_dest)),
            &mut |_| {},
            &CancelToken::new(),
        )
        .expect_err("output inside input must be refused");
        assert!(matches!(err, CompressError::OutputInsideInput { .. }));
        assert!(!recursive_dest.exists());
    }
}

#[test]
fn safety_refusals_block_unsafe_destination_names_and_budgets() {
    let dir = TempDir::new().expect("dir");
    let tree = dir.path().join("tree");
    fs::create_dir_all(tree.join("sub")).expect("tree");
    fs::write(tree.join("ok.txt"), b"ok").expect("ok");

    let reserved = dir.path().join("CON.zip");
    let err = compress_to_zip(
        &CompressRequest::new(vec![local(&tree.join("ok.txt"))], local(&reserved)),
        &mut |_| {},
        &CancelToken::new(),
    )
    .expect_err("reserved Windows device name must be refused");
    assert!(matches!(
        err,
        CompressError::UnsafeName { .. } | CompressError::InvalidDestination(_)
    ));

    let traversal = Location::local(ProviderPath::from_text(&format!(
        "{}/../escape.zip",
        dir.path().to_str().expect("utf-8")
    )))
    .expect("traversal location");
    let err_traversal = compress_to_zip(
        &CompressRequest::new(vec![local(&tree.join("ok.txt"))], traversal),
        &mut |_| {},
        &CancelToken::new(),
    )
    .expect_err("traversal destination must be refused");
    assert!(matches!(err_traversal, CompressError::UnsafeName { .. }));
    assert!(!dir.path().parent().expect("p").join("escape.zip").exists());

    let dotdot = Location::local(ProviderPath::from_text(&format!(
        "{}/..",
        dir.path().to_str().expect("utf-8")
    )))
    .expect("dotdot location");
    assert!(
        compress_to_zip(
            &CompressRequest::new(vec![local(&tree.join("ok.txt"))], dotdot),
            &mut |_| {},
            &CancelToken::new(),
        )
        .is_err()
    );

    let budget_out = dir.path().join("budget.zip");
    let err_entries = compress_to_zip(
        &CompressRequest {
            sources: vec![local(&tree)],
            target: local(&budget_out),
            limits: CompressLimits {
                max_entries: 1,
                max_bytes: 1024 * 1024,
            },
        },
        &mut |_| {},
        &CancelToken::new(),
    )
    .expect_err("entry limit must be enforced");
    assert_eq!(err_entries, CompressError::TooManyEntries { limit: 1 });

    let err_bytes = compress_to_zip(
        &CompressRequest {
            sources: vec![local(&tree.join("ok.txt"))],
            target: local(&budget_out),
            limits: CompressLimits {
                max_entries: 100,
                max_bytes: 1,
            },
        },
        &mut |_| {},
        &CancelToken::new(),
    )
    .expect_err("byte budget must be enforced");
    assert_eq!(err_bytes, CompressError::OverBudget { limit: 1 });
    assert!(!budget_out.exists());
}

fn run_and_rollback(
    ops: &LocalFs,
    plan: &navo_core::OperationPlan,
    log: &RecordingLog,
) -> (JobOutcome, Vec<(u32, StepOutcome)>) {
    let mut undo_log = RecordingLog::default();
    let mut undo_ctx = JobContext {
        ops,
        log: &mut undo_log,
        cancel: &CancelToken::new(),
        progress: &mut |_| {},
    };
    let outcome = roll_back(
        &Journaled {
            plan,
            done: &log.done,
            held: &[],
            placed: &log.placed,
            held_unreadable: false,
            unsure: None,
            unmarked_removals: None,
        },
        &mut undo_ctx,
    );
    (outcome, undo_log.undone)
}

#[test]
fn journaled_undo_removes_matching_zip_and_preserves_externally_replaced_zip() {
    let dir = TempDir::new().expect("dir");
    let src = dir.path().join("doc.txt");
    fs::write(&src, b"important source document").expect("src");
    let zip_path = dir.path().join("doc.zip");

    let sources = vec![local(&src)];
    let target = local(&zip_path);
    let plan = compress_plan(&sources, &target).expect("plan");
    let request = CompressRequest::new(sources, target);
    let ops = LocalFs::new();

    // 1. Run journaled compress -> undo removes the created ZIP when stamp matches.
    let mut log = RecordingLog::default();
    let result = {
        let mut ctx = JobContext {
            ops: &ops,
            log: &mut log,
            cancel: &CancelToken::new(),
            progress: &mut |_| {},
        };
        run_compress_job(&request, &mut ctx).expect("compress job")
    };
    assert!(zip_path.is_file());
    assert_eq!(log.done, [0]);
    assert_eq!(log.placed[0].stamp, result.stamp);

    let (outcome, undone) = run_and_rollback(&ops, &plan, &log);
    assert_eq!(outcome, JobOutcome::Done);
    assert_eq!(undone, [(0, StepOutcome::Done)]);
    assert!(
        !zip_path.exists(),
        "undo must delete matching newly created ZIP"
    );
    assert!(src.is_file(), "undo must never delete original source");

    // 2. Compress again, then replace the ZIP externally -> undo refuses and preserves it!
    let mut log2 = RecordingLog::default();
    {
        let mut ctx = JobContext {
            ops: &ops,
            log: &mut log2,
            cancel: &CancelToken::new(),
            progress: &mut |_| {},
        };
        run_compress_job(&request, &mut ctx).expect("second compress job");
    }
    let replaced_bytes = b"externally-replaced-zip-content-different-size";
    fs::write(&zip_path, replaced_bytes).expect("external replace");

    let (outcome2, undone2) = run_and_rollback(&ops, &plan, &log2);
    assert_eq!(outcome2, JobOutcome::Done);
    assert_eq!(undone2, [(0, StepOutcome::Skipped)]);
    assert_eq!(fs::read(&zip_path).expect("preserved"), replaced_bytes);
}
