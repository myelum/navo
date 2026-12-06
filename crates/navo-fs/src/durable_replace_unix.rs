//! Unix handle-verified durable replacement through a cross-UID isolated `0700` staging dir.
use std::ffi::OsStr;
use std::path::Path;
use std::{fs, io};

use rustix::fs::{
    AtFlags, FileType, Mode, OFlags, Stat, fstat, open, openat, renameat, statat, unlinkat,
};
use rustix::io::Errno;
use rustix::process::{Uid, geteuid};

#[path = "durable_replace_unix_acl.rs"]
mod acl;
#[path = "durable_replace_unix_stage.rs"]
mod stage;

use acl::parent_prevents_foreign_swap;
#[cfg(all(test, target_os = "linux"))]
pub(crate) use acl::{
    BTRFS_SUPER_MAGIC, EXT4_SUPER_MAGIC, F2FS_SUPER_MAGIC, OVERLAYFS_SUPER_MAGIC, RAMFS_MAGIC,
    TMPFS_MAGIC, XFS_SUPER_MAGIC, classify_linux_acl_xattr,
};
#[cfg(test)]
pub(crate) use acl::{
    classify_macos_acl_null_errno,
    parent_prevents_foreign_swap as test_parent_prevents_foreign_swap, verify_exclusive_stage_dir,
};
#[cfg(test)]
pub(crate) use stage::restore_entry_via_linkat;
use stage::{ExclusiveStageDir, RestoreTarget};

pub(super) const STAGED_ENTRY: &str = "staged";

/// Open regular-file handle and pinned `(dev, ino)` identity for a staged sibling on Unix.
pub(super) struct UnixStaged {
    file: fs::File,
    dev: i128,
    ino: i128,
}

type MoveHook<'a> = &'a mut dyn FnMut() -> io::Result<()>;
type StagePathHook<'a> = &'a mut dyn FnMut(&Path) -> io::Result<()>;

/// Optional deterministic hooks injected by tests around staging, quarantine, and cleanup.
#[derive(Default)]
pub(crate) struct ReplaceHooks<'a> {
    pub(crate) after_stage_mkdir: Option<StagePathHook<'a>>,
    pub(crate) before_quarantine_move: Option<MoveHook<'a>>,
    pub(crate) after_quarantine_move: Option<StagePathHook<'a>>,
    pub(crate) before_post_rename_verify: Option<StagePathHook<'a>>,
    pub(crate) after_target_replace: Option<StagePathHook<'a>>,
    pub(crate) before_stage_dir_remove: Option<StagePathHook<'a>>,
    pub(crate) sync_stage_dir: Option<MoveHook<'a>>,
    pub(crate) sync_parent_dir: Option<MoveHook<'a>>,
}

pub(super) fn stat_identity(stat: &Stat) -> (i128, i128) {
    (i128::from(stat.st_dev), i128::from(stat.st_ino))
}

fn substituted_error() -> io::Error {
    io::Error::other("staged source was substituted concurrently during durable replace")
}

/// Creates a new staging sibling without following symlinks (`O_CREAT | O_EXCL | O_NOFOLLOW`).
pub(super) fn create_staged_sibling(path: &Path) -> io::Result<fs::File> {
    let flags = OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC;
    let mode = Mode::RUSR | Mode::WUSR | Mode::RGRP | Mode::WGRP | Mode::ROTH | Mode::WOTH;
    Ok(open(path, flags, mode)?.into())
}

/// Safely removes a caller-staged sibling file on Unix ONLY when the parent directory provides
/// cross-UID isolation and `path` still resolves (without following symlinks) to the exact
/// `euid`-owned regular-file inode pinned by the still-open `staged` handle.
///
/// Keeping `staged` open across this call prevents OS `(dev, ino)` recycling between creation and
/// identity verification. Under POSIX, processes sharing the same effective UID operate in the
/// same discretionary trust domain and no `unlinkat_by_inode` syscall exists; this establishes
/// cross-UID isolation plus live-handle inode pinning, not mutual exclusion against concurrent
/// same-UID writers.
pub(super) fn remove_staged_sibling_if_same(path: &Path, staged: &fs::File) {
    let Ok(expected) = fstat(staged) else {
        return;
    };
    if FileType::from_raw_mode(expected.st_mode) != FileType::RegularFile
        || Uid::from_raw(expected.st_uid) != geteuid()
    {
        return;
    }
    let Some(name) = path.file_name() else {
        return;
    };
    let parent = match path.parent() {
        Some(dir) if !dir.as_os_str().is_empty() => dir,
        _ => Path::new("."),
    };
    let Ok(parent_dir) = open_barrier(parent) else {
        return;
    };
    if !parent_prevents_foreign_swap(&parent_dir) {
        return;
    }
    let Ok(stat) = statat(&parent_dir, name, AtFlags::SYMLINK_NOFOLLOW) else {
        return;
    };
    let matches = stat_identity(&stat) == stat_identity(&expected)
        && Uid::from_raw(stat.st_uid) == geteuid()
        && FileType::from_raw_mode(stat.st_mode) == FileType::RegularFile;
    if matches {
        let _ = unlinkat(&parent_dir, name, AtFlags::empty());
    }
}

/// Opens the target parent directory fd used both to anchor `*at` calls and to fsync metadata.
pub(super) fn open_barrier(parent: &Path) -> io::Result<fs::File> {
    let fd = open(
        parent.join("."),
        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC,
        Mode::empty(),
    )?;
    Ok(fd.into())
}

/// Adopts an already-open caller handle after verifying via `fstat` that it is a regular file.
pub(super) fn adopt_staged(file: fs::File) -> io::Result<UnixStaged> {
    let stat = fstat(&file)?;
    if FileType::from_raw_mode(stat.st_mode) != FileType::RegularFile {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "staged source must be a regular file",
        ));
    }
    let (dev, ino) = stat_identity(&stat);
    Ok(UnixStaged { file, dev, ino })
}

/// Opens `source` relative to `parent_dir` with `O_NOFOLLOW | O_NONBLOCK | O_CLOEXEC` so a
/// substituted FIFO never blocks and a symlink is never followed, then validates via `fstat`.
pub(super) fn open_staged(parent_dir: &fs::File, source: &Path) -> io::Result<UnixStaged> {
    let name = source.file_name().ok_or(io::ErrorKind::InvalidInput)?;
    let base = OFlags::NOFOLLOW | OFlags::CLOEXEC | OFlags::NONBLOCK;
    let fd = match openat(parent_dir, name, OFlags::RDONLY | base, Mode::empty()) {
        Ok(fd) => fd,
        // Write-only staged files (0200) still fsync via O_WRONLY without breaking 0400 files.
        Err(Errno::ACCESS) => openat(parent_dir, name, OFlags::WRONLY | base, Mode::empty())?,
        Err(err) => return Err(err.into()),
    };
    adopt_staged(fd.into())
}

pub(super) fn flush_staged(staged: &UnixStaged) -> io::Result<()> {
    staged.file.sync_all()
}

fn verify_entry_identity(dir: &fs::File, name: &OsStr, staged: &UnixStaged) -> io::Result<()> {
    let stat = match statat(dir, name, AtFlags::SYMLINK_NOFOLLOW) {
        Ok(stat) => stat,
        Err(Errno::NOENT) => return Err(substituted_error()),
        Err(err) => return Err(err.into()),
    };
    if stat_identity(&stat) != (staged.dev, staged.ino) {
        return Err(substituted_error());
    }
    Ok(())
}

/// If `target` was already a hard link to the same inode as `staged`, POSIX `renameat` succeeds
/// as a no-op and leaves `STAGED_ENTRY` behind in the staging directory. After confirming
/// `target` points to `(staged.dev, staged.ino)`, unlink the duplicate link only if it still
/// refers to that exact inode.
fn unlink_same_inode_leftover(stage_fd: &fs::File, staged: &UnixStaged) -> io::Result<()> {
    match statat(stage_fd, STAGED_ENTRY, AtFlags::SYMLINK_NOFOLLOW) {
        Err(Errno::NOENT) => Ok(()),
        Ok(leftover) if stat_identity(&leftover) == (staged.dev, staged.ino) => {
            match unlinkat(stage_fd, STAGED_ENTRY, AtFlags::empty()) {
                Ok(()) | Err(Errno::NOENT) => Ok(()),
                Err(err) => Err(err.into()),
            }
        }
        Ok(_) => Err(substituted_error()),
        Err(err) => Err(err.into()),
    }
}

/// Routes a post-rename error through restoration/preservation whenever `STAGED_ENTRY` may still
/// reside inside `stage_dir` (for example after a same-inode no-op `renameat` followed by a
/// concurrent target substitution).
fn handle_post_rename_error(
    stage_dir: ExclusiveStageDir<'_>,
    source: &Path,
    src_name: &OsStr,
    primary_err: io::Error,
    hooks: &mut ReplaceHooks<'_>,
) -> io::Error {
    let leftover =
        stage_dir.fd().and_then(
            |fd| match statat(fd, STAGED_ENTRY, AtFlags::SYMLINK_NOFOLLOW) {
                Ok(stat) => Ok(Some(stat)),
                Err(Errno::NOENT) => Ok(None),
                Err(err) => Err(err.into()),
            },
        );
    match leftover {
        Ok(Some(stat)) => {
            let is_dir = FileType::from_raw_mode(stat.st_mode) == FileType::Directory;
            let restore = RestoreTarget {
                source,
                src_name,
                is_dir,
            };
            stage_dir.restore_or_preserve(restore, primary_err, hooks)
        }
        Ok(None) => {
            stage_dir.sync_and_cleanup_best_effort(source, hooks);
            primary_err
        }
        Err(_) => stage_dir.preserve_with_error(source, primary_err, hooks),
    }
}

/// Quarantines `source` inside a cross-UID isolated `0700` directory on the target parent
/// filesystem and verifies its `(dev, ino)` against the live `staged` handle BEFORE touching
/// `target`, then atomically renames from that staging directory onto `target` and syncs the
/// staging directory. The caller (`replace_with_ops`) subsequently syncs `parent_dir`.
///
/// POSIX security boundary: cross-UID isolation (mode/owner/sticky/ACL checks) + live-handle
/// `(dev, ino)` pinning + unique staging names; same-UID processes share discretionary privilege.
pub(super) fn replace_staged(
    parent_dir: &fs::File,
    staged: &UnixStaged,
    source: &Path,
    target: &Path,
) -> io::Result<()> {
    replace_staged_with_hooks(
        parent_dir,
        staged,
        source,
        target,
        &mut ReplaceHooks::default(),
    )
}

pub(super) fn replace_staged_with_hooks(
    parent_dir: &fs::File,
    staged: &UnixStaged,
    source: &Path,
    target: &Path,
    hooks: &mut ReplaceHooks<'_>,
) -> io::Result<()> {
    let src_name = source.file_name().ok_or(io::ErrorKind::InvalidInput)?;
    let dst_name = target.file_name().ok_or(io::ErrorKind::InvalidInput)?;
    let parent_dev = i128::from(fstat(parent_dir)?.st_dev);
    if staged.dev != parent_dev {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "staged source must reside on target parent filesystem",
        ));
    }
    verify_entry_identity(parent_dir, src_name, staged)?;

    let stage_dir = ExclusiveStageDir::create(parent_dir, parent_dev, source, hooks)?;
    if let Some(hook) = hooks.before_quarantine_move.as_deref_mut() {
        hook()?;
    }
    match renameat(parent_dir, src_name, stage_dir.fd()?, STAGED_ENTRY) {
        Ok(()) => {}
        Err(Errno::NOENT) => return Err(substituted_error()),
        Err(err) => return Err(err.into()),
    }
    if let Some(hook) = hooks.after_quarantine_move.as_deref_mut() {
        let stage_path = stage_dir.path_under(source);
        if let Err(err) = hook(&stage_path) {
            let restore = RestoreTarget {
                source,
                src_name,
                is_dir: false,
            };
            return Err(stage_dir.restore_or_preserve(restore, err, hooks));
        }
    }
    let quarantined = match statat(stage_dir.fd()?, STAGED_ENTRY, AtFlags::SYMLINK_NOFOLLOW) {
        Ok(stat) => stat,
        Err(err) => {
            let restore = RestoreTarget {
                source,
                src_name,
                is_dir: false,
            };
            return Err(stage_dir.restore_or_preserve(restore, err.into(), hooks));
        }
    };
    if stat_identity(&quarantined) != (staged.dev, staged.ino) {
        let restore = RestoreTarget {
            source,
            src_name,
            is_dir: FileType::from_raw_mode(quarantined.st_mode) == FileType::Directory,
        };
        return Err(stage_dir.restore_or_preserve(restore, substituted_error(), hooks));
    }
    if let Err(err) = renameat(stage_dir.fd()?, STAGED_ENTRY, parent_dir, dst_name) {
        let restore = RestoreTarget {
            source,
            src_name,
            is_dir: false,
        };
        return Err(stage_dir.restore_or_preserve(restore, err.into(), hooks));
    }
    if let Some(hook) = hooks.before_post_rename_verify.as_deref_mut() {
        let stage_path = stage_dir.path_under(source);
        if let Err(err) = hook(&stage_path) {
            return Err(handle_post_rename_error(
                stage_dir, source, src_name, err, hooks,
            ));
        }
    }
    if let Err(err) = verify_entry_identity(parent_dir, dst_name, staged) {
        return Err(handle_post_rename_error(
            stage_dir, source, src_name, err, hooks,
        ));
    }
    if let Err(err) = unlink_same_inode_leftover(stage_dir.fd()?, staged) {
        return Err(stage_dir.preserve_with_error(source, err, hooks));
    }
    if let Some(hook) = hooks.after_target_replace.as_deref_mut() {
        let stage_path = stage_dir.path_under(source);
        hook(&stage_path)?;
    }
    stage_dir.sync_and_remove_after_replace(source, hooks)
}
