//! Operation faults, Unix permission/no-follow checks, and NTFS crash-state-machine tests.
use super::*;
use std::cell::Cell;
use std::path::PathBuf;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Step {
    OpenBarrier,
    OpenStaged,
    FlushStaged,
    ReplaceStaged,
    FlushAfterRename,
    FlushBarrier,
}

struct TraceOps {
    calls: Vec<Step>,
    barrier_result: Option<io::Result<()>>,
    fault_at: Option<(Step, i32, bool)>,
    fault_fired: Cell<bool>,
}

impl TraceOps {
    fn new(barrier_result: io::Result<()>, fault_at: Option<(Step, i32, bool)>) -> Self {
        Self {
            calls: Vec::new(),
            barrier_result: Some(barrier_result),
            fault_at,
            fault_fired: Cell::new(false),
        }
    }

    fn record(&mut self, step: Step) -> io::Result<()> {
        self.calls.push(step);
        if let Some((at, code, persistent)) = self.fault_at
            && step == at
            && (!self.fault_fired.replace(true) || persistent)
        {
            return Err(io::Error::from_raw_os_error(code));
        }
        Ok(())
    }
}

impl DurableFsOps for TraceOps {
    type Barrier = ();
    type Staged = ();

    fn open_barrier(&mut self, _parent: &Path) -> io::Result<()> {
        self.calls.push(Step::OpenBarrier);
        if let Some(result) = self.barrier_result.take() {
            return result;
        }
        Ok(())
    }

    fn open_staged(&mut self, _barrier: Option<&()>, _source: &Path) -> io::Result<()> {
        self.record(Step::OpenStaged)
    }

    fn flush_staged(&mut self, _staged: &mut ()) -> io::Result<()> {
        self.record(Step::FlushStaged)
    }

    fn replace_staged(
        &mut self,
        _barrier: Option<&()>,
        _staged: &mut (),
        _src: &Path,
        _dst: &Path,
    ) -> io::Result<()> {
        self.record(Step::ReplaceStaged)
    }

    fn flush_after_rename(&mut self, _staged: &mut ()) -> io::Result<()> {
        self.record(Step::FlushAfterRename)
    }

    fn flush_barrier(&mut self, _barrier: ()) -> io::Result<()> {
        self.record(Step::FlushBarrier)
    }
}

fn access_denied_error() -> io::Error {
    #[cfg(windows)]
    {
        io::Error::from_raw_os_error(5)
    }
    #[cfg(not(windows))]
    {
        io::Error::new(
            io::ErrorKind::PermissionDenied,
            "Access is denied. (os error 5)",
        )
    }
}

#[test]
fn durable_replace_propagates_faults_without_fallback() {
    let source = PathBuf::from("/dir/.target.tmp");
    let target = PathBuf::from("/dir/target.bin");
    let steps = [
        Step::OpenBarrier,
        Step::OpenStaged,
        Step::FlushStaged,
        Step::ReplaceStaged,
        Step::FlushBarrier,
    ];
    for (fault_step, code) in [
        (Some(Step::OpenBarrier), 5),
        (Some(Step::OpenBarrier), 32),
        (Some(Step::OpenStaged), 5),
        (Some(Step::FlushStaged), 1117),
        (Some(Step::ReplaceStaged), 32),
        (Some(Step::FlushBarrier), 1117),
        (None, 0),
    ] {
        for persistent in [false, true] {
            let barrier = if fault_step == Some(Step::OpenBarrier) {
                Err(io::Error::from_raw_os_error(code))
            } else {
                Ok(())
            };
            let injected = fault_step
                .filter(|&s| s != Step::OpenBarrier)
                .map(|s| (s, code, persistent));
            let mut ops = TraceOps::new(barrier, injected);
            let result = replace_with_ops(&mut ops, &source, &target, false);
            let expected_len = fault_step
                .and_then(|s| steps.iter().position(|&item| item == s).map(|i| i + 1))
                .unwrap_or(steps.len());
            assert_eq!(
                result.err().and_then(|e| e.raw_os_error()),
                fault_step.map(|_| code),
                "fault at {fault_step:?} must propagate without retry"
            );
            assert_eq!(ops.calls, steps[..expected_len]);
        }
    }
}

#[test]
fn user_durable_replace_flushes_staged_and_renamed_handle_when_barrier_is_permission_denied() {
    let source = PathBuf::from("/dir/.target.tmp");
    let target = PathBuf::from("/dir/target.bin");
    let mut ops = TraceOps::new(Err(access_denied_error()), None);
    let result = replace_with_ops(&mut ops, &source, &target, true);
    assert!(
        result.is_ok(),
        "barrier PermissionDenied must proceed with staged + post-rename flushes: {result:?}"
    );
    assert_eq!(
        ops.calls,
        vec![
            Step::OpenBarrier,
            Step::OpenStaged,
            Step::FlushStaged,
            Step::ReplaceStaged,
            Step::FlushAfterRename,
        ],
        "staged handle flush must precede rename and post-rename flush must run without volume barrier"
    );
}

#[test]
fn user_durable_replace_stops_before_rename_if_staged_flush_fails() {
    let source = PathBuf::from("/dir/.target.tmp");
    let target = PathBuf::from("/dir/target.bin");
    let mut ops = TraceOps::new(
        Err(access_denied_error()),
        Some((Step::FlushStaged, 1117, true)),
    );
    let error =
        replace_with_ops(&mut ops, &source, &target, true).expect_err("staged flush must fail");
    assert_eq!(error.raw_os_error(), Some(1117));
    assert_eq!(
        ops.calls,
        vec![Step::OpenBarrier, Step::OpenStaged, Step::FlushStaged],
        "rename must never execute when staged flush fails"
    );
}

#[test]
fn user_durable_replace_propagates_post_rename_flush_failure() {
    let source = PathBuf::from("/dir/.target.tmp");
    let target = PathBuf::from("/dir/target.bin");
    let mut ops = TraceOps::new(
        Err(access_denied_error()),
        Some((Step::FlushAfterRename, 1117, true)),
    );
    let error = replace_with_ops(&mut ops, &source, &target, true)
        .expect_err("post-rename flush failure must propagate");
    assert_eq!(error.raw_os_error(), Some(1117));
    assert_eq!(
        ops.calls,
        vec![
            Step::OpenBarrier,
            Step::OpenStaged,
            Step::FlushStaged,
            Step::ReplaceStaged,
            Step::FlushAfterRename,
        ]
    );
}

#[test]
fn user_durable_replace_propagates_replace_permission_denied_after_barrier_denied() {
    let source = PathBuf::from("/dir/.target.tmp");
    let target = PathBuf::from("/dir/target.bin");
    struct DeniedReplaceOps {
        calls: Vec<Step>,
    }
    impl DurableFsOps for DeniedReplaceOps {
        type Barrier = ();
        type Staged = ();
        fn open_barrier(&mut self, _parent: &Path) -> io::Result<()> {
            self.calls.push(Step::OpenBarrier);
            Err(access_denied_error())
        }
        fn open_staged(&mut self, _barrier: Option<&()>, _source: &Path) -> io::Result<()> {
            self.calls.push(Step::OpenStaged);
            Ok(())
        }
        fn flush_staged(&mut self, _staged: &mut ()) -> io::Result<()> {
            self.calls.push(Step::FlushStaged);
            Ok(())
        }
        fn replace_staged(
            &mut self,
            _barrier: Option<&()>,
            _staged: &mut (),
            _s: &Path,
            _t: &Path,
        ) -> io::Result<()> {
            self.calls.push(Step::ReplaceStaged);
            Err(access_denied_error())
        }
        fn flush_after_rename(&mut self, _staged: &mut ()) -> io::Result<()> {
            self.calls.push(Step::FlushAfterRename);
            Ok(())
        }
        fn flush_barrier(&mut self, _barrier: ()) -> io::Result<()> {
            self.calls.push(Step::FlushBarrier);
            Ok(())
        }
    }
    let mut denied = DeniedReplaceOps { calls: Vec::new() };
    let error = replace_with_ops(&mut denied, &source, &target, true)
        .expect_err("target ACL PermissionDenied during replace must propagate");
    assert_eq!(error.kind(), io::ErrorKind::PermissionDenied);
    #[cfg(windows)]
    assert_eq!(error.raw_os_error(), Some(5));
    assert_eq!(
        denied.calls,
        vec![
            Step::OpenBarrier,
            Step::OpenStaged,
            Step::FlushStaged,
            Step::ReplaceStaged,
        ],
        "replace runs after staged flush and stops before post-rename flush on target ACL error"
    );
}

#[test]
fn user_durable_replace_stops_before_staged_open_on_non_permission_barrier_faults() {
    let source = PathBuf::from("/dir/.target.tmp");
    let target = PathBuf::from("/dir/target.bin");
    for code in [32, 17] {
        let mut ops = TraceOps::new(Err(io::Error::from_raw_os_error(code)), None);
        let error = replace_with_ops(&mut ops, &source, &target, true)
            .expect_err("non-PermissionDenied barrier fault must propagate");
        assert_eq!(error.raw_os_error(), Some(code));
        assert_eq!(
            ops.calls,
            vec![Step::OpenBarrier],
            "non-PermissionDenied barrier fault {code} must stop before open_staged"
        );
    }
}

#[test]
fn user_durable_replace_propagates_flush_faults_after_barrier_succeeds() {
    let source = PathBuf::from("/dir/.target.tmp");
    let target = PathBuf::from("/dir/target.bin");
    let mut ops = TraceOps::new(Ok(()), Some((Step::FlushBarrier, 1117, true)));
    let error = replace_with_ops(&mut ops, &source, &target, true)
        .expect_err("flush fault after Ok(barrier) must propagate");
    assert_eq!(error.raw_os_error(), Some(1117));
    assert_eq!(
        ops.calls,
        vec![
            Step::OpenBarrier,
            Step::OpenStaged,
            Step::FlushStaged,
            Step::ReplaceStaged,
            Step::FlushBarrier,
        ]
    );
}

#[test]
fn user_durable_replace_replaces_sibling_and_rejects_invalid_paths() {
    let dir = tempfile::tempdir().expect("tempdir");
    let other_dir = tempfile::tempdir().expect("other tempdir");
    let target = dir.path().join("target.bin");
    let source = dir.path().join(".target.tmp");
    let cross_dir = other_dir.path().join(".cross.tmp");
    fs::write(&target, b"old").expect("write target");
    fs::write(&source, b"new").expect("write source");
    fs::write(&cross_dir, b"other").expect("write cross-dir");

    let same = native_replace_user_durable(&target, &target).expect_err("same path rejected");
    assert_eq!(same.kind(), io::ErrorKind::InvalidInput);

    let cross = native_replace_user_durable(&cross_dir, &target).expect_err("cross dir rejected");
    assert_eq!(cross.kind(), io::ErrorKind::InvalidInput);

    native_replace_user_durable(&source, &target).expect("replace sibling");
    assert_eq!(fs::read(&target).expect("read replaced"), b"new");
    assert!(!source.exists());
}

#[cfg(unix)]
#[test]
fn unix_durable_replace_rejects_symlink_and_directory_sources() {
    use std::os::unix::fs::symlink;

    let dir = tempfile::tempdir().expect("tempdir");
    let target = dir.path().join("target.bin");
    let real_file = dir.path().join("real.bin");
    let link_source = dir.path().join(".link.tmp");
    let dir_source = dir.path().join(".subdir.tmp");
    fs::write(&target, b"old").expect("write target");
    fs::write(&real_file, b"redirected").expect("write real");
    symlink(&real_file, &link_source).expect("create symlink");
    fs::create_dir(&dir_source).expect("create dir");

    let link_err =
        native_replace_durable(&link_source, &target).expect_err("symlink source must be rejected");
    assert_ne!(link_err.kind(), io::ErrorKind::NotFound);
    assert_eq!(fs::read(&target).expect("target intact"), b"old");

    let dir_err = native_replace_durable(&dir_source, &target)
        .expect_err("directory source must be rejected");
    assert_eq!(dir_err.kind(), io::ErrorKind::InvalidInput);
    assert_eq!(fs::read(&target).expect("target intact"), b"old");
}

#[cfg(unix)]
fn create_test_fifo(path: &Path, mode: u32) {
    #[cfg(not(target_os = "macos"))]
    {
        use rustix::fs::{CWD, Mode, mkfifoat};
        mkfifoat(CWD, path, Mode::from_raw_mode(mode as rustix::fs::RawMode)).expect("create fifo");
    }
    #[cfg(target_os = "macos")]
    {
        use std::os::unix::fs::PermissionsExt;
        let status = std::process::Command::new("mkfifo")
            .arg(path)
            .status()
            .expect("spawn mkfifo");
        assert!(status.success(), "mkfifo failed: {status}");
        fs::set_permissions(path, fs::Permissions::from_mode(mode)).expect("chmod fifo");
    }
}

#[cfg(unix)]
#[test]
fn unix_durable_replace_rejects_fifo_without_blocking() {
    use std::os::unix::fs::MetadataExt;
    use std::sync::mpsc;
    use std::time::Duration;

    let dir = tempfile::tempdir().expect("tempdir");
    let target = dir.path().join("target.bin");
    fs::write(&target, b"old").expect("write target");
    let old_target_ino = fs::symlink_metadata(&target).expect("target meta").ino();

    for (name, mode) in [(".staged-rw.fifo", 0o600), (".staged-wo.fifo", 0o200)] {
        let fifo = dir.path().join(name);
        create_test_fifo(&fifo, mode);
        let (tx, rx) = mpsc::channel();
        let fifo_arg = fifo.clone();
        let target_arg = target.clone();
        let worker = std::thread::spawn(move || {
            let _ = tx.send(native_replace_durable(&fifo_arg, &target_arg));
        });
        let result = rx
            .recv_timeout(Duration::from_secs(2))
            .unwrap_or_else(|_| panic!("FIFO ({mode:#o}) replace blocked past 2s timeout"));
        worker.join().expect("FIFO worker thread must not panic");
        let err = result.expect_err("FIFO source must be rejected without blocking");
        if mode == 0o600 {
            assert_eq!(err.kind(), io::ErrorKind::InvalidInput);
        } else {
            assert_ne!(err.kind(), io::ErrorKind::NotFound);
        }
        assert_eq!(fs::read(&target).expect("target intact"), b"old");
        assert_eq!(
            fs::symlink_metadata(&target).expect("target meta").ino(),
            old_target_ino
        );
    }
}

#[cfg(unix)]
fn extract_preserved_rel_path(err: &io::Error) -> PathBuf {
    let msg = err.to_string();
    let (_, rest) = msg
        .rsplit_once("preserved relative to pinned parent directory as ")
        .unwrap_or_else(|| panic!("expected qualified preserved path in error: {msg}"));
    let (rel, qualifier) = rest
        .split_once(" (originally under ")
        .unwrap_or_else(|| panic!("expected original-parent qualifier in error: {msg}"));
    assert!(
        qualifier.contains("current path may differ if an ancestor directory was renamed"),
        "expected ancestor-rename caveat in preservation error: {msg}"
    );
    PathBuf::from(rel)
}

#[cfg(unix)]
fn list_stage_dirs(dir: &Path) -> Vec<PathBuf> {
    fs::read_dir(dir)
        .expect("read dir")
        .filter_map(|e| e.ok())
        .filter(|e| e.file_name().to_string_lossy().starts_with(".navo-stage-"))
        .map(|e| e.path())
        .collect()
}

#[cfg(unix)]
#[test]
fn unix_quarantine_detects_mid_protocol_substitution_without_touching_target() {
    use std::io::Write;
    use std::os::unix::fs::MetadataExt;

    let dir = tempfile::tempdir().expect("tempdir");
    let target = dir.path().join("target.bin");
    let source = dir.path().join(".staged.tmp");
    let attacker = dir.path().join(".attacker.tmp");
    fs::write(&target, b"old").expect("write target");
    let old_target_ino = fs::symlink_metadata(&target).expect("target meta").ino();

    let mut file = create_staged_sibling(&source).expect("create staged");
    file.write_all(b"trusted").expect("write staged");
    file.sync_all().expect("sync staged");
    fs::write(&attacker, b"attacker-swapped-mid-race").expect("write attacker");

    let parent_dir = unix::open_barrier(dir.path()).expect("open parent");
    let staged = unix::adopt_staged(file).expect("adopt staged");

    // Pre-check sees the genuine `source`; swap happens right before the quarantine move.
    let mut swap = || fs::rename(&attacker, &source);
    let mut hooks = unix::ReplaceHooks {
        before_quarantine_move: Some(&mut swap),
        ..unix::ReplaceHooks::default()
    };
    let err = unix::replace_staged_with_hooks(&parent_dir, &staged, &source, &target, &mut hooks)
        .expect_err("mid-protocol substitution must fail inside quarantine dir");
    assert!(err.to_string().contains("substituted"));
    assert_eq!(
        fs::read(&target).expect("original target survives mid-protocol substitution"),
        b"old"
    );
    assert_eq!(
        fs::symlink_metadata(&target).expect("target meta").ino(),
        old_target_ino
    );
    assert_eq!(
        fs::read(&source).expect("foreign entry restored without clobbering"),
        b"attacker-swapped-mid-race"
    );
    let stage_dirs = list_stage_dirs(dir.path());
    assert!(stage_dirs.is_empty(), "staging dir leaked: {stage_dirs:?}");
}

#[cfg(unix)]
#[test]
fn unix_quarantine_preserves_substituted_file_and_dir_when_restore_collides() {
    use std::io::Write;
    use std::os::unix::fs::MetadataExt;

    for is_dir in [false, true] {
        let dir = tempfile::tempdir().expect("tempdir");
        let target = dir.path().join("target.bin");
        let source = dir.path().join(".staged.tmp");
        let attacker = dir.path().join(".attacker.tmp");
        fs::write(&target, b"old").expect("write target");
        let old_target_ino = fs::symlink_metadata(&target).expect("target meta").ino();

        let mut file = create_staged_sibling(&source).expect("create staged");
        file.write_all(b"trusted").expect("write staged");
        file.sync_all().expect("sync staged");
        if is_dir {
            fs::create_dir(&attacker).expect("create attacker dir");
            fs::write(attacker.join("child.txt"), b"keep-me").expect("write attacker child");
        } else {
            fs::write(&attacker, b"attacker-file-bytes").expect("write attacker");
        }

        let parent_dir = unix::open_barrier(dir.path()).expect("open parent");
        let staged = unix::adopt_staged(file).expect("adopt staged");

        let mut swap = || {
            fs::remove_file(&source)?;
            fs::rename(&attacker, &source)
        };
        let mut recreate = |_stage_path: &Path| fs::write(&source, b"new-occupant");
        let mut hooks = unix::ReplaceHooks {
            before_quarantine_move: Some(&mut swap),
            after_quarantine_move: Some(&mut recreate),
            ..unix::ReplaceHooks::default()
        };
        let err =
            unix::replace_staged_with_hooks(&parent_dir, &staged, &source, &target, &mut hooks)
                .expect_err("substituted collision must fail and preserve quarantined entry");
        assert!(err.to_string().contains("substituted"), "err: {err}");
        assert_eq!(fs::read(&target).expect("target intact"), b"old");
        assert_eq!(
            fs::symlink_metadata(&target).expect("target meta").ino(),
            old_target_ino
        );
        assert_eq!(
            fs::read(&source).expect("new occupant intact"),
            b"new-occupant"
        );

        let preserved = dir.path().join(extract_preserved_rel_path(&err));
        if is_dir {
            assert_eq!(
                fs::read(preserved.join("child.txt")).expect("preserved dir child intact"),
                b"keep-me"
            );
        } else {
            assert_eq!(
                fs::read(&preserved).expect("preserved quarantined file intact"),
                b"attacker-file-bytes"
            );
        }
    }
}

#[cfg(unix)]
#[test]
fn unix_target_rename_failure_preserves_genuine_staged_file_when_restore_collides() {
    use std::io::Write;

    let dir = tempfile::tempdir().expect("tempdir");
    let target_dir = dir.path().join("target-is-dir");
    let source = dir.path().join(".staged.tmp");
    fs::create_dir(&target_dir).expect("create target dir");

    let mut file = create_staged_sibling(&source).expect("create staged");
    file.write_all(b"genuine-staged-payload")
        .expect("write staged");
    file.sync_all().expect("sync staged");

    let parent_dir = unix::open_barrier(dir.path()).expect("open parent");
    let staged = unix::adopt_staged(file).expect("adopt staged");

    let mut recreate = |_stage_path: &Path| fs::write(&source, b"concurrent-new-source");
    let mut hooks = unix::ReplaceHooks {
        after_quarantine_move: Some(&mut recreate),
        ..unix::ReplaceHooks::default()
    };
    let err =
        unix::replace_staged_with_hooks(&parent_dir, &staged, &source, &target_dir, &mut hooks)
            .expect_err("target dir replace with restore collision must preserve genuine staged");
    assert!(target_dir.is_dir(), "target directory must remain intact");
    assert_eq!(
        fs::read(&source).expect("concurrent occupant must not be clobbered"),
        b"concurrent-new-source"
    );
    let preserved = dir.path().join(extract_preserved_rel_path(&err));
    assert_eq!(
        fs::read(&preserved).expect("genuine staged file must survive restore collision"),
        b"genuine-staged-payload"
    );
}

#[cfg(unix)]
#[test]
fn unix_restore_via_linkat_never_unlinks_quarantined_entry_on_collision() {
    use std::ffi::OsStr;
    use std::os::unix::fs::MetadataExt;

    let dir = tempfile::tempdir().expect("tempdir");
    let stage = dir.path().join(".stage");
    fs::create_dir(&stage).expect("create stage");
    let quarantined = stage.join(unix::STAGED_ENTRY);
    let source = dir.path().join(".staged.tmp");
    fs::write(&quarantined, b"quarantined-bytes").expect("write quarantined");
    fs::write(&source, b"existing-source").expect("write existing source");
    let quarantined_ino = fs::symlink_metadata(&quarantined).expect("meta").ino();

    let parent_fd = unix::open_barrier(dir.path()).expect("open parent");
    let stage_fd = unix::open_barrier(&stage).expect("open stage");

    let err = unix::restore_entry_via_linkat(&stage_fd, &parent_fd, OsStr::new(".staged.tmp"))
        .expect_err("linkat collision must fail");
    assert_eq!(err.kind(), io::ErrorKind::AlreadyExists);
    assert_eq!(
        fs::read(&quarantined).expect("quarantined file must NOT be unlinked on linkat error"),
        b"quarantined-bytes"
    );
    assert_eq!(
        fs::symlink_metadata(&quarantined).expect("meta").ino(),
        quarantined_ino
    );
    assert_eq!(
        fs::read(&source).expect("existing source intact"),
        b"existing-source"
    );

    fs::remove_file(&source).expect("clear collision");
    unix::restore_entry_via_linkat(&stage_fd, &parent_fd, OsStr::new(".staged.tmp"))
        .expect("linkat restore succeeds when source name is free");
    assert!(
        !quarantined.exists(),
        "staged entry unlinked only after linkat succeeded"
    );
    assert_eq!(
        fs::read(&source).expect("restored bytes"),
        b"quarantined-bytes"
    );
    assert_eq!(
        fs::symlink_metadata(&source).expect("meta").ino(),
        quarantined_ino
    );
}

#[cfg(unix)]
#[test]
fn unix_durable_replace_handles_hard_linked_source_and_target_same_inode() {
    use std::os::unix::fs::MetadataExt;

    let dir = tempfile::tempdir().expect("tempdir");
    let target = dir.path().join("target.bin");
    let source = dir.path().join(".staged-link.tmp");
    fs::write(&target, b"shared-inode-bytes").expect("write target");
    fs::hard_link(&target, &source).expect("hard link source to target");
    let shared_ino = fs::symlink_metadata(&target).expect("target meta").ino();

    native_replace_durable(&source, &target)
        .expect("same-inode hard-linked source and target must succeed without leaking stage dir");
    assert_eq!(
        fs::read(&target).expect("target intact"),
        b"shared-inode-bytes"
    );
    assert_eq!(
        fs::symlink_metadata(&target).expect("target meta").ino(),
        shared_ino
    );
    assert!(!source.exists(), "duplicate staged link must be removed");
    assert!(
        list_stage_dirs(dir.path()).is_empty(),
        "staging dir must not leak"
    );

    // Also verify handle-retaining entry point with hard-linked source and target.
    fs::hard_link(&target, &source).expect("re-link source to target");
    let open_source = fs::File::open(&source).expect("open hard-linked source");
    native_replace_durable_file(open_source, &source, &target)
        .expect("handle-retaining same-inode replace must succeed");
    assert_eq!(
        fs::read(&target).expect("target intact"),
        b"shared-inode-bytes"
    );
    assert_eq!(
        fs::symlink_metadata(&target).expect("target meta").ino(),
        shared_ino
    );
    assert!(!source.exists());
    assert!(list_stage_dirs(dir.path()).is_empty());
}

#[cfg(unix)]
#[test]
fn unix_stage_dir_cleanup_after_replace_verifies_identity_and_skips_foreign_dir() {
    use std::io::Write;
    use std::os::unix::fs::MetadataExt;

    let dir = tempfile::tempdir().expect("tempdir");
    let target = dir.path().join("target.bin");
    let source = dir.path().join(".staged.tmp");
    let moved_stage = dir.path().join("moved-stage");
    fs::write(&target, b"old").expect("write target");

    let mut file = create_staged_sibling(&source).expect("create staged");
    file.write_all(b"new-payload").expect("write staged");
    file.sync_all().expect("sync staged");
    let staged_ino = fs::symlink_metadata(&source).expect("source meta").ino();

    let parent_dir = unix::open_barrier(dir.path()).expect("open parent");
    let staged = unix::adopt_staged(file).expect("adopt staged");

    let mut foreign_path = PathBuf::new();
    let mut foreign_ino = 0u64;
    let mut hijack_stage_name = |stage_path: &Path| {
        fs::rename(stage_path, &moved_stage)?;
        fs::create_dir(stage_path)?;
        foreign_path = stage_path.to_path_buf();
        foreign_ino = fs::symlink_metadata(stage_path)?.ino();
        Ok(())
    };
    let mut hooks = unix::ReplaceHooks {
        after_target_replace: Some(&mut hijack_stage_name),
        ..unix::ReplaceHooks::default()
    };
    unix::replace_staged_with_hooks(&parent_dir, &staged, &source, &target, &mut hooks)
        .expect("moved/replaced stage dir after target landing must not fail replacement");
    assert_eq!(fs::read(&target).expect("target replaced"), b"new-payload");
    assert_eq!(
        fs::symlink_metadata(&target).expect("target meta").ino(),
        staged_ino
    );
    assert_eq!(
        fs::symlink_metadata(&foreign_path)
            .expect("foreign directory occupying stage name must NEVER be removed")
            .ino(),
        foreign_ino
    );
}

#[cfg(unix)]
#[test]
fn unix_stage_dir_drop_after_error_verifies_identity_and_skips_foreign_dir() {
    use std::io::Write;
    use std::os::unix::fs::MetadataExt;

    let drop_dir = tempfile::tempdir().expect("tempdir");
    let target_dir = drop_dir.path().join("target-is-dir");
    let drop_source = drop_dir.path().join(".staged.tmp");
    let moved_drop_stage = drop_dir.path().join("moved-drop-stage");
    fs::create_dir(&target_dir).expect("create target dir");
    let mut drop_file = create_staged_sibling(&drop_source).expect("create staged");
    drop_file.write_all(b"keep-source").expect("write staged");
    drop_file.sync_all().expect("sync staged");
    let drop_parent = unix::open_barrier(drop_dir.path()).expect("open parent");
    let drop_staged = unix::adopt_staged(drop_file).expect("adopt staged");

    let mut drop_foreign_path = PathBuf::new();
    let mut drop_foreign_ino = 0u64;
    let mut hijack_before_error = |stage_path: &Path| {
        fs::rename(stage_path, &moved_drop_stage)?;
        fs::create_dir(stage_path)?;
        drop_foreign_path = stage_path.to_path_buf();
        drop_foreign_ino = fs::symlink_metadata(stage_path)?.ino();
        Ok(())
    };
    let mut drop_hooks = unix::ReplaceHooks {
        after_quarantine_move: Some(&mut hijack_before_error),
        ..unix::ReplaceHooks::default()
    };
    let err = unix::replace_staged_with_hooks(
        &drop_parent,
        &drop_staged,
        &drop_source,
        &target_dir,
        &mut drop_hooks,
    )
    .expect_err("target dir replace must fail");
    assert_ne!(err.kind(), io::ErrorKind::NotFound);
    assert_eq!(
        fs::read(&drop_source).expect("source restored"),
        b"keep-source"
    );
    assert_eq!(
        fs::symlink_metadata(&drop_foreign_path)
            .expect("Drop must NEVER delete a foreign directory occupying stage name")
            .ino(),
        drop_foreign_ino
    );
}

#[cfg(target_os = "linux")]
fn posix_acl_xattr_with_extra_user(uid: u32, mask_perm: u16) -> Vec<u8> {
    let mut buf = Vec::with_capacity(4 + 5 * 8);
    buf.extend_from_slice(&2u32.to_le_bytes());
    for (tag, perm, id) in [
        (0x01u16, 7u16, u32::MAX),      // ACL_USER_OBJ: rwx
        (0x02u16, 7u16, uid),           // ACL_USER: rwx
        (0x04u16, 0u16, u32::MAX),      // ACL_GROUP_OBJ: ---
        (0x10u16, mask_perm, u32::MAX), // ACL_MASK
        (0x20u16, 0u16, u32::MAX),      // ACL_OTHER: ---
    ] {
        buf.extend_from_slice(&tag.to_le_bytes());
        buf.extend_from_slice(&perm.to_le_bytes());
        buf.extend_from_slice(&id.to_le_bytes());
    }
    buf
}

#[cfg(target_os = "linux")]
#[test]
fn linux_exclusive_stage_dir_rejects_extended_and_inherited_posix_acls() {
    use rustix::fs::{XattrFlags, fsetxattr};
    use std::io::Write;
    use std::os::unix::fs::{MetadataExt, PermissionsExt};

    let dir = tempfile::tempdir().expect("tempdir");
    let parent_dev = i128::from(fs::symlink_metadata(dir.path()).expect("parent meta").dev());

    // 1. Direct verification: a 0700 directory carrying `system.posix_acl_access` fails closed.
    let acl_dir = dir.path().join("mode-700-with-acl");
    fs::create_dir(&acl_dir).expect("create acl dir");
    fs::set_permissions(&acl_dir, fs::Permissions::from_mode(0o700)).expect("chmod 0700");
    let acl_fd = unix::open_barrier(&acl_dir).expect("open acl dir");
    let access_acl = posix_acl_xattr_with_extra_user(65_534, 0);
    fsetxattr(
        &acl_fd,
        "system.posix_acl_access",
        &access_acl,
        XattrFlags::empty(),
    )
    .expect("attach POSIX access ACL");
    assert_eq!(
        fs::symlink_metadata(&acl_dir).expect("meta").mode() & 0o777,
        0o700,
        "mode bits remain 0700 while extended ACL is attached"
    );
    let err = unix::verify_exclusive_stage_dir(&acl_fd, parent_dev)
        .expect_err("0700 dir with POSIX ACL must fail closed");
    assert_eq!(err.kind(), io::ErrorKind::PermissionDenied);

    // 2. End-to-end inheritance: parent carries a permissive default ACL; staging dir inherits
    // it at mkdirat time and replace fails closed before touching target or running hooks.
    let inherited_parent = dir.path().join("inherited-parent");
    fs::create_dir(&inherited_parent).expect("create inherited parent");
    let parent_fd = unix::open_barrier(&inherited_parent).expect("open parent");
    let default_acl = posix_acl_xattr_with_extra_user(65_534, 7);
    fsetxattr(
        &parent_fd,
        "system.posix_acl_default",
        &default_acl,
        XattrFlags::empty(),
    )
    .expect("attach POSIX default ACL");

    let target = inherited_parent.join("target.bin");
    let source = inherited_parent.join(".staged.tmp");
    fs::write(&target, b"old").expect("write target");
    let old_target_ino = fs::symlink_metadata(&target).expect("target meta").ino();
    let mut file = create_staged_sibling(&source).expect("create staged");
    file.write_all(b"new").expect("write staged");
    file.sync_all().expect("sync staged");
    let staged = unix::adopt_staged(file).expect("adopt staged");

    let mut hook_ran = false;
    let mut before_move = || {
        hook_ran = true;
        Ok(())
    };
    let mut hooks = unix::ReplaceHooks {
        before_quarantine_move: Some(&mut before_move),
        ..unix::ReplaceHooks::default()
    };
    let err = unix::replace_staged_with_hooks(&parent_fd, &staged, &source, &target, &mut hooks)
        .expect_err("inherited ACL on staging dir must fail closed");
    assert_eq!(err.kind(), io::ErrorKind::PermissionDenied);
    assert!(
        !hook_ran,
        "must reject ACL before moving source or touching target"
    );
    assert_eq!(fs::read(&target).expect("target intact"), b"old");
    assert_eq!(
        fs::symlink_metadata(&target).expect("meta").ino(),
        old_target_ino
    );
    assert_eq!(fs::read(&source).expect("source intact"), b"new");
    assert!(
        list_stage_dirs(&inherited_parent).is_empty(),
        "rejected staging dir must be cleaned up"
    );
}

#[cfg(target_os = "macos")]
#[test]
fn macos_exclusive_stage_dir_rejects_inherited_permissive_acl() {
    use std::io::Write;
    use std::os::unix::fs::MetadataExt;
    use std::process::Command;

    let dir = tempfile::tempdir().expect("tempdir");
    let inherited_parent = dir.path().join("inherited-parent");
    fs::create_dir(&inherited_parent).expect("create parent");

    let status = Command::new("/bin/chmod")
        .args([
            "+a",
            "everyone allow list,search,add_file,delete_child,directory_inherit",
        ])
        .arg(&inherited_parent)
        .status()
        .expect("spawn chmod +a");
    assert!(status.success(), "chmod +a failed: {status}");

    let target = inherited_parent.join("target.bin");
    let source = inherited_parent.join(".staged.tmp");
    fs::write(&target, b"old").expect("write target");
    let old_target_ino = fs::symlink_metadata(&target).expect("target meta").ino();
    let mut file = create_staged_sibling(&source).expect("create staged");
    file.write_all(b"new").expect("write staged");
    file.sync_all().expect("sync staged");

    let parent_fd = unix::open_barrier(&inherited_parent).expect("open parent");
    let staged = unix::adopt_staged(file).expect("adopt staged");
    let mut hook_ran = false;
    let mut before_move = || {
        hook_ran = true;
        Ok(())
    };
    let mut hooks = unix::ReplaceHooks {
        before_quarantine_move: Some(&mut before_move),
        ..unix::ReplaceHooks::default()
    };
    let err = unix::replace_staged_with_hooks(&parent_fd, &staged, &source, &target, &mut hooks)
        .expect_err("inherited macOS ACL must fail closed");
    assert_eq!(err.kind(), io::ErrorKind::PermissionDenied);
    assert!(
        !hook_ran,
        "must fail before quarantine move or target touch"
    );
    assert_eq!(fs::read(&target).expect("target intact"), b"old");
    assert_eq!(
        fs::symlink_metadata(&target).expect("meta").ino(),
        old_target_ino
    );
    assert_eq!(fs::read(&source).expect("source intact"), b"new");
    // Because `inherited_parent` grants `everyone` `delete_child`, conservative retention applies
    // rather than risking a TOCTOU removal in an untrusted parent.
}

#[cfg(unix)]
#[test]
fn unix_exclusive_stage_dir_rejects_non_0700_permissions() {
    use std::os::unix::fs::{MetadataExt, PermissionsExt};

    let dir = tempfile::tempdir().expect("tempdir");
    let parent_dev = i128::from(fs::symlink_metadata(dir.path()).expect("parent meta").dev());

    for mode in [0o755, 0o777, 0o750] {
        let sub = dir.path().join(format!("mode-{mode:o}"));
        fs::create_dir(&sub).expect("create subdir");
        fs::set_permissions(&sub, fs::Permissions::from_mode(mode)).expect("chmod subdir");
        let fd = unix::open_barrier(&sub).expect("open subdir");
        let err = unix::verify_exclusive_stage_dir(&fd, parent_dev)
            .expect_err("non-0700 stage dir must fail closed");
        assert_eq!(err.kind(), io::ErrorKind::PermissionDenied);
    }

    let private = dir.path().join("mode-700");
    fs::create_dir(&private).expect("create private subdir");
    fs::set_permissions(&private, fs::Permissions::from_mode(0o700)).expect("chmod 0700");
    let fd = unix::open_barrier(&private).expect("open private subdir");
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    unix::verify_exclusive_stage_dir(&fd, parent_dev).expect("0700 owned dir must pass");
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    {
        let err = unix::verify_exclusive_stage_dir(&fd, parent_dev)
            .expect_err("other Unix platforms must fail closed without ACL verification");
        assert_eq!(err.kind(), io::ErrorKind::PermissionDenied);
    }
}

#[cfg(unix)]
#[test]
fn unix_acl_classifier_fails_closed_on_unsupported_and_unexpected_errors() {
    // macOS ACL classifier: ONLY ENOENT proves supported absence; ENOTSUP/EOPNOTSUPP fail closed.
    const DARWIN_ENOENT: i32 = 2;
    const DARWIN_ENOTSUP: i32 = 45;
    const DARWIN_EOPNOTSUPP: i32 = 102;
    const DARWIN_EIO: i32 = 5;
    const DARWIN_EACCES: i32 = 13;

    unix::classify_macos_acl_null_errno(io::Error::from_raw_os_error(DARWIN_ENOENT), DARWIN_ENOENT)
        .expect("ENOENT is supported absence on macOS");
    for code in [DARWIN_ENOTSUP, DARWIN_EOPNOTSUPP, DARWIN_EIO, DARWIN_EACCES] {
        let err =
            unix::classify_macos_acl_null_errno(io::Error::from_raw_os_error(code), DARWIN_ENOENT)
                .expect_err("unsupported or unexpected macOS ACL query must fail closed");
        assert_eq!(err.kind(), io::ErrorKind::PermissionDenied);
    }
    let no_code = unix::classify_macos_acl_null_errno(io::Error::other("synthetic"), DARWIN_ENOENT)
        .expect_err("error without errno must fail closed");
    assert_eq!(no_code.kind(), io::ErrorKind::PermissionDenied);
}

#[cfg(target_os = "linux")]
#[test]
fn linux_acl_classifier_fails_closed_on_unknown_fs_even_for_enodata() {
    use rustix::io::Errno;

    const FUSE_SUPER_MAGIC: u64 = 0x6573_5546;
    const NFS_SUPER_MAGIC: u64 = 0x0000_6969;
    const SMB2_SUPER_MAGIC: u64 = 0xFE53_4D42;
    const ZFS_SUPER_MAGIC: u64 = 0x2FC1_2FC1;
    const UNKNOWN_MAGIC: u64 = 0xDEAD_BEEF;
    const ALL_ACL_XATTRS: [&str; 4] = [
        "system.posix_acl_access",
        "system.posix_acl_default",
        "system.nfs4_acl",
        "system.richacl",
    ];

    let present =
        unix::classify_linux_acl_xattr("system.posix_acl_access", Ok(28), unix::EXT4_SUPER_MAGIC)
            .expect_err("present ACL must fail closed");
    assert_eq!(present.kind(), io::ErrorKind::PermissionDenied);

    for local_fs in [
        unix::EXT4_SUPER_MAGIC,
        unix::TMPFS_MAGIC,
        unix::RAMFS_MAGIC,
        unix::BTRFS_SUPER_MAGIC,
        unix::XFS_SUPER_MAGIC,
        unix::F2FS_SUPER_MAGIC,
        unix::OVERLAYFS_SUPER_MAGIC,
    ] {
        for attr in ALL_ACL_XATTRS {
            unix::classify_linux_acl_xattr(attr, Err(Errno::NODATA), local_fs)
                .expect("whitelisted local POSIX-only FS may return ENODATA");
        }
        for errno in [Errno::OPNOTSUPP, Errno::NOSYS] {
            unix::classify_linux_acl_xattr("system.nfs4_acl", Err(errno), local_fs)
                .expect("whitelisted local POSIX-only FS may return OPNOTSUPP/NOSYS");
        }
    }

    for remote_or_unknown in [
        FUSE_SUPER_MAGIC,
        NFS_SUPER_MAGIC,
        SMB2_SUPER_MAGIC,
        ZFS_SUPER_MAGIC,
        UNKNOWN_MAGIC,
    ] {
        for attr in ALL_ACL_XATTRS {
            let err = unix::classify_linux_acl_xattr(attr, Err(Errno::NODATA), remote_or_unknown)
                .expect_err("ENODATA on non-local/FUSE/unknown FS must fail closed");
            assert_eq!(err.kind(), io::ErrorKind::PermissionDenied);
        }
        for errno in [Errno::OPNOTSUPP, Errno::NOSYS] {
            let err = unix::classify_linux_acl_xattr(
                "system.posix_acl_access",
                Err(errno),
                remote_or_unknown,
            )
            .expect_err("unsupported ACL query on non-local/unknown FS must fail closed");
            assert_eq!(err.kind(), io::ErrorKind::PermissionDenied);
        }
    }

    for unexpected in [Errno::IO, Errno::ACCESS, Errno::INVAL, Errno::RANGE] {
        let err = unix::classify_linux_acl_xattr(
            "system.posix_acl_access",
            Err(unexpected),
            unix::EXT4_SUPER_MAGIC,
        )
        .expect_err("unexpected xattr query error must fail closed even on ext4");
        assert_eq!(err.kind(), io::ErrorKind::PermissionDenied);
    }
}

#[cfg(unix)]
#[test]
fn unix_parent_safety_classification_and_sticky_dir_cleanup() {
    use std::os::unix::fs::PermissionsExt;

    let dir = tempfile::tempdir().expect("tempdir");
    for (name, mode, expected) in [
        ("private-700", 0o700, true),
        ("owner-write-755", 0o755, true),
        ("sticky-1777", 0o1777, true),
        ("shared-777", 0o777, false),
        ("group-write-775", 0o775, false),
    ] {
        let p = dir.path().join(name);
        fs::create_dir(&p).expect("create dir");
        fs::set_permissions(&p, fs::Permissions::from_mode(mode)).expect("chmod");
        let fd = unix::open_barrier(&p).expect("open dir");
        assert_eq!(
            unix::test_parent_prevents_foreign_swap(&fd),
            expected,
            "unexpected parent safety classification for {name} ({mode:o})"
        );
    }

    #[cfg(target_os = "linux")]
    {
        use rustix::fs::{XattrFlags, fsetxattr};
        let acl_parent = dir.path().join("parent-755-with-access-acl");
        fs::create_dir(&acl_parent).expect("create acl parent");
        fs::set_permissions(&acl_parent, fs::Permissions::from_mode(0o755)).expect("chmod 0755");
        let acl_fd = unix::open_barrier(&acl_parent).expect("open acl parent");
        let access_acl = posix_acl_xattr_with_extra_user(65_534, 7);
        fsetxattr(
            &acl_fd,
            "system.posix_acl_access",
            &access_acl,
            XattrFlags::empty(),
        )
        .expect("attach POSIX access ACL to parent");
        assert!(
            !unix::test_parent_prevents_foreign_swap(&acl_fd),
            "0755 parent carrying an extended access ACL must be treated as untrusted"
        );
    }

    // Sticky directory owned by euid safely removes its empty stage dir after replace.
    let sticky = dir.path().join("sticky-1777");
    let sticky_target = sticky.join("target.bin");
    let sticky_source = sticky.join(".staged.tmp");
    fs::write(&sticky_target, b"old").expect("write target");
    fs::write(&sticky_source, b"new").expect("write source");
    native_replace_durable(&sticky_source, &sticky_target).expect("sticky replace");
    assert!(list_stage_dirs(&sticky).is_empty());
}

#[cfg(unix)]
#[test]
fn unix_stage_dir_cleanup_never_deletes_foreign_dir_swapped_between_verify_and_remove() {
    use std::io::Write;
    use std::os::unix::fs::{MetadataExt, PermissionsExt};

    let dir = tempfile::tempdir().expect("tempdir");
    let shared = dir.path().join("shared-777");
    fs::create_dir(&shared).expect("create shared");
    fs::set_permissions(&shared, fs::Permissions::from_mode(0o777)).expect("chmod 0777");
    let parent_fd = unix::open_barrier(&shared).expect("open shared");

    // 1. After-replace cleanup in non-sticky 0777 parent: swap BETWEEN verify and remove.
    let target = shared.join("target.bin");
    let source = shared.join(".staged.tmp");
    let moved_stage = shared.join("moved-after-replace");
    fs::write(&target, b"old").expect("write target");
    let mut file = create_staged_sibling(&source).expect("create staged");
    file.write_all(b"new-shared").expect("write staged");
    file.sync_all().expect("sync staged");
    let staged = unix::adopt_staged(file).expect("adopt staged");

    let mut foreign_path = PathBuf::new();
    let mut foreign_ino = 0u64;
    let mut swap_between = |stage_path: &Path| {
        fs::rename(stage_path, &moved_stage)?;
        fs::create_dir(stage_path)?;
        foreign_path = stage_path.to_path_buf();
        foreign_ino = fs::symlink_metadata(stage_path)?.ino();
        Ok(())
    };
    let mut hooks = unix::ReplaceHooks {
        before_stage_dir_remove: Some(&mut swap_between),
        ..unix::ReplaceHooks::default()
    };
    unix::replace_staged_with_hooks(&parent_fd, &staged, &source, &target, &mut hooks)
        .expect("replace succeeds");
    assert_eq!(fs::read(&target).expect("target"), b"new-shared");
    assert_eq!(
        fs::symlink_metadata(&foreign_path)
            .expect("empty foreign dir swapped between verify and remove MUST survive")
            .ino(),
        foreign_ino
    );

    // 2. Best-effort cleanup (after target error + successful restore) in non-sticky 0777 parent.
    let target_dir = shared.join("target-is-dir");
    let source2 = shared.join(".staged2.tmp");
    let moved_stage2 = shared.join("moved-best-effort");
    fs::create_dir(&target_dir).expect("create target dir");
    let mut file2 = create_staged_sibling(&source2).expect("create staged2");
    file2.write_all(b"restore-me").expect("write staged2");
    file2.sync_all().expect("sync staged2");
    let staged2 = unix::adopt_staged(file2).expect("adopt staged2");

    let mut foreign_path2 = PathBuf::new();
    let mut foreign_ino2 = 0u64;
    let mut swap_between2 = |stage_path: &Path| {
        fs::rename(stage_path, &moved_stage2)?;
        fs::create_dir(stage_path)?;
        foreign_path2 = stage_path.to_path_buf();
        foreign_ino2 = fs::symlink_metadata(stage_path)?.ino();
        Ok(())
    };
    let mut hooks2 = unix::ReplaceHooks {
        before_stage_dir_remove: Some(&mut swap_between2),
        ..unix::ReplaceHooks::default()
    };
    let _ =
        unix::replace_staged_with_hooks(&parent_fd, &staged2, &source2, &target_dir, &mut hooks2)
            .expect_err("replacing dir fails");
    assert_eq!(fs::read(&source2).expect("source2 restored"), b"restore-me");
    assert_eq!(
        fs::symlink_metadata(&foreign_path2)
            .expect("empty foreign dir swapped before best-effort remove MUST survive")
            .ino(),
        foreign_ino2
    );
}

#[cfg(unix)]
#[test]
fn unix_stage_dir_drop_conservatively_retains_in_untrusted_non_sticky_parent() {
    use std::io::Write;
    use std::os::unix::fs::PermissionsExt;

    let dir = tempfile::tempdir().expect("tempdir");
    let shared = dir.path().join("shared-777");
    fs::create_dir(&shared).expect("create shared");
    fs::set_permissions(&shared, fs::Permissions::from_mode(0o777)).expect("chmod 0777");
    let parent_fd = unix::open_barrier(&shared).expect("open shared");

    let target = shared.join("target.bin");
    let source = shared.join(".staged3.tmp");
    fs::write(&target, b"old").expect("write target");
    let mut file = create_staged_sibling(&source).expect("create staged");
    file.write_all(b"drop-path").expect("write staged");
    file.sync_all().expect("sync staged");
    let staged = unix::adopt_staged(file).expect("adopt staged");

    let mut created_stage = PathBuf::new();
    let mut record_stage = |stage_path: &Path| {
        created_stage = stage_path.to_path_buf();
        Ok(())
    };
    let mut fail_before_move = || Err(io::Error::other("injected pre-move error"));
    let mut hooks = unix::ReplaceHooks {
        after_stage_mkdir: Some(&mut record_stage),
        before_quarantine_move: Some(&mut fail_before_move),
        ..unix::ReplaceHooks::default()
    };
    let _ = unix::replace_staged_with_hooks(&parent_fd, &staged, &source, &target, &mut hooks)
        .expect_err("injected error must fail");
    assert!(
        created_stage.is_dir(),
        "Drop must conservatively retain stage dir in non-sticky 0777 parent"
    );
}

#[cfg(unix)]
#[test]
fn unix_preservation_reports_moved_stage_dir_and_sync_errors_honestly() {
    use std::io::Write;

    // A. Moved staging directory + source collision must NOT report a nonexistent `preserved at` path.
    let dir = tempfile::tempdir().expect("tempdir");
    let target_dir = dir.path().join("target-is-dir");
    let source = dir.path().join(".staged.tmp");
    let moved_stage = dir.path().join("moved-quarantine");
    fs::create_dir(&target_dir).expect("create target dir");
    let mut file = create_staged_sibling(&source).expect("create staged");
    file.write_all(b"genuine-payload").expect("write staged");
    file.sync_all().expect("sync staged");
    let parent_fd = unix::open_barrier(dir.path()).expect("open parent");
    let staged = unix::adopt_staged(file).expect("adopt staged");

    let mut move_and_collide = |stage_path: &Path| {
        fs::rename(stage_path, &moved_stage)?;
        fs::write(&source, b"concurrent-occupant")
    };
    let mut hooks = unix::ReplaceHooks {
        after_quarantine_move: Some(&mut move_and_collide),
        ..unix::ReplaceHooks::default()
    };
    let err =
        unix::replace_staged_with_hooks(&parent_fd, &staged, &source, &target_dir, &mut hooks)
            .expect_err("target dir + restore collision must fail");
    let msg = err.to_string();
    assert!(
        !msg.contains("preserved at ")
            && !msg.contains("preserved relative to pinned parent directory"),
        "must NOT claim a preserved path when stage dir moved: {msg}"
    );
    assert!(
        msg.contains("moved or replaced") && msg.contains("cannot be guaranteed"),
        "expected honest moved-dir report: {msg}"
    );
    assert_eq!(fs::read(&source).expect("occupant"), b"concurrent-occupant");
    assert_eq!(
        fs::read(moved_stage.join(unix::STAGED_ENTRY)).expect("quarantined bytes"),
        b"genuine-payload"
    );

    // B. Injected stage/parent sync failures during preservation must be surfaced, never discarded.
    let dir2 = tempfile::tempdir().expect("tempdir");
    let target_dir2 = dir2.path().join("target-is-dir");
    let source2 = dir2.path().join(".staged.tmp");
    fs::create_dir(&target_dir2).expect("create target dir");
    let mut file2 = create_staged_sibling(&source2).expect("create staged");
    file2.write_all(b"sync-fail-payload").expect("write staged");
    file2.sync_all().expect("sync staged");
    let parent_fd2 = unix::open_barrier(dir2.path()).expect("open parent");
    let staged2 = unix::adopt_staged(file2).expect("adopt staged");

    let mut collide = |_stage_path: &Path| fs::write(&source2, b"concurrent-occupant-2");
    let mut fail_stage_sync = || Err(io::Error::other("injected stage sync EIO"));
    let mut fail_parent_sync = || Err(io::Error::other("injected parent sync EIO"));
    let mut hooks2 = unix::ReplaceHooks {
        after_quarantine_move: Some(&mut collide),
        sync_stage_dir: Some(&mut fail_stage_sync),
        sync_parent_dir: Some(&mut fail_parent_sync),
        ..unix::ReplaceHooks::default()
    };
    let err2 =
        unix::replace_staged_with_hooks(&parent_fd2, &staged2, &source2, &target_dir2, &mut hooks2)
            .expect_err("collision with sync failures must fail");
    let msg2 = err2.to_string();
    assert!(
        msg2.contains("durability not guaranteed")
            && msg2.contains("injected stage sync EIO")
            && msg2.contains("injected parent sync EIO"),
        "sync failures must be surfaced in preservation error: {msg2}"
    );
    let preserved = dir2.path().join(extract_preserved_rel_path(&err2));
    assert_eq!(
        fs::read(&preserved).expect("preserved file readable"),
        b"sync-fail-payload"
    );
}

#[cfg(unix)]
#[test]
fn unix_preservation_qualifies_path_when_parent_directory_is_renamed_and_recreated() {
    use std::io::Write;

    let root = tempfile::tempdir().expect("tempdir");
    let orig_parent = root.path().join("work");
    let renamed_parent = root.path().join("work-renamed");
    fs::create_dir(&orig_parent).expect("create orig parent");

    let target_dir = orig_parent.join("target-is-dir");
    let source = orig_parent.join(".staged.tmp");
    fs::create_dir(&target_dir).expect("create target dir");

    let mut file = create_staged_sibling(&source).expect("create staged");
    file.write_all(b"preserved-across-parent-rename")
        .expect("write staged");
    file.sync_all().expect("sync staged");

    let parent_fd = unix::open_barrier(&orig_parent).expect("open orig parent");
    let staged = unix::adopt_staged(file).expect("adopt staged");

    let mut rename_parent_and_collide = |_stage_path: &Path| {
        fs::rename(&orig_parent, &renamed_parent)?;
        fs::create_dir(&orig_parent)?;
        fs::write(
            renamed_parent.join(".staged.tmp"),
            b"new-occupant-in-renamed-parent",
        )
    };
    let mut hooks = unix::ReplaceHooks {
        after_quarantine_move: Some(&mut rename_parent_and_collide),
        ..unix::ReplaceHooks::default()
    };
    let err =
        unix::replace_staged_with_hooks(&parent_fd, &staged, &source, &target_dir, &mut hooks)
            .expect_err(
                "target dir + restore collision after parent rename must fail and preserve",
            );
    let msg = err.to_string();
    assert!(
        !msg.contains("preserved at "),
        "must NOT present original textual path as a guaranteed location: {msg}"
    );
    assert!(
        msg.contains(&orig_parent.display().to_string()),
        "error should note original parent for operator context: {msg}"
    );

    let rel_path = extract_preserved_rel_path(&err);
    let real_preserved = renamed_parent.join(&rel_path);
    let bogus_preserved = orig_parent.join(&rel_path);
    assert_eq!(
        fs::read(&real_preserved).expect("preserved file must exist under renamed real parent"),
        b"preserved-across-parent-rename"
    );
    assert!(
        !bogus_preserved.exists(),
        "preserved file must NOT exist under recreated unrelated directory"
    );
    assert!(
        list_stage_dirs(&orig_parent).is_empty(),
        "recreated unrelated directory must have zero stage dirs"
    );
    assert_eq!(
        fs::read(renamed_parent.join(".staged.tmp")).expect("colliding occupant intact"),
        b"new-occupant-in-renamed-parent"
    );
}

#[cfg(unix)]
#[test]
fn unix_same_inode_post_rename_target_substitution_restores_or_preserves_leftover() {
    // A. Same-inode no-op rename + target replaced before post-rename verify (source free):
    // leftover STAGED_ENTRY is restored to source and stage dir is cleaned up.
    let dir = tempfile::tempdir().expect("tempdir");
    let target = dir.path().join("target.bin");
    let source = dir.path().join(".staged.tmp");
    let attacker = dir.path().join(".attacker.tmp");
    fs::write(&target, b"shared-bytes").expect("write target");
    fs::hard_link(&target, &source).expect("hard link");
    fs::write(&attacker, b"concurrent-target").expect("write attacker");

    let parent_fd = unix::open_barrier(dir.path()).expect("open parent");
    let open_src = fs::File::open(&source).expect("open source");
    let staged = unix::adopt_staged(open_src).expect("adopt staged");

    let mut swap_target = |_stage_path: &Path| fs::rename(&attacker, &target);
    let mut hooks = unix::ReplaceHooks {
        before_post_rename_verify: Some(&mut swap_target),
        ..unix::ReplaceHooks::default()
    };
    let err = unix::replace_staged_with_hooks(&parent_fd, &staged, &source, &target, &mut hooks)
        .expect_err("target substitution after same-inode no-op must fail");
    assert!(err.to_string().contains("substituted"), "err: {err}");
    assert_eq!(
        fs::read(&source).expect("leftover restored to source"),
        b"shared-bytes"
    );
    assert!(
        list_stage_dirs(dir.path()).is_empty(),
        "stage dir must not remain stranded after leftover restoration"
    );

    // B. Same-inode no-op rename + target replaced + source collision:
    // leftover STAGED_ENTRY is preserved and its verified recovery path is reported.
    let dir2 = tempfile::tempdir().expect("tempdir");
    let target2 = dir2.path().join("target.bin");
    let source2 = dir2.path().join(".staged.tmp");
    let attacker2 = dir2.path().join(".attacker.tmp");
    fs::write(&target2, b"shared-bytes-2").expect("write target");
    fs::hard_link(&target2, &source2).expect("hard link");
    fs::write(&attacker2, b"concurrent-target-2").expect("write attacker");

    let parent_fd2 = unix::open_barrier(dir2.path()).expect("open parent");
    let open_src2 = fs::File::open(&source2).expect("open source");
    let staged2 = unix::adopt_staged(open_src2).expect("adopt staged");

    let mut swap_target_and_collide = |_stage_path: &Path| {
        fs::rename(&attacker2, &target2)?;
        fs::write(&source2, b"concurrent-source-2")
    };
    let mut hooks2 = unix::ReplaceHooks {
        before_post_rename_verify: Some(&mut swap_target_and_collide),
        ..unix::ReplaceHooks::default()
    };
    let err2 =
        unix::replace_staged_with_hooks(&parent_fd2, &staged2, &source2, &target2, &mut hooks2)
            .expect_err("target substitution + source collision must fail and preserve");
    assert!(err2.to_string().contains("substituted"), "err2: {err2}");
    assert_eq!(
        fs::read(&source2).expect("concurrent source intact"),
        b"concurrent-source-2"
    );
    let preserved = dir2.path().join(extract_preserved_rel_path(&err2));
    assert_eq!(
        fs::read(&preserved).expect("preserved leftover readable"),
        b"shared-bytes-2"
    );
}

#[cfg(unix)]
#[test]
fn unix_stage_dir_conservatively_retains_unverified_dir_on_post_mkdir_failure() {
    use std::io::Write;
    use std::os::unix::fs::{MetadataExt, PermissionsExt};

    // A. Protected 0700 parent: chmod 0300 right after mkdirat causes openat(O_RDONLY) to fail
    // with EACCES before (dev, ino) is pinned. Rather than executing an unverified unlinkat,
    // creation conservatively retains the empty directory.
    let dir = tempfile::tempdir().expect("tempdir");
    let target = dir.path().join("target.bin");
    let source = dir.path().join(".staged.tmp");
    fs::write(&target, b"old").expect("write target");
    let mut file = create_staged_sibling(&source).expect("create staged");
    file.write_all(b"new").expect("write staged");
    file.sync_all().expect("sync staged");
    let parent_fd = unix::open_barrier(dir.path()).expect("open parent");
    let staged = unix::adopt_staged(file).expect("adopt staged");

    let mut created_stage = PathBuf::new();
    let mut restrict_mode = |stage_path: &Path| {
        created_stage = stage_path.to_path_buf();
        fs::set_permissions(stage_path, fs::Permissions::from_mode(0o300))
    };
    let mut hooks = unix::ReplaceHooks {
        after_stage_mkdir: Some(&mut restrict_mode),
        ..unix::ReplaceHooks::default()
    };
    let err = unix::replace_staged_with_hooks(&parent_fd, &staged, &source, &target, &mut hooks)
        .expect_err("unreadable 0300 stage dir must fail openat");
    assert_eq!(err.kind(), io::ErrorKind::PermissionDenied);
    assert_eq!(fs::read(&target).expect("target intact"), b"old");
    assert_eq!(fs::read(&source).expect("source intact"), b"new");
    assert!(
        created_stage.is_dir(),
        "unverified stage dir must be conservatively retained when openat fails before pinning"
    );
    fs::set_permissions(&created_stage, fs::Permissions::from_mode(0o700))
        .expect("restore perms for tempdir cleanup");

    // B. Deterministic post-mkdirat substitution in 0700, sticky 01777, and untrusted 0777
    // parents: no unverified unlinkat runs, so a substituted directory at the stage name ALWAYS
    // survives across every parent permission mode.
    for (label, mode) in [
        ("private-700", 0o700),
        ("sticky-1777", 0o1777),
        ("shared-777", 0o777),
    ] {
        let sub = dir.path().join(label);
        fs::create_dir(&sub).expect("create parent");
        fs::set_permissions(&sub, fs::Permissions::from_mode(mode)).expect("chmod parent");
        let target2 = sub.join("target.bin");
        let source2 = sub.join(".staged.tmp");
        let moved = sub.join("moved-unverified");
        fs::write(&target2, b"old").expect("write target");
        let mut file2 = create_staged_sibling(&source2).expect("create staged");
        file2.write_all(b"new").expect("write staged");
        file2.sync_all().expect("sync staged");
        let parent_fd2 = unix::open_barrier(&sub).expect("open parent");
        let staged2 = unix::adopt_staged(file2).expect("adopt staged");

        let mut foreign_path = PathBuf::new();
        let mut foreign_ino = 0u64;
        let mut swap_and_fail = |stage_path: &Path| {
            fs::rename(stage_path, &moved)?;
            fs::create_dir(stage_path)?;
            foreign_path = stage_path.to_path_buf();
            foreign_ino = fs::symlink_metadata(stage_path)?.ino();
            Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "injected post-mkdir failure",
            ))
        };
        let mut hooks2 = unix::ReplaceHooks {
            after_stage_mkdir: Some(&mut swap_and_fail),
            ..unix::ReplaceHooks::default()
        };
        let _ =
            unix::replace_staged_with_hooks(&parent_fd2, &staged2, &source2, &target2, &mut hooks2)
                .expect_err("post-mkdir hook error must fail");
        assert_eq!(
            fs::symlink_metadata(&foreign_path)
                .unwrap_or_else(|e| panic!("swapped dir in {label} must survive: {e}"))
                .ino(),
            foreign_ino
        );
    }
}

#[cfg(unix)]
#[test]
fn unix_durable_replace_restores_source_and_cleans_stage_dir_on_target_error() {
    let dir = tempfile::tempdir().expect("tempdir");
    let target_dir = dir.path().join("target-is-dir");
    let source = dir.path().join(".staged.tmp");
    fs::create_dir(&target_dir).expect("create target dir");
    fs::write(&source, b"payload").expect("write source");

    let err = native_replace_durable(&source, &target_dir)
        .expect_err("replacing a directory with a file must fail");
    assert_ne!(err.kind(), io::ErrorKind::NotFound);
    assert_eq!(
        fs::read(&source).expect("staged source restored after replace failure"),
        b"payload"
    );
    let stage_dirs: Vec<_> = fs::read_dir(dir.path())
        .expect("read dir")
        .filter_map(|e| e.ok())
        .filter(|e| e.file_name().to_string_lossy().starts_with(".navo-stage-"))
        .collect();
    assert!(
        stage_dirs.is_empty(),
        "staging dir leaked on target error: {stage_dirs:?}"
    );
}

#[test]
fn retained_staged_handle_preserves_identity_across_substitution_before_replace() {
    use std::io::Write;

    let dir = tempfile::tempdir().expect("tempdir");
    let target = dir.path().join("target.bin");
    let source = dir.path().join(".staged.tmp");
    let attacker = dir.path().join(".attacker.tmp");
    fs::write(&target, b"old").expect("write target");

    let mut staged = create_staged_sibling(&source).expect("create staged sibling");
    staged
        .write_all(b"trusted-caller-bytes")
        .expect("write staged");

    // Simulate a concurrent writer substituting `source` BEFORE replace runs, while caller still
    // holds the creation handle.
    fs::write(&attacker, b"attacker-bytes").expect("write attacker");
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let old_target_ino = fs::symlink_metadata(&target).expect("target meta").ino();
        fs::rename(&attacker, &source).expect("substitute staged path");
        let err = native_replace_user_durable_file(staged, &source, &target)
            .expect_err("Unix pinned-handle check must detect substitution before replace");
        assert!(err.to_string().contains("substituted"));
        assert_eq!(
            fs::read(&target).expect("original target must survive substitution"),
            b"old"
        );
        assert_eq!(
            fs::symlink_metadata(&target).expect("target meta").ino(),
            old_target_ino,
            "original destination inode must never be unlinked on substitution"
        );
    }
    #[cfg(windows)]
    {
        // Move `source` aside and place `attacker` at `source` before replace runs:
        // a path-based reopen would install `attacker`, whereas handle-bound
        // FileRenameInfoEx renames the caller's live handle directly onto `target`.
        let moved_aside = dir.path().join(".moved-aside.tmp");
        fs::rename(&source, &moved_aside).expect("move staged path aside");
        fs::rename(&attacker, &source).expect("substitute staged path");
        native_replace_user_durable_file(staged, &source, &target)
            .expect("Windows handle-bound replace must install caller's live handle");
        assert_eq!(
            fs::read(&target).expect("read replaced"),
            b"trusted-caller-bytes"
        );
    }
}

#[cfg(unix)]
#[test]
fn unix_durable_replace_flushes_write_only_and_read_only_staged_files() {
    use std::os::unix::fs::PermissionsExt;

    let dir = tempfile::tempdir().expect("tempdir");
    for (name, mode, payload) in [
        ("write-only.bin", 0o200, b"written-under-0200".as_slice()),
        ("read-only.bin", 0o400, b"written-under-0400".as_slice()),
    ] {
        let target = dir.path().join(name);
        let source = dir.path().join(format!(".{name}.tmp"));
        fs::write(&target, b"old").expect("write target");
        fs::write(&source, payload).expect("write source");
        fs::set_permissions(&source, fs::Permissions::from_mode(mode)).expect("chmod staged");

        native_replace_durable(&source, &target).expect("staged mode must flush and replace");
        fs::set_permissions(&target, fs::Permissions::from_mode(0o600)).expect("restore perms");
        assert_eq!(fs::read(&target).expect("read replaced"), payload);
        assert!(!source.exists());
    }
}

#[cfg(windows)]
#[test]
fn windows_durable_replace_succeeds_while_target_has_an_open_reader_handle() {
    let dir = tempfile::tempdir().expect("tempdir");
    let target = dir.path().join("open-target.bin");
    let source = dir.path().join(".open-target.tmp");
    fs::write(&target, b"old-bytes").expect("write target");
    fs::write(&source, b"new-bytes").expect("write source");

    let reader = fs::File::open(&target).expect("hold shared reader handle");
    match native_replace_durable(&source, &target) {
        Ok(()) => {
            drop(reader);
            assert_eq!(fs::read(&target).expect("read replaced"), b"new-bytes");
            assert!(!source.exists());
        }
        Err(error) if error.kind() == io::ErrorKind::PermissionDenied => {
            // Non-admin Windows accounts cannot open raw volume write handles; strict mode must
            // fail cleanly without mutating target or leaking handles.
            drop(reader);
            assert_eq!(fs::read(&target).expect("read unchanged"), b"old-bytes");
            assert!(source.exists());
        }
        Err(error) => panic!("unexpected durable replace error: {error}"),
    }
}

#[cfg(windows)]
#[test]
fn windows_user_durable_replace_succeeds_while_target_has_an_open_reader_handle() {
    let dir = tempfile::tempdir().expect("tempdir");
    let target = dir.path().join("open-user-target.bin");
    let source = dir.path().join(".open-user-target.tmp");
    fs::write(&target, b"old-bytes").expect("write target");
    fs::write(&source, b"new-bytes").expect("write source");

    let reader = fs::File::open(&target).expect("hold shared reader handle");
    native_replace_user_durable(&source, &target).expect("replace while reader handle is open");
    drop(reader);

    assert_eq!(fs::read(&target).expect("read replaced"), b"new-bytes");
    assert!(!source.exists());
}

#[cfg(windows)]
#[test]
fn windows_user_durable_replace_handles_unflushed_writes_and_case_collision() {
    use std::io::Write;
    let dir = tempfile::tempdir().expect("tempdir");
    let target = dir.path().join("Report.Bin");
    let source = dir.path().join(".report.tmp");
    fs::write(&target, b"original-payload").expect("write target");
    {
        // Deliberately write without caller sync_all; native_replace_user_durable must flush.
        let mut f = fs::File::create(&source).expect("create staged");
        f.write_all(b"updated-nonadmin-payload")
            .expect("write staged");
    }

    let reader = fs::File::open(&target).expect("hold shared reader");
    native_replace_user_durable(&source, &target).expect("non-admin replace must flush & succeed");
    drop(reader);

    assert_eq!(
        fs::read(&target).expect("read target"),
        b"updated-nonadmin-payload"
    );
    assert!(!source.exists());

    // Case-only target lookup on NTFS resolves to the replaced file with intact payload.
    let lower = dir.path().join("report.bin");
    assert_eq!(
        fs::read(&lower).expect("case-insensitive NTFS read"),
        b"updated-nonadmin-payload"
    );
}

#[cfg(windows)]
#[test]
fn windows_user_durable_replace_rejects_directory_source() {
    let dir = tempfile::tempdir().expect("tempdir");
    let target = dir.path().join("target.bin");
    let dir_source = dir.path().join(".dir.tmp");
    fs::write(&target, b"old").expect("write target");
    fs::create_dir(&dir_source).expect("create dir");

    let err = native_replace_user_durable(&dir_source, &target)
        .expect_err("directory source must be rejected");
    assert!(
        matches!(
            err.kind(),
            io::ErrorKind::InvalidInput | io::ErrorKind::PermissionDenied
        ),
        "unexpected error for directory source: {err:?}"
    );
    assert_eq!(fs::read(&target).expect("target intact"), b"old");
}

#[cfg(windows)]
#[test]
fn windows_remove_staged_sibling_if_same_deletes_matching_and_preserves_substituted_and_renamed() {
    use std::io::Write;

    let dir = tempfile::tempdir().expect("tempdir");

    // 1. Matching staged sibling is marked for deletion through its pinned handle on Drop.
    let matching = dir.path().join(".matching.tmp");
    let mut staged = create_staged_sibling(&matching).expect("create matching staged");
    staged.write_all(b"matching-bytes").expect("write matching");
    remove_staged_sibling_if_same(&matching, &staged);
    drop(staged);
    assert!(
        !matching.exists(),
        "matching staged sibling must be deleted when pinned handle closes"
    );

    // 2. Substituted path: moving the staged file aside and creating a brand-new file at the
    // original pathname must NEVER delete the substituted occupant.
    let sub_path = dir.path().join(".substituted.tmp");
    let moved_aside = dir.path().join(".moved-aside.tmp");
    let mut sub_staged = create_staged_sibling(&sub_path).expect("create substituted staged");
    sub_staged
        .write_all(b"original-staged")
        .expect("write staged");
    fs::rename(&sub_path, &moved_aside).expect("move staged file aside while handle stays open");
    fs::write(&sub_path, b"substituted-occupant").expect("create replacement at original path");
    remove_staged_sibling_if_same(&sub_path, &sub_staged);
    drop(sub_staged);
    assert_eq!(
        fs::read(&sub_path).expect("substituted occupant must survive cleanup"),
        b"substituted-occupant"
    );
    assert!(
        moved_aside.exists(),
        "moved-aside file must not be deleted when path no longer matches"
    );

    // 3. Post-rename live target: if rename already moved `staged` to `target` before an error
    // triggered cleanup, `remove_staged_sibling_if_same` must NOT delete the live destination.
    let live_src = dir.path().join(".post-rename.tmp");
    let live_dst = dir.path().join("live-target.bin");
    fs::write(&live_dst, b"old-target").expect("write old target");
    let mut live_staged = create_staged_sibling(&live_src).expect("create live staged");
    live_staged
        .write_all(b"post-rename-live-bytes")
        .expect("write live staged");
    let cloned = live_staged.try_clone().expect("duplicate staged handle");
    native_replace_user_durable_file(cloned, &live_src, &live_dst)
        .expect("replace succeeds while caller retains original handle");
    remove_staged_sibling_if_same(&live_src, &live_staged);
    drop(live_staged);
    assert!(!live_src.exists());
    assert_eq!(
        fs::read(&live_dst).expect("live destination must survive post-rename cleanup"),
        b"post-rename-live-bytes"
    );
    fs::remove_file(&live_dst).expect("no dangling handle remains on live destination");
}

#[cfg(windows)]
#[test]
fn windows_remove_staged_sibling_if_same_preserves_file_renamed_after_probe_before_disposition() {
    use std::io::Write;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};

    let dir = tempfile::tempdir().expect("tempdir");
    let temp_path = dir.path().join(".post-probe-race.tmp");
    let live_dest_path = dir.path().join("live-destination.bin");
    let sentinel = b"live-destination-sentinel-payload";
    let substitute = b"substituted-temp-occupant";

    let mut staged = create_staged_sibling(&temp_path).expect("create staged sibling");
    staged.write_all(sentinel).expect("write sentinel payload");
    staged.sync_all().expect("sync sentinel payload");

    let hook_fired = Arc::new(AtomicBool::new(false));
    let hook_fired_clone = Arc::clone(&hook_fired);
    let hook_temp = temp_path.clone();
    let hook_dest = live_dest_path.clone();
    let _hook_guard = windows_cleanup::install_after_probe_hook(move || {
        hook_fired_clone.store(true, Ordering::SeqCst);
        fs::rename(&hook_temp, &hook_dest)
            .expect("rename staged file to live destination after probe before disposition");
        fs::write(&hook_temp, substitute)
            .expect("place substituted file at original temp path before disposition");
    });

    remove_staged_sibling_if_same(&temp_path, &staged);
    drop(staged);

    assert!(
        hook_fired.load(Ordering::SeqCst),
        "post-probe rename hook must have executed before disposition"
    );
    assert_eq!(
        fs::read(&live_dest_path)
            .expect("renamed live destination must survive via DeleteFile=false rollback"),
        sentinel
    );
    assert_eq!(
        fs::read(&temp_path)
            .expect("substituted file at original temp path must also survive intact"),
        substitute
    );
}

#[cfg(windows)]
#[test]
fn windows_remove_staged_sibling_if_same_preserves_hard_linked_and_no_delete_handles() {
    use std::io::Write;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};

    let dir = tempfile::tempdir().expect("tempdir");

    // 1. Hard link added between probe and disposition triggers rollback via `nNumberOfLinks != 1`.
    let temp_path = dir.path().join(".post-probe-hardlink.tmp");
    let hard_link_path = dir.path().join("linked-alias.bin");
    let payload = b"hard-linked-payload";
    let mut staged = create_staged_sibling(&temp_path).expect("create staged sibling");
    staged.write_all(payload).expect("write payload");
    staged.sync_all().expect("sync payload");

    let hook_fired = Arc::new(AtomicBool::new(false));
    let hook_fired_clone = Arc::clone(&hook_fired);
    let hook_temp = temp_path.clone();
    let hook_link = hard_link_path.clone();
    let _hook_guard = windows_cleanup::install_after_probe_hook(move || {
        hook_fired_clone.store(true, Ordering::SeqCst);
        fs::hard_link(&hook_temp, &hook_link)
            .expect("create hard link after probe before disposition");
    });

    remove_staged_sibling_if_same(&temp_path, &staged);
    drop(staged);

    assert!(
        hook_fired.load(Ordering::SeqCst),
        "post-probe hard-link hook must have executed before disposition"
    );
    assert_eq!(
        fs::read(&temp_path).expect("original temp link must survive rollback"),
        payload
    );
    assert_eq!(
        fs::read(&hard_link_path).expect("hard-linked alias must survive rollback"),
        payload
    );

    // 2. Arbitrary handle opened without `DELETE` access fails disposition safely and retains file.
    let readonly_path = dir.path().join(".no-delete-right.tmp");
    fs::write(&readonly_path, b"retain-without-delete-right").expect("write readonly file");
    let readonly_handle = fs::File::open(&readonly_path).expect("open without DELETE access");
    remove_staged_sibling_if_same(&readonly_path, &readonly_handle);
    drop(readonly_handle);
    assert_eq!(
        fs::read(&readonly_path).expect("file must be retained when handle lacks DELETE access"),
        b"retain-without-delete-right"
    );
}

mod ntfs_crash_sim {
    use super::*;
    use proptest::prelude::*;
    use std::collections::BTreeMap;

    /// Models `replace_with_ops` state-machine ordering, fault propagation, handle-bound rename
    /// identity, and file-data vs namespace persistence boundaries.
    ///
    /// Note on OS boundary: this simulator verifies our state-machine ordering and failure modes
    /// (pre-rename file flush, handle-bound rename ignoring source substitution, fail-closed
    /// non-admin fallback when `FileRenameInfoEx` is unavailable, and post-rename handle flush
    /// propagation). Actual Win32 NTFS non-admin execution is verified separately on a live
    /// Windows 11 VM; hardware power-loss validation of OS/drive caches lies outside unit tests.
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    enum CrashPoint {
        None,
        AfterOpenBarrier,
        AfterOpenStaged,
        AfterFlushStaged,
        AfterReplaceBeforePostFlush,
        AfterPostFlush,
    }

    fn crash_point_strategy() -> impl Strategy<Value = CrashPoint> {
        prop_oneof![
            Just(CrashPoint::None),
            Just(CrashPoint::AfterOpenBarrier),
            Just(CrashPoint::AfterOpenStaged),
            Just(CrashPoint::AfterFlushStaged),
            Just(CrashPoint::AfterReplaceBeforePostFlush),
            Just(CrashPoint::AfterPostFlush),
        ]
    }

    fn fault_step_strategy() -> impl Strategy<Value = Option<Step>> {
        prop_oneof![
            Just(None),
            Just(Some(Step::OpenBarrier)),
            Just(Some(Step::OpenStaged)),
            Just(Some(Step::FlushStaged)),
            Just(Some(Step::ReplaceStaged)),
            Just(Some(Step::FlushAfterRename)),
            Just(Some(Step::FlushBarrier)),
        ]
    }

    #[derive(Clone, Debug)]
    struct SimInode {
        volatile: Vec<u8>,
        durable: Vec<u8>,
    }

    #[derive(Clone, Debug)]
    struct SimConfig {
        admin: bool,
        pre_flushed: bool,
        posix_rename_supported: bool,
        write_through_handle: bool,
        metadata_hits_disk_on_rename: bool,
        substitute_source_after_flush: bool,
        crash_at: CrashPoint,
        fault_at: Option<Step>,
    }

    struct SimulatedNtfs {
        inodes: BTreeMap<u64, SimInode>,
        volatile_dir: BTreeMap<PathBuf, u64>,
        durable_dir: BTreeMap<PathBuf, u64>,
        unrelated_dirty_path: PathBuf,
        cfg: SimConfig,
        trace: Vec<Step>,
        crashed: bool,
        rename_committed_volatile: bool,
        used_posix_rename: bool,
    }

    struct SimStaged {
        inode_id: u64,
        renamed_target: Option<PathBuf>,
    }

    impl SimulatedNtfs {
        fn new(
            source: &Path,
            target: &Path,
            old_bytes: &[u8],
            new_bytes: &[u8],
            cfg: SimConfig,
        ) -> Self {
            let mut inodes = BTreeMap::new();
            inodes.insert(
                1,
                SimInode {
                    volatile: old_bytes.to_vec(),
                    durable: old_bytes.to_vec(),
                },
            );
            // Un-flushed staged file models allocated clusters whose data pages have not reached
            // disk yet (zeroed sectors on sudden power loss).
            let staged_durable = if cfg.pre_flushed {
                new_bytes.to_vec()
            } else {
                vec![0u8; new_bytes.len()]
            };
            inodes.insert(
                2,
                SimInode {
                    volatile: new_bytes.to_vec(),
                    durable: staged_durable,
                },
            );
            // Unrelated dirty sibling proves that FlushAfterRename on the renamed file handle
            // does NOT magically flush unrelated directory entries (unlike a volume barrier).
            inodes.insert(
                99,
                SimInode {
                    volatile: b"unrelated".to_vec(),
                    durable: b"unrelated".to_vec(),
                },
            );
            let unrelated_dirty_path = PathBuf::from("/vol/unrelated.dirty");
            let mut volatile_dir = BTreeMap::new();
            volatile_dir.insert(target.to_path_buf(), 1);
            volatile_dir.insert(source.to_path_buf(), 2);
            volatile_dir.insert(unrelated_dirty_path.clone(), 99);
            let mut durable_dir = BTreeMap::new();
            durable_dir.insert(target.to_path_buf(), 1);
            Self {
                inodes,
                volatile_dir,
                durable_dir,
                unrelated_dirty_path,
                cfg,
                trace: Vec::new(),
                crashed: false,
                rename_committed_volatile: false,
                used_posix_rename: false,
            }
        }

        fn maybe_crash(&mut self, point: CrashPoint) -> io::Result<()> {
            if self.cfg.crash_at == point {
                self.crashed = true;
                return Err(io::Error::other("simulated power loss"));
            }
            Ok(())
        }

        fn maybe_fault(&self, step: Step) -> io::Result<()> {
            if self.cfg.fault_at == Some(step) {
                return Err(io::Error::from_raw_os_error(1117));
            }
            Ok(())
        }

        /// Simulates sudden power loss and reboot, reading whatever reached non-volatile storage.
        fn reboot_read(&self, path: &Path) -> Option<Vec<u8>> {
            let id = self.durable_dir.get(path)?;
            self.inodes.get(id).map(|inode| inode.durable.clone())
        }

        fn persist_rename_metadata(&mut self, source: &Path, target: &Path, staged_id: u64) {
            self.durable_dir.insert(target.to_path_buf(), staged_id);
            if self.durable_dir.get(source) == Some(&staged_id) {
                self.durable_dir.remove(source);
            }
        }

        fn inject_source_substitution(&mut self, staged_id: u64) {
            self.inodes.insert(
                3,
                SimInode {
                    volatile: b"attacker-substituted".to_vec(),
                    durable: vec![0u8; 20],
                },
            );
            let src_path = self
                .volatile_dir
                .iter()
                .find(|&(_, &id)| id == staged_id)
                .map(|(p, _)| p.clone());
            if let Some(src_path) = src_path {
                self.volatile_dir.insert(src_path, 3);
            }
        }
    }

    impl DurableFsOps for SimulatedNtfs {
        type Barrier = ();
        type Staged = SimStaged;

        fn open_barrier(&mut self, _parent: &Path) -> io::Result<()> {
            self.trace.push(Step::OpenBarrier);
            self.maybe_fault(Step::OpenBarrier)?;
            let res = if self.cfg.admin {
                Ok(())
            } else {
                Err(access_denied_error())
            };
            self.maybe_crash(CrashPoint::AfterOpenBarrier)?;
            res
        }

        fn open_staged(&mut self, _barrier: Option<&()>, source: &Path) -> io::Result<SimStaged> {
            self.trace.push(Step::OpenStaged);
            self.maybe_fault(Step::OpenStaged)?;
            let id = *self
                .volatile_dir
                .get(source)
                .ok_or_else(|| io::Error::from(io::ErrorKind::NotFound))?;
            self.maybe_crash(CrashPoint::AfterOpenStaged)?;
            Ok(SimStaged {
                inode_id: id,
                renamed_target: None,
            })
        }

        fn flush_staged(&mut self, staged: &mut SimStaged) -> io::Result<()> {
            self.trace.push(Step::FlushStaged);
            self.maybe_fault(Step::FlushStaged)?;
            let inode = self
                .inodes
                .get_mut(&staged.inode_id)
                .ok_or_else(|| io::Error::from(io::ErrorKind::NotFound))?;
            inode.durable = inode.volatile.clone();
            if self.cfg.substitute_source_after_flush {
                self.inject_source_substitution(staged.inode_id);
            }
            self.maybe_crash(CrashPoint::AfterFlushStaged)?;
            Ok(())
        }

        fn replace_staged(
            &mut self,
            barrier: Option<&()>,
            staged: &mut SimStaged,
            source: &Path,
            target: &Path,
        ) -> io::Result<()> {
            self.trace.push(Step::ReplaceStaged);
            self.maybe_fault(Step::ReplaceStaged)?;

            if (!self.cfg.posix_rename_supported || !self.cfg.write_through_handle)
                && barrier.is_none()
            {
                // Fail closed when neither write-through NTFS FileRenameInfoEx nor a volume barrier exists.
                return Err(io::Error::new(
                    io::ErrorKind::Unsupported,
                    "write-through FileRenameInfoEx unsupported without volume barrier",
                ));
            }
            self.used_posix_rename =
                self.cfg.posix_rename_supported && self.cfg.write_through_handle;

            // Handle-bound rename moves `staged.inode_id` directly rather than re-resolving `source`,
            // so a concurrent substitution of `source` cannot hijack the replacement.
            if self.volatile_dir.get(source) == Some(&staged.inode_id) {
                self.volatile_dir.remove(source);
            }
            self.volatile_dir
                .insert(target.to_path_buf(), staged.inode_id);
            staged.renamed_target = Some(target.to_path_buf());
            self.rename_committed_volatile = true;

            if self.used_posix_rename && self.cfg.metadata_hits_disk_on_rename {
                self.persist_rename_metadata(source, target, staged.inode_id);
            }
            self.maybe_crash(CrashPoint::AfterReplaceBeforePostFlush)?;
            Ok(())
        }

        fn flush_after_rename(&mut self, staged: &mut SimStaged) -> io::Result<()> {
            self.trace.push(Step::FlushAfterRename);
            self.maybe_fault(Step::FlushAfterRename)?;
            let target = staged
                .renamed_target
                .as_ref()
                .ok_or(io::ErrorKind::InvalidInput)?;
            let inode = self
                .inodes
                .get_mut(&staged.inode_id)
                .ok_or_else(|| io::Error::from(io::ErrorKind::NotFound))?;
            inode.durable = inode.volatile.clone();
            // Models NTFS FlushFileBuffers on the renamed handle committing ONLY that handle's
            // $LogFile rename transaction (never unrelated dirty directory entries).
            if self.used_posix_rename {
                self.durable_dir.insert(target.clone(), staged.inode_id);
            }
            self.maybe_crash(CrashPoint::AfterPostFlush)?;
            Ok(())
        }

        fn flush_barrier(&mut self, _barrier: ()) -> io::Result<()> {
            self.trace.push(Step::FlushBarrier);
            self.maybe_fault(Step::FlushBarrier)?;
            self.durable_dir = self.volatile_dir.clone();
            for inode in self.inodes.values_mut() {
                inode.durable = inode.volatile.clone();
            }
            self.maybe_crash(CrashPoint::AfterPostFlush)?;
            Ok(())
        }
    }

    #[test]
    fn non_admin_fails_closed_when_posix_rename_unsupported_without_barrier() {
        let source = PathBuf::from("/vol/.staged.tmp");
        let target = PathBuf::from("/vol/target.bin");
        let cfg = SimConfig {
            admin: false,
            pre_flushed: false,
            posix_rename_supported: false,
            write_through_handle: true,
            metadata_hits_disk_on_rename: false,
            substitute_source_after_flush: false,
            crash_at: CrashPoint::None,
            fault_at: None,
        };
        let mut sim = SimulatedNtfs::new(&source, &target, b"old", b"new", cfg);
        let err = replace_with_ops(&mut sim, &source, &target, true)
            .expect_err("non-admin without FileRenameInfoEx must fail closed");
        assert_eq!(err.kind(), io::ErrorKind::Unsupported);
        assert_eq!(sim.reboot_read(&target).as_deref(), Some(b"old".as_slice()));
        assert!(!sim.trace.contains(&Step::FlushAfterRename));
    }

    #[test]
    fn admin_handle_bound_fallback_requires_volume_barrier_for_namespace_durability() {
        let source = PathBuf::from("/vol/.staged.tmp");
        let target = PathBuf::from("/vol/target.bin");
        let cfg = SimConfig {
            admin: true,
            pre_flushed: false,
            posix_rename_supported: false,
            write_through_handle: true,
            metadata_hits_disk_on_rename: false,
            substitute_source_after_flush: false,
            crash_at: CrashPoint::AfterReplaceBeforePostFlush,
            fault_at: None,
        };
        let mut sim = SimulatedNtfs::new(&source, &target, b"old", b"new", cfg);
        let err = replace_with_ops(&mut sim, &source, &target, true)
            .expect_err("crash before volume barrier must fail");
        assert!(sim.crashed, "expected simulated crash: {err}");
        // Fallback rename did NOT magically commit durable_dir; reboot still sees intact old bytes.
        assert_eq!(sim.reboot_read(&target).as_deref(), Some(b"old".as_slice()));
    }

    #[test]
    fn handle_bound_rename_ignores_concurrent_source_substitution() {
        let source = PathBuf::from("/vol/.staged.tmp");
        let target = PathBuf::from("/vol/target.bin");
        let cfg = SimConfig {
            admin: false,
            pre_flushed: false,
            posix_rename_supported: true,
            write_through_handle: true,
            metadata_hits_disk_on_rename: false,
            substitute_source_after_flush: true,
            crash_at: CrashPoint::None,
            fault_at: None,
        };
        let mut sim = SimulatedNtfs::new(&source, &target, b"old", b"trusted-new", cfg);
        replace_with_ops(&mut sim, &source, &target, true)
            .expect("handle-bound rename installs flushed inode");
        assert_eq!(
            sim.reboot_read(&target).as_deref(),
            Some(b"trusted-new".as_slice())
        );
        // Non-admin file-handle flush does NOT commit unrelated dirty directory entries.
        assert!(sim.reboot_read(&sim.unrelated_dirty_path).is_none());
    }

    struct PathBoundSubstitutedOps {
        staged_ino: u64,
        landed_ino: u64,
        destination_ino: u64,
    }

    impl DurableFsOps for PathBoundSubstitutedOps {
        type Barrier = ();
        type Staged = u64;
        fn open_barrier(&mut self, _parent: &Path) -> io::Result<()> {
            Ok(())
        }
        fn open_staged(&mut self, _barrier: Option<&()>, _source: &Path) -> io::Result<u64> {
            Ok(self.staged_ino)
        }
        fn flush_staged(&mut self, _staged: &mut u64) -> io::Result<()> {
            Ok(())
        }
        fn replace_staged(
            &mut self,
            _barrier: Option<&()>,
            staged: &mut u64,
            _src: &Path,
            _dst: &Path,
        ) -> io::Result<()> {
            // Models POSIX renameat(2): because renameat resolves by pathname, a concurrent
            // writer in a shared directory can already have replaced `source` with `landed_ino`,
            // overwriting `destination_ino` before the pinned-inode post-check fires.
            self.destination_ino = self.landed_ino;
            if self.destination_ino != *staged {
                return Err(io::Error::other(
                    "staged source was substituted concurrently during durable replace",
                ));
            }
            Ok(())
        }
        fn flush_after_rename(&mut self, _staged: &mut u64) -> io::Result<()> {
            Ok(())
        }
        fn flush_barrier(&mut self, _barrier: ()) -> io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn path_bound_rename_reports_error_when_source_substituted() {
        let source = PathBuf::from("/dir/.staged.tmp");
        let target = PathBuf::from("/dir/target.bin");
        let mut ops = PathBoundSubstitutedOps {
            staged_ino: 2,
            landed_ino: 3,
            destination_ino: 1,
        };
        let err = replace_with_ops(&mut ops, &source, &target, false)
            .expect_err("path-bound substitution must never return false Ok(())");
        assert!(err.to_string().contains("substituted"));
        // Honestly records that POSIX renameat had already mutated destination before detection;
        // preventing cross-UID destructive substitution on Unix requires staging inside a
        // cross-UID isolated 0700 directory.
        assert_eq!(ops.destination_ino, 3);
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(256))]

        #[test]
        fn ntfs_power_loss_and_faults_preserve_old_or_complete_new_bytes(
            old_bytes in prop::collection::vec(any::<u8>(), 0..=64),
            new_bytes in prop::collection::vec(1u8..=255u8, 1..=64),
            admin in any::<bool>(),
            pre_flushed in any::<bool>(),
            posix_rename_supported in any::<bool>(),
            write_through_handle in any::<bool>(),
            metadata_hits_disk_on_rename in any::<bool>(),
            substitute_source_after_flush in any::<bool>(),
            crash_at in crash_point_strategy(),
            fault_at in fault_step_strategy(),
        ) {
            let source = PathBuf::from("/vol/.staged.tmp");
            let target = PathBuf::from("/vol/target.bin");
            let cfg = SimConfig {
                admin,
                pre_flushed,
                posix_rename_supported,
                write_through_handle,
                metadata_hits_disk_on_rename,
                substitute_source_after_flush,
                crash_at,
                fault_at,
            };
            let mut sim = SimulatedNtfs::new(&source, &target, &old_bytes, &new_bytes, cfg);
            let result = replace_with_ops(&mut sim, &source, &target, true);

            // Invariant 1: FlushStaged must strictly precede ReplaceStaged whenever rename ran.
            if let Some(rename_pos) = sim.trace.iter().position(|&s| s == Step::ReplaceStaged) {
                let flush_pos = sim.trace.iter().position(|&s| s == Step::FlushStaged);
                prop_assert!(
                    flush_pos.is_some_and(|pos| pos < rename_pos),
                    "FlushStaged must strictly precede ReplaceStaged: {:?}",
                    sim.trace
                );
            }

            // Invariant 2: Reboot after ANY crash point, fault, or source substitution sees either
            // old_bytes intact OR complete new_bytes — never missing, zeroed/partial, or attacker bytes.
            let recovered = sim.reboot_read(&target);
            prop_assert!(
                recovered.as_deref() == Some(old_bytes.as_slice())
                    || recovered.as_deref() == Some(new_bytes.as_slice()),
                "corrupted or missing target after reboot: got {:?}, old {:?}, new {:?}",
                recovered,
                old_bytes,
                new_bytes
            );

            // Invariant 3: Errors before rename leave durable target strictly unchanged.
            if !sim.rename_committed_volatile {
                prop_assert_eq!(recovered.as_deref(), Some(old_bytes.as_slice()));
            }

            // Invariant 4: Non-admin without write-through NTFS FileRenameInfoEx must fail closed.
            if !admin && (!posix_rename_supported || !write_through_handle) {
                prop_assert!(result.is_err(), "non-admin without write-through FileRenameInfoEx must fail closed");
            }

            // Invariant 5: Successful return guarantees file data was flushed before rename and
            // target is durable via either volume barrier (admin) or NTFS renamed handle flush.
            if result.is_ok() {
                prop_assert_eq!(
                    recovered.as_deref(),
                    Some(new_bytes.as_slice()),
                    "Ok(()) must leave new_bytes durable (admin={}, posix={})",
                    admin,
                    posix_rename_supported
                );
                if admin {
                    prop_assert!(sim.trace.contains(&Step::FlushBarrier));
                    prop_assert!(sim.reboot_read(&sim.unrelated_dirty_path).is_some());
                } else {
                    prop_assert!(sim.trace.contains(&Step::FlushAfterRename));
                    prop_assert!(sim.reboot_read(&sim.unrelated_dirty_path).is_none());
                }
            }
        }
    }
}
