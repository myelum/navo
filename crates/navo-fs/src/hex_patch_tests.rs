//! Red-first unit tests for sparse hex patch overlay, undo/redo, streaming durable save,
//! file-stamp conflict refusal, and crash/replace fault recovery.

use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, SystemTime};

use navo_core::paging::ByteSource;

use super::{
    HEX_SAVE_CHUNK, HexFileStamp, HexPatchOverlay, HexSaveError, PatchedByteSource, SaveFaultStage,
    save_patched_file, save_patched_file_with_hook,
};

struct WindowedSource {
    bytes: Vec<u8>,
    max_single_read: AtomicUsize,
}

impl WindowedSource {
    fn new(bytes: Vec<u8>) -> Self {
        Self {
            bytes,
            max_single_read: AtomicUsize::new(0),
        }
    }

    fn max_read(&self) -> usize {
        self.max_single_read.load(Ordering::Relaxed)
    }
}

impl ByteSource for WindowedSource {
    fn len(&self) -> u64 {
        self.bytes.len() as u64
    }

    fn read_at(&self, offset: u64, buf: &mut [u8]) -> Result<usize, String> {
        self.max_single_read.fetch_max(buf.len(), Ordering::Relaxed);
        self.bytes.as_slice().read_at(offset, buf)
    }
}

fn dir_entries(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(dir)
        .expect("read dir")
        .map(|entry| {
            entry
                .expect("dir entry")
                .file_name()
                .to_string_lossy()
                .into_owned()
        })
        .collect();
    names.sort();
    names
}

fn read_boundary_window(patched: &PatchedByteSource<WindowedSource>, boundary: u64) -> [u8; 4] {
    let mut window = [0u8; 4];
    let read = patched
        .read_range(boundary - 2, &mut window)
        .expect("read_range");
    assert_eq!(read, 4);
    window
}

#[test]
fn hex_patch_overlay_overwrites_across_chunks_and_undo_redo_restores_clean_state() {
    let total = HEX_SAVE_CHUNK * 2 + 512;
    let base_bytes: Vec<u8> = (0..total).map(|i| (i % 251) as u8).collect();
    let base = Arc::new(WindowedSource::new(base_bytes.clone()));
    let patched = PatchedByteSource::new(base.clone());

    let boundary = HEX_SAVE_CHUNK as u64;
    let (orig_0, orig_prev, orig_curr, orig_tail) = (
        base_bytes[0],
        base_bytes[HEX_SAVE_CHUNK - 1],
        base_bytes[HEX_SAVE_CHUNK],
        base_bytes[total - 1],
    );

    {
        let mut overlay = patched.overlay().write().expect("overlay lock");
        assert!(!overlay.is_dirty());
        assert_eq!(overlay.patched_count(), 0);
        assert!(overlay.overwrite_byte(0, orig_0, orig_0 ^ 0xFF));
        assert!(overlay.overwrite_range(boundary - 1, &[orig_prev, orig_curr], &[0xDE, 0xAD]));
        assert!(overlay.overwrite_byte((total - 1) as u64, orig_tail, 0x5A));
        assert!(overlay.is_dirty());
        assert_eq!(overlay.patched_count(), 4);
        assert!(overlay.is_offset_patched(0) && overlay.is_offset_patched(boundary));
        assert!(!overlay.is_offset_patched(1));
    }

    let left = base_bytes[HEX_SAVE_CHUNK - 2];
    let right = base_bytes[HEX_SAVE_CHUNK + 1];
    assert_eq!(
        read_boundary_window(&patched, boundary),
        [left, 0xDE, 0xAD, right]
    );
    assert!(base.max_read() <= 4);

    // Undo all 3 edits -> restores original bytes and clears is_dirty().
    {
        let mut overlay = patched.overlay().write().expect("overlay lock");
        assert_eq!(overlay.undo(), Some((total - 1) as u64));
        assert_eq!(overlay.undo(), Some(boundary - 1));
        assert_eq!(overlay.undo(), Some(0));
        assert!(!overlay.is_dirty());
        assert_eq!(overlay.patched_count(), 0);
        assert_eq!(overlay.undo(), None);
    }
    assert_eq!(
        read_boundary_window(&patched, boundary),
        [left, orig_prev, orig_curr, right]
    );

    // Redo reapplies edits in order.
    {
        let mut overlay = patched.overlay().write().expect("overlay lock");
        assert_eq!(overlay.redo(), Some(0));
        assert_eq!(overlay.redo(), Some(boundary - 1));
        assert!(overlay.is_dirty());
        assert_eq!(overlay.patched_count(), 3);
    }
    assert_eq!(
        read_boundary_window(&patched, boundary),
        [left, 0xDE, 0xAD, right]
    );
}

#[test]
fn hex_patch_streaming_durable_save_commits_multi_chunk_file_and_updates_stamp() {
    let dir = tempfile::tempdir().expect("tempdir");
    let target = dir.path().join("firmware.bin");
    let total = HEX_SAVE_CHUNK * 2 + 1024;
    let mut expected_bytes: Vec<u8> = (0..total).map(|i| ((i * 7 + 3) % 256) as u8).collect();
    fs::write(&target, &expected_bytes).expect("write fixture");

    let initial_stamp = HexFileStamp::from_path(&target).expect("capture initial stamp");
    let mut overlay = HexPatchOverlay::new();
    let edits = [
        (0u64, 0xAAu8),
        ((HEX_SAVE_CHUNK - 1) as u64, 0xBBu8),
        (HEX_SAVE_CHUNK as u64, 0xCCu8),
        ((total - 1) as u64, 0xDDu8),
    ];
    for (offset, value) in edits {
        let orig = expected_bytes[offset as usize];
        overlay.overwrite_byte(offset, orig, value);
        expected_bytes[offset as usize] = value;
    }

    let patches = overlay.snapshot_patches();
    let new_stamp = save_patched_file(&target, &initial_stamp, &patches).expect("durable save");
    overlay.clear();

    assert!(!overlay.is_dirty());
    assert_eq!(new_stamp.len, total as u64);
    assert_eq!(fs::read(&target).expect("read saved"), expected_bytes);
    assert_eq!(dir_entries(dir.path()), vec!["firmware.bin".to_owned()]);
}

#[test]
fn hex_patch_save_refuses_when_file_changed_on_disk_and_leaves_newer_file_untouched() {
    let dir = tempfile::tempdir().expect("tempdir");
    let target = dir.path().join("data.bin");
    fs::write(&target, b"0123456789abcdef").expect("write original");
    let initial_stamp = HexFileStamp::from_path(&target).expect("initial stamp");

    // Case 1: External modification changes file size and contents.
    let newer_resized = b"EXTERNAL_NEWER_CONTENT_LONGER";
    fs::write(&target, newer_resized).expect("external rewrite");

    let mut patches = BTreeMap::new();
    patches.insert(0, 0xFF);
    let err = save_patched_file(&target, &initial_stamp, &patches)
        .expect_err("must refuse save when size changed on disk");
    assert!(
        matches!(err, HexSaveError::FileChangedOnDisk),
        "expected FileChangedOnDisk, got {err:?}"
    );
    assert_eq!(
        fs::read(&target).expect("read after refusal"),
        newer_resized
    );
    assert_eq!(dir_entries(dir.path()), vec!["data.bin".to_owned()]);

    // Case 2: External modification keeps exact same size but changes mtime/content.
    let same_len_target = dir.path().join("same_len.bin");
    fs::write(&same_len_target, b"aaaaaaaaaaaaaaaa").expect("write original");
    let stamp2 = HexFileStamp::from_path(&same_len_target).expect("stamp2");
    fs::write(&same_len_target, b"bbbbbbbbbbbbbbbb").expect("same-len rewrite");
    let later = SystemTime::now() + Duration::from_secs(120);
    File::options()
        .write(true)
        .open(&same_len_target)
        .expect("open for mtime")
        .set_modified(later)
        .expect("advance mtime");

    let err2 = save_patched_file(&same_len_target, &stamp2, &patches)
        .expect_err("must refuse save when mtime changed on disk");
    assert!(
        matches!(err2, HexSaveError::FileChangedOnDisk),
        "expected FileChangedOnDisk, got {err2:?}"
    );
    assert_eq!(
        fs::read(&same_len_target).expect("read same_len after refusal"),
        b"bbbbbbbbbbbbbbbb"
    );
    assert_eq!(
        dir_entries(dir.path()),
        vec!["data.bin".to_owned(), "same_len.bin".to_owned()]
    );
}

#[test]
fn hex_patch_crash_or_replace_fault_leaves_original_intact_with_zero_temp_files() {
    let dir = tempfile::tempdir().expect("tempdir");
    let target = dir.path().join("precious.bin");
    let original: Vec<u8> = (0..(HEX_SAVE_CHUNK + 128))
        .map(|i| (i % 199) as u8)
        .collect();
    fs::write(&target, &original).expect("write precious");
    let stamp = HexFileStamp::from_path(&target).expect("stamp");
    let mut patches = BTreeMap::new();
    patches.insert(0, original[0] ^ 0xFF);
    patches.insert(HEX_SAVE_CHUNK as u64, 0x42);

    // Fault 1: I/O error mid-stream after first chunk.
    let err = save_patched_file_with_hook(&target, &stamp, &patches, &mut |stage| {
        if stage == SaveFaultStage::AfterFirstChunk {
            return Err(io::Error::other("simulated disk full mid-stream"));
        }
        Ok(())
    })
    .expect_err("simulated mid-stream fault must fail");
    assert!(matches!(err, HexSaveError::Io(_)), "got {err:?}");
    assert_eq!(fs::read(&target).expect("original intact"), original);
    #[cfg(unix)]
    assert_eq!(dir_entries(dir.path()), vec!["precious.bin".to_owned()]);
    #[cfg(not(unix))]
    {
        let entries = dir_entries(dir.path());
        assert!(entries.iter().any(|name| name == "precious.bin"));
        assert!(
            entries.iter().all(|name| {
                name == "precious.bin" || (name.starts_with(".navo-hex-") && name.ends_with(".tmp"))
            }),
            "unexpected non-staged entries on non-Unix: {entries:?}"
        );
    }

    // Fault 2: Crash right before durable replace.
    let err = save_patched_file_with_hook(&target, &stamp, &patches, &mut |stage| {
        if stage == SaveFaultStage::BeforeReplace {
            return Err(io::Error::other("simulated crash before replace"));
        }
        Ok(())
    })
    .expect_err("simulated pre-replace fault must fail");
    assert!(matches!(err, HexSaveError::Io(_)), "got {err:?}");
    assert_eq!(fs::read(&target).expect("original intact"), original);
    #[cfg(unix)]
    assert_eq!(dir_entries(dir.path()), vec!["precious.bin".to_owned()]);
    #[cfg(not(unix))]
    {
        let entries = dir_entries(dir.path());
        assert!(entries.iter().any(|name| name == "precious.bin"));
        assert!(
            entries.iter().all(|name| {
                name == "precious.bin" || (name.starts_with(".navo-hex-") && name.ends_with(".tmp"))
            }),
            "unexpected non-staged entries on non-Unix: {entries:?}"
        );
    }
}

#[test]
fn hex_patch_save_supports_255_byte_filename_without_enametoolong() {
    let dir = tempfile::tempdir().expect("tempdir");
    let long_name = format!("{}.bin", "a".repeat(251));
    assert_eq!(long_name.len(), 255);
    let target = dir.path().join(&long_name);
    fs::write(&target, b"0123456789abcdef").expect("write 255-byte name fixture");
    let stamp = HexFileStamp::from_path(&target).expect("initial stamp");

    let mut patches = BTreeMap::new();
    patches.insert(0, 0xEE);
    save_patched_file(&target, &stamp, &patches).expect("save 255-byte filename");

    let saved = fs::read(&target).expect("read saved");
    assert_eq!(saved[0], 0xEE);
    assert_eq!(&saved[1..], b"123456789abcdef");
    assert_eq!(dir_entries(dir.path()), vec![long_name]);
}

#[cfg(unix)]
#[test]
fn hex_patch_save_preserves_target_when_staged_file_is_substituted_on_unix() {
    use std::os::unix::fs::{MetadataExt, PermissionsExt};

    let dir = tempfile::tempdir().expect("tempdir");
    let shared = dir.path().join("shared");
    fs::create_dir(&shared).expect("create shared dir");
    fs::set_permissions(&shared, fs::Permissions::from_mode(0o777)).expect("chmod shared dir");

    let target = shared.join("user-file.bin");
    let original = b"original-user-bytes";
    fs::write(&target, original).expect("write target");
    let old_ino = fs::symlink_metadata(&target).expect("target meta").ino();
    let stamp = HexFileStamp::from_path(&target).expect("initial stamp");

    let mut patches = BTreeMap::new();
    patches.insert(0, b'X');
    let shared_ref = shared.clone();
    let mut substituted_path = std::path::PathBuf::new();
    let mut attacker_ino = 0u64;
    let err = save_patched_file_with_hook(&target, &stamp, &patches, &mut |stage| {
        if stage == SaveFaultStage::BeforeReplace {
            let staged = fs::read_dir(&shared_ref)?
                .filter_map(|e| e.ok())
                .find(|e| e.file_name().to_string_lossy().starts_with(".navo-hex-"))
                .map(|e| e.path())
                .ok_or_else(|| io::Error::other("staged hex file missing"))?;
            let attacker = shared_ref.join(".attacker.tmp");
            fs::write(&attacker, b"attacker-payload")?;
            fs::rename(&attacker, &staged)?;
            attacker_ino = fs::symlink_metadata(&staged)?.ino();
            substituted_path = staged;
        }
        Ok(())
    })
    .expect_err("substituted hex staging file must fail without overwriting target");

    assert!(matches!(err, HexSaveError::Io(_)), "got {err:?}");
    assert_eq!(fs::read(&target).expect("target intact"), original);
    assert_eq!(
        fs::symlink_metadata(&target).expect("target meta").ino(),
        old_ino,
        "original destination inode must survive staging substitution"
    );
    assert_eq!(
        fs::read(&substituted_path).expect("substituted source occupant must survive guard Drop"),
        b"attacker-payload"
    );
    assert_eq!(
        fs::symlink_metadata(&substituted_path)
            .expect("substituted source meta")
            .ino(),
        attacker_ino
    );
    let stage_dirs: Vec<_> = fs::read_dir(&shared)
        .expect("read shared dir")
        .filter_map(|e| e.ok())
        .filter(|e| e.file_name().to_string_lossy().starts_with(".navo-stage-"))
        .collect();
    assert!(stage_dirs.is_empty(), "staging dir leaked: {stage_dirs:?}");
}

#[cfg(unix)]
#[test]
fn hex_patch_save_preserves_substituted_source_occupant_in_private_dir() {
    use std::os::unix::fs::MetadataExt;
    use std::path::PathBuf;

    let dir = tempfile::tempdir().expect("tempdir");
    let target = dir.path().join("doc.bin");
    fs::write(&target, b"original-doc-bytes").expect("write target");
    let stamp = HexFileStamp::from_path(&target).expect("initial stamp");
    let mut patches = BTreeMap::new();
    patches.insert(0, b'Z');

    let dir_ref = dir.path().to_path_buf();
    let mut foreign_path = PathBuf::new();
    let mut foreign_ino = 0u64;
    let err = save_patched_file_with_hook(&target, &stamp, &patches, &mut |stage| {
        if stage == SaveFaultStage::BeforeReplace {
            let staged = fs::read_dir(&dir_ref)?
                .filter_map(|e| e.ok())
                .find(|e| e.file_name().to_string_lossy().starts_with(".navo-hex-"))
                .map(|e| e.path())
                .ok_or_else(|| io::Error::other("staged hex file missing"))?;
            let replacement = dir_ref.join(".concurrent-writer.tmp");
            fs::write(&replacement, b"concurrent-hex-occupant")?;
            fs::rename(&replacement, &staged)?;
            foreign_ino = fs::symlink_metadata(&staged)?.ino();
            foreign_path = staged;
        }
        Ok(())
    })
    .expect_err("substitution must fail");
    assert!(matches!(err, HexSaveError::Io(_)), "got {err:?}");
    assert_eq!(
        fs::read(&target).expect("target intact"),
        b"original-doc-bytes"
    );
    assert_eq!(
        fs::read(&foreign_path).expect("concurrent source occupant must survive in 0700 dir"),
        b"concurrent-hex-occupant"
    );
    assert_eq!(
        fs::symlink_metadata(&foreign_path).expect("meta").ino(),
        foreign_ino
    );
}

#[cfg(unix)]
#[test]
fn hex_patch_save_preserves_recreated_source_occupant_on_restore_collision() {
    use std::os::unix::fs::MetadataExt;
    use std::path::PathBuf;

    let dir2 = tempfile::tempdir().expect("tempdir");
    let target2 = dir2.path().join("collide.bin");
    fs::write(&target2, b"original-collide").expect("write target2");
    let stamp2 = HexFileStamp::from_path(&target2).expect("stamp2");
    let mut patches = BTreeMap::new();
    patches.insert(0, b'Z');

    let recreated_path = std::cell::RefCell::new(PathBuf::new());
    let mut recreated_ino = 0u64;
    let mut capture_temp = || {
        let found = fs::read_dir(dir2.path())?
            .filter_map(|e| e.ok())
            .find(|e| e.file_name().to_string_lossy().starts_with(".navo-hex-"))
            .map(|e| e.path())
            .ok_or_else(|| io::Error::other("hex temp missing before quarantine"))?;
        *recreated_path.borrow_mut() = found;
        Ok(())
    };
    let mut trigger_collision = |_stage_path: &Path| {
        let temp = recreated_path.borrow().clone();
        fs::write(&temp, b"recreated-during-quarantine")?;
        recreated_ino = fs::symlink_metadata(&temp)?.ino();
        fs::remove_file(&target2)?;
        fs::create_dir(&target2)?;
        Ok(())
    };
    let mut hooks = crate::durable_replace::unix::ReplaceHooks {
        before_quarantine_move: Some(&mut capture_temp),
        after_quarantine_move: Some(&mut trigger_collision),
        ..crate::durable_replace::unix::ReplaceHooks::default()
    };
    let err2 = super::save_patched_file_with_replace_hooks(&target2, &stamp2, &patches, &mut hooks)
        .expect_err("restoration collision must fail");
    let msg = err2.to_string();
    let (_, rest) = msg
        .rsplit_once("preserved relative to pinned parent directory as ")
        .unwrap_or_else(|| panic!("expected qualified preserved path in hex save error: {msg}"));
    let (rel_path, qualifier) = rest
        .split_once(" (originally under ")
        .unwrap_or_else(|| panic!("expected original-parent qualifier in hex save error: {msg}"));
    assert!(
        qualifier.contains("current path may differ if an ancestor directory was renamed"),
        "expected ancestor-rename caveat in hex save error: {msg}"
    );
    let preserved = dir2.path().join(rel_path);
    assert_eq!(
        fs::read(&preserved).expect("quarantined patched hex file must survive"),
        b"Zriginal-collide"
    );
    let recreated_final = recreated_path.into_inner();
    assert_eq!(
        fs::read(&recreated_final).expect("recreated source occupant MUST survive guard Drop"),
        b"recreated-during-quarantine"
    );
    assert_eq!(
        fs::symlink_metadata(&recreated_final).expect("meta").ino(),
        recreated_ino
    );
}

#[cfg(unix)]
#[test]
fn hex_patch_temp_guard_retains_live_handle_through_cleanup_and_disarm() {
    use std::os::unix::fs::{MetadataExt, PermissionsExt};

    // 1. Retained handle pins (dev, ino) across take_file() + Drop so unlinking and recreating
    // the path cannot recycle the inode and Drop skips unlinking the replacement.
    let dir = tempfile::tempdir().expect("tempdir");
    let target = dir.path().join("target.bin");
    let mut guard = super::TempFileGuard::create(&target).expect("create temp guard");
    guard.write_all(b"original-staged").expect("write staged");
    let path = guard.path.clone();
    let cloned = guard.take_file().expect("take cloned handle");
    drop(cloned);
    let pinned = guard
        .file
        .as_ref()
        .expect("Unix guard must retain live handle after take_file");
    let pinned_meta = pinned.metadata().expect("fstat pinned handle");
    let (orig_dev, orig_ino) = (pinned_meta.dev(), pinned_meta.ino());

    fs::remove_file(&path).expect("unlink original staged path");
    fs::write(&path, b"new-occupant-bytes").expect("recreate path with new file");
    let new_meta = fs::symlink_metadata(&path).expect("new occupant meta");
    assert_ne!(
        (new_meta.dev(), new_meta.ino()),
        (orig_dev, orig_ino),
        "retained open handle must prevent OS inode recycling before Drop cleanup"
    );
    drop(guard);
    assert_eq!(
        fs::read(&path).expect("replacement occupant must survive inode-mismatch Drop"),
        b"new-occupant-bytes"
    );

    // 2. Normal Drop in a 0700 parent removes the matching temp file.
    let clean_guard = super::TempFileGuard::create(&target).expect("create clean guard");
    let clean_path = clean_guard.path.clone();
    assert!(clean_path.exists());
    drop(clean_guard);
    assert!(
        !clean_path.exists(),
        "matching temp file in 0700 parent must be unlinked on Drop"
    );

    // 3. Untrusted non-sticky 0777 parent skips unlink even when inode matches.
    let shared = dir.path().join("shared-777");
    fs::create_dir(&shared).expect("create shared");
    fs::set_permissions(&shared, fs::Permissions::from_mode(0o777)).expect("chmod 0777");
    let shared_target = shared.join("target.bin");
    let shared_guard = super::TempFileGuard::create(&shared_target).expect("create shared guard");
    let shared_path = shared_guard.path.clone();
    drop(shared_guard);
    assert!(
        shared_path.exists(),
        "Drop must conservatively skip unlink in untrusted 0777 parent"
    );

    // 4. Disarm releases the retained handle without unlinking the file.
    let mut disarmed = super::TempFileGuard::create(&target).expect("create disarmed guard");
    let disarmed_path = disarmed.path.clone();
    disarmed.disarm();
    assert!(
        disarmed.file.is_none(),
        "disarm must drop the retained handle immediately"
    );
    drop(disarmed);
    assert!(
        disarmed_path.exists(),
        "disarmed guard must NOT unlink the staged file"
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
fn windows_hex_patch_temp_guard_conservatively_retains_staged_and_preserves_substituted() {
    let dir = tempfile::tempdir().expect("tempdir");
    let target = dir.path().join("target.bin");
    fs::write(&target, b"target-original").expect("write target");

    // 1. Normal Drop conservatively retains the staged file without issuing path-based deletion
    // or `FileDispositionInfo`, and closes its handle cleanly.
    let mut clean_guard = super::TempFileGuard::create(&target).expect("create clean guard");
    clean_guard.write_all(b"clean-hex-staged").expect("write");
    let clean_path = clean_guard.path.clone();
    assert!(clean_guard.file.is_some());
    assert_windows_handle_still_open(&clean_path);
    drop(clean_guard);
    assert_windows_no_open_handles(&clean_path);
    assert_eq!(
        fs::read(&clean_path).expect("staged temp file must be conservatively retained on Windows"),
        b"clean-hex-staged"
    );
    fs::remove_file(&clean_path).expect("clean up retained staged file");
    assert_eq!(
        fs::read(&target).expect("target intact"),
        b"target-original"
    );

    // 2. Substitution after take_file(): retaining the live handle through Drop leaves both
    // the substituted occupant and the moved-aside staged file untouched, with target intact.
    let mut guard = super::TempFileGuard::create(&target).expect("create sub guard");
    guard.write_all(b"original-hex-staged").expect("write");
    let path = guard.path.clone();
    let cloned = guard.take_file().expect("take duplicated handle");
    drop(cloned);
    assert!(
        guard.file.is_some(),
        "Windows TempFileGuard must retain live handle after take_file"
    );
    assert_windows_handle_still_open(&path);

    let moved_aside = dir.path().join(".hex-moved-aside.tmp");
    fs::rename(&path, &moved_aside).expect("move staged path aside");
    fs::write(&path, b"substituted-hex-occupant").expect("create replacement occupant");
    assert_windows_handle_still_open(&moved_aside);
    drop(guard);
    assert_windows_no_open_handles(&moved_aside);
    assert_eq!(
        fs::read(&path).expect("substituted occupant must survive TempFileGuard Drop"),
        b"substituted-hex-occupant"
    );
    assert_eq!(
        fs::read(&moved_aside).expect("moved-aside staged file must remain untouched"),
        b"original-hex-staged"
    );
    assert_eq!(
        fs::read(&target).expect("target intact"),
        b"target-original"
    );
    fs::remove_file(&moved_aside).expect("clean up moved-aside staged file");
}

#[cfg(windows)]
#[test]
fn windows_hex_patch_temp_guard_disarm_and_post_rename_drop_preserve_target() {
    let dir = tempfile::tempdir().expect("tempdir");
    let target = dir.path().join("target.bin");
    fs::write(&target, b"old-hex").expect("write target");

    // 1. Live replace succeeds via cloned handle while guard retains the original handle;
    // disarm() closes the retained handle immediately with zero leftover temp files and zero
    // dangling handle on `target`.
    let mut guard = super::TempFileGuard::create(&target).expect("create guard");
    guard.write_all(b"patched-hex-live").expect("write staged");
    let staged_path = guard.path.clone();
    let cloned = guard.take_file().expect("take cloned handle");
    crate::native_replace_user_durable_file(cloned, &staged_path, &target)
        .expect("replace must succeed while TempFileGuard retains creation handle");
    assert_windows_handle_still_open(&target);
    guard.disarm();
    assert!(
        guard.file.is_none(),
        "disarm must release the retained handle immediately"
    );
    assert_windows_no_open_handles(&target);
    drop(guard);
    assert_eq!(dir_entries(dir.path()), vec!["target.bin".to_owned()]);
    assert_eq!(
        fs::read(&target).expect("read replaced target"),
        b"patched-hex-live"
    );
    assert_windows_no_open_handles(&target);
    fs::remove_file(&target).expect("clean up disarmed target");

    // 2. Post-rename Drop without disarm (e.g. post-rename flush failure) must NOT delete
    // the already-renamed live target or leak its handle.
    let target2 = dir.path().join("target2.bin");
    fs::write(&target2, b"old-hex-2").expect("write target2");
    let mut post_rename_guard = super::TempFileGuard::create(&target2).expect("create guard2");
    post_rename_guard
        .write_all(b"post-rename-hex-live")
        .expect("write staged2");
    let staged_path2 = post_rename_guard.path.clone();
    let cloned2 = post_rename_guard.take_file().expect("take cloned handle2");
    crate::native_replace_user_durable_file(cloned2, &staged_path2, &target2)
        .expect("replace2 must succeed");
    assert_windows_handle_still_open(&target2);
    drop(post_rename_guard);
    assert_windows_no_open_handles(&target2);
    assert_eq!(
        fs::read(&target2).expect("live target2 must survive post-rename Drop"),
        b"post-rename-hex-live"
    );
    fs::remove_file(&target2).expect("clean up post-rename target2");

    // 3. Disarm without replace releases the handle immediately and leaves the staged file intact on Drop.
    let mut disarmed = super::TempFileGuard::create(&target).expect("create disarmed guard");
    let disarmed_path = disarmed.path.clone();
    assert_windows_handle_still_open(&disarmed_path);
    disarmed.disarm();
    assert!(disarmed.file.is_none());
    assert_windows_no_open_handles(&disarmed_path);
    drop(disarmed);
    assert!(
        disarmed_path.exists(),
        "disarmed TempFileGuard must NOT delete the staged file"
    );
    assert_windows_no_open_handles(&disarmed_path);
}
