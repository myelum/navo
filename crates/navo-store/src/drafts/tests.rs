use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use tempfile::tempdir;

use super::{
    DRAFT_DEBOUNCE_DELAY, DRAFT_MAGIC, DRAFT_VERSION, DraftDebounce, DraftError, DraftFileStamp,
    DraftSaveOutcome, DraftStore, MAX_DRAFT_BYTES, WriteStage,
};
use crate::StoreDirs;

fn sample_stamp() -> DraftFileStamp {
    DraftFileStamp {
        size: 4096,
        modified_unix_secs: 1_760_000_000,
        modified_subsec_nanos: 123_456_789,
    }
}

#[test]
fn store_dirs_drafts_dir_is_under_data_folder() {
    let dir = tempdir().unwrap();
    let dirs = StoreDirs::in_profile(dir.path());
    assert_eq!(dirs.drafts_dir(), dir.path().join("data").join("drafts"));
    let store = DraftStore::from_dirs(&dirs);
    assert_eq!(store.root(), dirs.drafts_dir());
}

#[test]
fn save_and_load_round_trip_preserves_path_stamp_and_bytes() {
    let dir = tempdir().unwrap();
    let store = DraftStore::new(dir.path().join("drafts"));
    let target = Path::new("/workspace/project/notes.md");
    let content = b"hello world\nline two \x00\xff raw bytes";
    let stamp = sample_stamp();

    let outcome = store.save(target, content, Some(stamp)).unwrap();
    let key = match outcome {
        DraftSaveOutcome::Saved { key, bytes_written } => {
            assert!(bytes_written > content.len());
            key
        }
        other => panic!("expected Saved, got {other:?}"),
    };

    assert!(store.has_draft(target).unwrap());
    let loaded = store.load(target).unwrap().expect("draft should exist");
    assert_eq!(loaded.key, key);
    assert_eq!(loaded.target_path, target);
    assert_eq!(loaded.file_stamp, Some(stamp));
    assert_eq!(loaded.content, content);
    assert_eq!(loaded.content_blake3, *blake3::hash(content).as_bytes());
    assert!(loaded.saved_at_unix_secs > 0);
}

#[test]
fn remove_deletes_draft_and_is_idempotent() {
    let dir = tempdir().unwrap();
    let store = DraftStore::new(dir.path().join("drafts"));
    let target = Path::new("/workspace/project/lib.rs");

    store.save(target, b"fn main() {}", None).unwrap();
    assert!(store.has_draft(target).unwrap());

    assert!(store.remove(target).unwrap());
    assert!(!store.has_draft(target).unwrap());
    assert_eq!(store.load(target).unwrap(), None);

    // Second remove is an idempotent no-op.
    assert!(!store.remove(target).unwrap());
}

#[test]
fn payload_over_32_mib_is_skipped_without_writing_file() {
    let dir = tempdir().unwrap();
    let store = DraftStore::new(dir.path().join("drafts"));
    let target = Path::new("/workspace/huge.log");
    let oversized = vec![b'a'; MAX_DRAFT_BYTES + 1];

    let outcome = store.save(target, &oversized, None).unwrap();
    assert_eq!(
        outcome,
        DraftSaveOutcome::SkippedTooLarge {
            size: MAX_DRAFT_BYTES + 1,
            limit: MAX_DRAFT_BYTES,
        }
    );
    assert!(!store.has_draft(target).unwrap());
    assert!(!store.draft_path(target).exists());
    assert_eq!(store.load(target).unwrap(), None);

    // If a smaller draft existed earlier, an oversized save clears the stale draft.
    store.save(target, b"small", None).unwrap();
    assert!(store.has_draft(target).unwrap());
    let outcome = store.save(target, &oversized, None).unwrap();
    assert!(matches!(outcome, DraftSaveOutcome::SkippedTooLarge { .. }));
    assert!(!store.has_draft(target).unwrap());
}

#[test]
fn payload_at_exact_32_mib_limit_is_saved_and_loaded() {
    let dir = tempdir().unwrap();
    let store = DraftStore::new(dir.path().join("drafts"));
    let target = Path::new("/workspace/exact_32m.bin");
    let exact = vec![0x5A; MAX_DRAFT_BYTES];

    let outcome = store.save(target, &exact, None).unwrap();
    assert!(matches!(outcome, DraftSaveOutcome::Saved { .. }));
    let loaded = store.load(target).unwrap().expect("exact 32 MiB draft");
    assert_eq!(loaded.content.len(), MAX_DRAFT_BYTES);
    assert_eq!(loaded.content_blake3, *blake3::hash(&exact).as_bytes());
}

#[test]
fn fault_mid_write_and_replace_failure_preserves_existing_draft() {
    let dir = tempdir().unwrap();
    let store = DraftStore::new(dir.path().join("drafts"));
    let target = Path::new("/workspace/important.rs");
    let original = b"original durable content v1";
    let updated = b"replacement content v2 that must not tear the old draft";

    store.save(target, original, Some(sample_stamp())).unwrap();
    let draft_path = store.draft_path(target);
    let original_raw = fs::read(&draft_path).unwrap();

    for fail_stage in [
        WriteStage::AfterPartialTempWrite,
        WriteStage::AfterTempSync,
        WriteStage::BeforeReplace,
    ] {
        let mut hook = |stage: WriteStage| {
            if stage == fail_stage {
                Err(io::Error::other(format!("injected fault at {stage:?}")))
            } else {
                Ok(())
            }
        };
        let err = store
            .save_with_hook(target, updated, None, 1_760_000_100, &mut hook)
            .expect_err("injected fault must fail save");
        assert!(matches!(err, DraftError::Io(_)));

        // Existing draft on disk is 100% intact, never torn or partial.
        assert_eq!(fs::read(&draft_path).unwrap(), original_raw);
        let loaded = store.load(target).unwrap().expect("old draft intact");
        assert_eq!(loaded.content, original);

        // On Unix, Drop unlinks the verified staged sibling so no temp files remain; on Windows
        // and other non-Unix platforms, staged siblings are conservatively retained while the
        // existing draft remains untouched.
        let entries: Vec<_> = fs::read_dir(store.root())
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        #[cfg(unix)]
        assert_eq!(
            entries.len(),
            1,
            "unexpected leftover files after {fail_stage:?}: {entries:?}"
        );
        #[cfg(not(unix))]
        {
            let draft_name = draft_path
                .file_name()
                .unwrap()
                .to_string_lossy()
                .into_owned();
            assert!(
                entries.iter().any(|name| name == &draft_name),
                "existing draft missing after {fail_stage:?}: {entries:?}"
            );
            assert!(
                entries
                    .iter()
                    .all(|name| name == &draft_name || name.contains(".tmp-")),
                "unexpected non-staged files after {fail_stage:?}: {entries:?}"
            );
        }
    }
}

#[test]
fn corrupt_and_truncated_draft_files_return_typed_errors() {
    let dir = tempdir().unwrap();
    let store = DraftStore::new(dir.path().join("drafts"));
    let target = Path::new("/workspace/corrupt.txt");
    store.save(target, b"valid draft body", None).unwrap();
    let path = store.draft_path(target);
    let valid_bytes = fs::read(&path).unwrap();

    // 1. Bad magic.
    fs::write(&path, b"NOT-A-NAVO-DRAFT-HEADER").unwrap();
    assert!(matches!(store.load(target), Err(DraftError::BadMagic)));

    // 2. Unsupported future version.
    let mut future = valid_bytes.clone();
    let next_ver = (DRAFT_VERSION + 1).to_le_bytes();
    future[DRAFT_MAGIC.len()..DRAFT_MAGIC.len() + 2].copy_from_slice(&next_ver);
    fs::write(&path, &future).unwrap();
    assert!(matches!(
        store.load(target),
        Err(DraftError::UnsupportedVersion { .. })
    ));

    // 3. Truncated body.
    fs::write(&path, &valid_bytes[..valid_bytes.len() - 4]).unwrap();
    assert!(matches!(store.load(target), Err(DraftError::Truncated(_))));

    // 4. Bit-flipped content byte -> checksum mismatch.
    let mut flipped = valid_bytes.clone();
    let last = flipped.len() - 1;
    flipped[last] ^= 0x01;
    fs::write(&path, &flipped).unwrap();
    assert!(matches!(store.load(target), Err(DraftError::BadChecksum)));

    // 5. Trailing garbage byte -> length mismatch.
    let mut trailing = valid_bytes;
    trailing.push(0xFF);
    fs::write(&path, &trailing).unwrap();
    assert!(matches!(store.load(target), Err(DraftError::Truncated(_))));

    // 6. Oversized file on disk -> bounded read refuses without OOM.
    let oversized_len = (MAX_DRAFT_BYTES as u64) + 128 * 1024;
    let file = fs::File::create(&path).unwrap();
    file.set_len(oversized_len).unwrap();
    drop(file);
    assert!(matches!(
        store.load(target),
        Err(DraftError::TooLarge { .. })
    ));
}

#[test]
fn file_stamp_from_path_reads_existing_and_returns_none_for_missing() {
    let dir = tempdir().unwrap();
    let missing = dir.path().join("absent.txt");
    assert_eq!(DraftFileStamp::from_path(&missing).unwrap(), None);

    let file_path = dir.path().join("present.txt");
    fs::write(&file_path, b"twelve bytes").unwrap();
    let stamp = DraftFileStamp::from_path(&file_path)
        .unwrap()
        .expect("stamp for existing file");
    assert_eq!(stamp.size, 12);
    assert!(stamp.modified_unix_secs > 0);
}

#[test]
fn hostile_long_unicode_and_windows_paths_stay_inside_drafts_dir() {
    let dir = tempdir().unwrap();
    let store = DraftStore::new(dir.path().join("drafts"));

    let long_segment = "a".repeat(120);
    let long_path = format!("\\\\?\\C:\\{long_segment}\\{long_segment}\\{long_segment}\\file.rs");
    let hostile_paths = [
        PathBuf::from("../../../../etc/passwd"),
        PathBuf::from("C:\\Users\\admin\\..\\CON.txt"),
        PathBuf::from("NUL"),
        PathBuf::from(long_path),
        PathBuf::from("/tmp/日本語/مجلد/🦀_draft_file.md"),
    ];

    for (idx, target) in hostile_paths.iter().enumerate() {
        let draft_path = store.draft_path(target);
        assert_eq!(draft_path.parent(), Some(store.root()));
        let file_name = draft_path
            .file_name()
            .and_then(|n| n.to_str())
            .expect("ASCII filename");
        assert!(file_name.ends_with(".draft"));
        let stem = file_name.trim_end_matches(".draft");
        assert_eq!(stem.len(), 64);
        assert!(stem.bytes().all(|b| b.is_ascii_hexdigit()));

        let payload = format!("payload-{idx}");
        store.save(target, payload.as_bytes(), None).unwrap();
        let loaded = store.load(target).unwrap().expect("round-trip hostile");
        assert_eq!(loaded.content, payload.as_bytes());
    }
}

#[test]
fn list_drafts_and_prune_ignore_temps_and_corrupt_files() {
    let dir = tempdir().unwrap();
    let store = DraftStore::new(dir.path().join("drafts"));

    let old_target = Path::new("/workspace/old.rs");
    let fresh_target = Path::new("/workspace/fresh.rs");

    store
        .save_with_hook(old_target, b"old", None, 1_000, &mut |_| Ok(()))
        .unwrap();
    store.save(fresh_target, b"fresh", None).unwrap();

    // Drop a stray temp file and a corrupt `.draft` file into `drafts/`.
    fs::write(store.root().join(".stray.draft.tmp-99999-0"), b"partial").unwrap();
    fs::write(store.root().join("corrupt.draft"), b"garbage").unwrap();

    let listed = store.list_drafts().unwrap();
    assert_eq!(listed.len(), 2);

    let pruned = store.prune_older_than(Duration::from_secs(3600)).unwrap();
    assert_eq!(pruned, 1);
    assert!(!store.has_draft(old_target).unwrap());
    assert!(store.has_draft(fresh_target).unwrap());
}

#[test]
fn debounce_policy_waits_one_second_and_resets_on_edits() {
    let mut debounce = DraftDebounce::default();
    assert_eq!(debounce.delay(), DRAFT_DEBOUNCE_DELAY);

    let t0 = Instant::now();
    assert!(!debounce.is_due(t0));
    assert_eq!(debounce.due_at(), None);

    debounce.mark_dirty(t0);
    assert_eq!(debounce.due_at(), Some(t0 + Duration::from_secs(1)));
    assert!(!debounce.is_due(t0 + Duration::from_millis(999)));

    // Another edit at +600 ms pushes the deadline to +1600 ms.
    debounce.mark_dirty(t0 + Duration::from_millis(600));
    assert!(!debounce.is_due(t0 + Duration::from_secs(1)));
    assert!(debounce.is_due(t0 + Duration::from_millis(1600)));

    debounce.clear();
    assert!(!debounce.is_due(t0 + Duration::from_secs(10)));
    assert_eq!(debounce.due_at(), None);
}

#[test]
fn lexical_normalization_preserves_prefix_and_normalizes_drive_case() {
    use super::codec::{NormPart, canonical_key, fold_norm_parts, normalize_prefix_bytes};

    // ParentDir after a Windows drive prefix must preserve Prefix("C:") and push "..",
    // never popping the prefix and colliding with plain relative "foo".
    let drive_parent_foo = fold_norm_parts([
        NormPart::Prefix(normalize_prefix_bytes(b"c:")),
        NormPart::Parent,
        NormPart::Normal(b"foo".to_vec()),
    ]);
    let rel_foo = fold_norm_parts([NormPart::Normal(b"foo".to_vec())]);
    assert_ne!(drive_parent_foo, rel_foo);
    assert_eq!(drive_parent_foo, b"C:\0..\0foo");

    // Drive letters normalize to uppercase (`c:` == `C:`, `\\?\c:` == `\\?\C:`).
    assert_eq!(normalize_prefix_bytes(b"c:"), b"C:");
    assert_eq!(normalize_prefix_bytes(br"\\?\c:"), br"\\?\C:");

    // Equivalent lexical Unix paths produce identical draft keys.
    assert_eq!(
        canonical_key(Path::new("/work/src/../src/./main.rs")),
        canonical_key(Path::new("/work/src/main.rs"))
    );
    assert_eq!(
        canonical_key(Path::new("/work/src/")),
        canonical_key(Path::new("/work/src"))
    );
}

#[cfg(unix)]
#[test]
fn unix_draft_save_preserves_foreign_source_occupant_on_substitution_and_restore_collision() {
    use std::os::unix::fs::MetadataExt;

    // 1. Substitution before replace in a protected 0700 drafts directory: TempGuard::drop must
    // verify (dev, ino) and never delete the concurrent writer's file occupying the temp name.
    let dir = tempdir().unwrap();
    let store = DraftStore::new(dir.path().join("drafts"));
    let target = Path::new("/workspace/project/notes.rs");
    store.save(target, b"existing-durable-draft", None).unwrap();

    let drafts_root = store.root().to_path_buf();
    let mut substituted_path = PathBuf::new();
    let mut substituted_ino = 0u64;
    let mut swap_temp = |stage: WriteStage| {
        if stage == WriteStage::BeforeReplace {
            let temp = fs::read_dir(&drafts_root)?
                .filter_map(|e| e.ok())
                .find(|e| e.file_name().to_string_lossy().contains(".tmp-"))
                .map(|e| e.path())
                .ok_or_else(|| io::Error::other("draft temp file missing"))?;
            let concurrent = drafts_root.join(".concurrent-draft.tmp");
            fs::write(&concurrent, b"concurrent-draft-occupant")?;
            fs::rename(&concurrent, &temp)?;
            substituted_ino = fs::symlink_metadata(&temp)?.ino();
            substituted_path = temp;
        }
        Ok(())
    };
    let err = store
        .save_with_hook(
            target,
            b"updated-draft",
            None,
            1_760_000_200,
            &mut swap_temp,
        )
        .expect_err("substituted draft temp file must fail");
    assert!(matches!(err, DraftError::Io(_)), "got {err:?}");
    assert_eq!(
        store.load(target).unwrap().expect("existing draft").content,
        b"existing-durable-draft"
    );
    assert_eq!(
        fs::read(&substituted_path).expect("substituted temp occupant must survive TempGuard Drop"),
        b"concurrent-draft-occupant"
    );
    assert_eq!(
        fs::symlink_metadata(&substituted_path).unwrap().ino(),
        substituted_ino
    );

    // 2. Restoration collision: replace moves our staged file into quarantine, a concurrent writer
    // recreates the temp name, and replace returns a preservation error. TempGuard::drop must NOT
    // delete the recreated occupant at the temp name.
    let dir2 = tempdir().unwrap();
    let final_path = dir2.path().join("sample.draft");
    let quarantine_path = dir2.path().join("quarantined.draft");
    let mut recreated_path = PathBuf::new();
    let mut recreated_ino = 0u64;
    let err2 = super::write_durable_with_replace(
        &final_path,
        b"draft-bytes",
        &mut |_| Ok(()),
        &mut |_staged, src, _dst| {
            fs::rename(src, &quarantine_path)?;
            fs::write(src, b"recreated-draft-occupant")?;
            recreated_path = src.to_path_buf();
            recreated_ino = fs::symlink_metadata(src)?.ino();
            Err(io::Error::other("simulated restoration collision"))
        },
    )
    .expect_err("restoration collision must fail");
    assert!(err2.to_string().contains("restoration collision"));
    assert_eq!(
        fs::read(&recreated_path).expect("recreated draft occupant MUST survive TempGuard Drop"),
        b"recreated-draft-occupant"
    );
    assert_eq!(
        fs::symlink_metadata(&recreated_path).unwrap().ino(),
        recreated_ino
    );
    assert_eq!(
        fs::read(&quarantine_path).expect("quarantined draft must survive"),
        b"draft-bytes"
    );
}

#[cfg(unix)]
#[test]
fn unix_draft_temp_guard_retains_live_handle_through_cleanup_and_disarm() {
    use std::io::Write as _;
    use std::os::unix::fs::{MetadataExt, PermissionsExt};

    // 1. Retained handle pins (dev, ino) across take_file() + Drop so unlinking and recreating
    // the path cannot recycle the inode and Drop skips unlinking the replacement.
    let dir = tempdir().unwrap();
    let final_path = dir.path().join("sample.draft");
    let mut guard = super::TempGuard::create(&final_path).expect("create draft temp guard");
    guard
        .file
        .as_mut()
        .expect("open draft temp")
        .write_all(b"original-draft-staged")
        .expect("write staged");
    let path = guard.path.clone();
    let cloned = guard.take_file().expect("take cloned handle");
    drop(cloned);
    let pinned = guard
        .file
        .as_ref()
        .expect("Unix TempGuard must retain live handle after take_file");
    let pinned_meta = pinned.metadata().expect("fstat pinned handle");
    let (orig_dev, orig_ino) = (pinned_meta.dev(), pinned_meta.ino());

    fs::remove_file(&path).expect("unlink original temp path");
    fs::write(&path, b"recreated-draft-bytes").expect("recreate temp path");
    let new_meta = fs::symlink_metadata(&path).expect("new occupant meta");
    assert_ne!(
        (new_meta.dev(), new_meta.ino()),
        (orig_dev, orig_ino),
        "retained open handle must prevent OS inode recycling before Drop cleanup"
    );
    drop(guard);
    assert_eq!(
        fs::read(&path).expect("replacement occupant must survive inode-mismatch Drop"),
        b"recreated-draft-bytes"
    );

    // 2. Normal Drop in a 0700 parent removes the matching temp file.
    let clean_guard = super::TempGuard::create(&final_path).expect("create clean guard");
    let clean_path = clean_guard.path.clone();
    assert!(clean_path.exists());
    drop(clean_guard);
    assert!(
        !clean_path.exists(),
        "matching draft temp file in 0700 parent must be unlinked on Drop"
    );

    // 3. Untrusted non-sticky 0777 parent skips unlink even when inode matches.
    let shared = dir.path().join("shared-777");
    fs::create_dir(&shared).expect("create shared");
    fs::set_permissions(&shared, fs::Permissions::from_mode(0o777)).expect("chmod 0777");
    let shared_target = shared.join("sample.draft");
    let shared_guard = super::TempGuard::create(&shared_target).expect("create shared guard");
    let shared_path = shared_guard.path.clone();
    drop(shared_guard);
    assert!(
        shared_path.exists(),
        "Drop must conservatively skip unlink in untrusted 0777 parent"
    );

    // 4. Disarm releases the retained handle without unlinking the file.
    let mut disarmed = super::TempGuard::create(&final_path).expect("create disarmed guard");
    let disarmed_path = disarmed.path.clone();
    disarmed.disarm();
    assert!(
        disarmed.file.is_none(),
        "disarm must drop the retained handle immediately"
    );
    drop(disarmed);
    assert!(
        disarmed_path.exists(),
        "disarmed TempGuard must NOT unlink the staged file"
    );
}

#[cfg(windows)]
fn assert_windows_handle_still_open(path: &Path) {
    use std::os::windows::fs::OpenOptionsExt;

    const ERROR_SHARING_VIOLATION: i32 = 32;
    let err = fs::OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(path)
        .expect_err("exclusive share_mode(0) open must fail while a staged handle is still live");
    assert_eq!(
        err.raw_os_error(),
        Some(ERROR_SHARING_VIOLATION),
        "expected ERROR_SHARING_VIOLATION while staged handle is open, got: {err:?}"
    );
}

#[cfg(windows)]
fn assert_windows_no_open_handles(path: &Path) {
    use std::os::windows::fs::OpenOptionsExt;

    let probe = fs::OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(path)
        .expect("exclusive share_mode(0) open must succeed once all staged handles are closed");
    drop(probe);
}

#[cfg(windows)]
#[test]
fn windows_draft_temp_guard_conservatively_retains_staged_and_preserves_substituted() {
    use std::io::Write as _;

    let dir = tempdir().unwrap();
    let final_path = dir.path().join("sample.draft");

    // 1. Normal Drop conservatively retains the staged draft temp file without issuing
    // path-based deletion or `FileDispositionInfo`, and closes its handle cleanly.
    let mut clean_guard = super::TempGuard::create(&final_path).expect("create clean guard");
    clean_guard
        .file
        .as_mut()
        .expect("open draft temp")
        .write_all(b"clean-draft-staged")
        .expect("write");
    let clean_path = clean_guard.path.clone();
    assert!(clean_guard.file.is_some());
    assert_windows_handle_still_open(&clean_path);
    drop(clean_guard);
    assert_windows_no_open_handles(&clean_path);
    assert_eq!(
        fs::read(&clean_path).expect("staged draft temp must be conservatively retained"),
        b"clean-draft-staged"
    );
    fs::remove_file(&clean_path).expect("clean up retained staged draft");

    // 2. Substitution after take_file() leaves both replacement occupant and moved-aside staged
    // draft intact on Drop, with no leaked open handle.
    let mut guard = super::TempGuard::create(&final_path).expect("create sub guard");
    guard
        .file
        .as_mut()
        .expect("open draft temp")
        .write_all(b"original-draft-staged")
        .expect("write");
    let path = guard.path.clone();
    let cloned = guard.take_file().expect("take duplicated handle");
    drop(cloned);
    assert!(
        guard.file.is_some(),
        "Windows TempGuard must retain live handle after take_file"
    );
    assert_windows_handle_still_open(&path);

    let moved_aside = dir.path().join(".draft-moved-aside.tmp");
    fs::rename(&path, &moved_aside).expect("move staged path aside");
    fs::write(&path, b"substituted-draft-occupant").expect("create replacement occupant");
    assert_windows_handle_still_open(&moved_aside);
    drop(guard);
    assert_windows_no_open_handles(&moved_aside);
    assert_eq!(
        fs::read(&path).expect("substituted occupant must survive TempGuard Drop"),
        b"substituted-draft-occupant"
    );
    assert_eq!(
        fs::read(&moved_aside).expect("moved-aside staged draft must remain untouched"),
        b"original-draft-staged"
    );
    fs::remove_file(&moved_aside).expect("clean up moved-aside staged draft");
}

#[cfg(windows)]
#[test]
fn windows_draft_temp_guard_disarm_and_post_rename_drop_preserve_target() {
    use std::io::Write as _;

    let dir = tempdir().unwrap();
    let final_path = dir.path().join("sample.draft");
    fs::write(&final_path, b"old-draft").expect("write initial draft");

    // 1. Live replace succeeds via cloned handle while TempGuard retains the original handle;
    // disarm() closes the retained handle immediately with zero stray temp files and zero
    // dangling handle on `final_path`.
    let mut guard = super::TempGuard::create(&final_path).expect("create guard");
    guard
        .file
        .as_mut()
        .expect("open draft temp")
        .write_all(b"draft-live-bytes")
        .expect("write staged");
    let staged_path = guard.path.clone();
    let cloned = guard.take_file().expect("take cloned handle");
    navo_fs::native_replace_user_durable_file(cloned, &staged_path, &final_path)
        .expect("replace must succeed while TempGuard retains creation handle");
    assert_windows_handle_still_open(&final_path);
    guard.disarm();
    assert!(
        guard.file.is_none(),
        "disarm must release the retained handle immediately"
    );
    assert_windows_no_open_handles(&final_path);
    drop(guard);
    let entries: Vec<_> = fs::read_dir(dir.path())
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(entries, vec!["sample.draft".to_owned()]);
    assert_eq!(
        fs::read(&final_path).expect("read replaced draft"),
        b"draft-live-bytes"
    );
    assert_windows_no_open_handles(&final_path);
    fs::remove_file(&final_path).expect("clean up disarmed draft");

    // 2. Post-rename Drop without disarm (simulated replace error after rename) must NOT
    // delete the live renamed destination or leak its handle.
    let final_path2 = dir.path().join("sample2.draft");
    fs::write(&final_path2, b"old-draft-2").expect("write initial draft2");
    let err = super::write_durable_with_replace(
        &final_path2,
        b"post-rename-draft-live",
        &mut |_| Ok(()),
        &mut |staged, src, dst| {
            navo_fs::native_replace_user_durable_file(staged, src, dst)?;
            assert_windows_handle_still_open(dst);
            Err(io::Error::other("simulated post-rename error"))
        },
    )
    .expect_err("simulated post-rename error must propagate");
    assert!(err.to_string().contains("simulated post-rename error"));
    assert_windows_no_open_handles(&final_path2);
    assert_eq!(
        fs::read(&final_path2).expect("live renamed draft must survive post-rename TempGuard Drop"),
        b"post-rename-draft-live"
    );
    fs::remove_file(&final_path2).expect("clean up post-rename draft");
}

#[cfg(windows)]
#[test]
fn windows_draft_write_durable_error_preserves_substituted_temp_occupant() {
    let dir = tempdir().expect("tempdir");
    let final_path = dir.path().join("sample.draft");
    let moved_aside = dir.path().join("moved-aside.draft");
    let mut substituted_path = PathBuf::new();

    let err = super::write_durable_with_replace(
        &final_path,
        b"draft-bytes",
        &mut |_| Ok(()),
        &mut |staged, src, _dst| {
            drop(staged);
            fs::rename(src, &moved_aside)?;
            fs::write(src, b"recreated-draft-occupant")?;
            assert_windows_handle_still_open(&moved_aside);
            substituted_path = src.to_path_buf();
            Err(io::Error::other("simulated windows replace failure"))
        },
    )
    .expect_err("simulated failure must propagate");
    assert!(
        err.to_string()
            .contains("simulated windows replace failure")
    );
    assert_windows_no_open_handles(&moved_aside);
    assert_eq!(
        fs::read(&substituted_path).expect("substituted temp occupant must survive TempGuard Drop"),
        b"recreated-draft-occupant"
    );
    assert_eq!(
        fs::read(&moved_aside).expect("moved-aside staged file must survive"),
        b"draft-bytes"
    );
}
