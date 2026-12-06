//! Unix handle-verified durable replacement through an exclusively controlled `0700` staging dir.
use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};
use std::{fs, io};

use rustix::fs::{
    AtFlags, FileType, Mode, OFlags, Stat, fstat, mkdirat, open, openat, renameat, statat, unlinkat,
};
#[cfg(any(target_os = "linux", target_os = "macos"))]
use rustix::fs::{RenameFlags, renameat_with};
use rustix::io::Errno;

#[path = "durable_replace_unix_acl.rs"]
mod acl;

#[cfg(test)]
pub(super) use acl::verify_exclusive_stage_dir;
use acl::verify_exclusive_stage_dir_stat;

pub(super) const STAGED_ENTRY: &str = "staged";
const MAX_STAGE_DIR_ATTEMPTS: usize = 16;

static STAGE_DIR_SEQ: AtomicU64 = AtomicU64::new(0);

/// Open regular-file handle and pinned `(dev, ino)` identity for a staged sibling on Unix.
pub(super) struct UnixStaged {
    file: fs::File,
    dev: i128,
    ino: i128,
}

type MoveHook<'a> = &'a mut dyn FnMut() -> io::Result<()>;
type StagePathHook<'a> = &'a mut dyn FnMut(&Path) -> io::Result<()>;

/// Optional deterministic hooks injected by tests around quarantine and post-replace boundaries.
#[derive(Default)]
pub(super) struct ReplaceHooks<'a> {
    pub(super) before_quarantine_move: Option<MoveHook<'a>>,
    pub(super) after_quarantine_move: Option<StagePathHook<'a>>,
    pub(super) after_target_replace: Option<StagePathHook<'a>>,
}

fn stat_identity(stat: &Stat) -> (i128, i128) {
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

struct ExclusiveStageDir<'a> {
    parent_dir: &'a fs::File,
    name: String,
    fd: Option<fs::File>,
    dev: i128,
    ino: i128,
    active: bool,
}

impl<'a> ExclusiveStageDir<'a> {
    fn create(parent_dir: &'a fs::File, parent_dev: i128) -> io::Result<Self> {
        let name = create_unique_dir(parent_dir)?;
        let fd: fs::File = openat(
            parent_dir,
            &name,
            OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
            Mode::empty(),
        )?
        .into();
        let stat = fstat(&fd)?;
        let (dev, ino) = stat_identity(&stat);
        let guard = Self {
            parent_dir,
            name,
            fd: Some(fd),
            dev,
            ino,
            active: true,
        };
        verify_exclusive_stage_dir_stat(&stat, guard.fd()?, parent_dev)?;
        Ok(guard)
    }

    fn fd(&self) -> io::Result<&fs::File> {
        self.fd
            .as_ref()
            .ok_or_else(|| io::Error::other("staging directory already closed"))
    }

    fn path_under(&self, sibling: &Path) -> PathBuf {
        sibling.parent().map_or_else(
            || PathBuf::from(&self.name),
            |parent| parent.join(&self.name),
        )
    }

    fn is_same_parent_entry(&self) -> io::Result<bool> {
        match statat(self.parent_dir, &self.name, AtFlags::SYMLINK_NOFOLLOW) {
            Ok(stat) => Ok(stat_identity(&stat) == (self.dev, self.ino)),
            Err(Errno::NOENT) => Ok(false),
            Err(err) => Err(err.into()),
        }
    }

    /// Disarms `Drop` cleanup and syncs the staging and parent directories so a quarantined
    /// entry that could not be restored remains durably recoverable.
    fn preserve(mut self) -> String {
        self.active = false;
        if let Some(fd) = self.fd.take() {
            let _ = fd.sync_all();
        }
        let _ = self.parent_dir.sync_all();
        std::mem::take(&mut self.name)
    }

    fn sync_and_cleanup_best_effort(mut self) {
        if let Some(fd) = self.fd.take() {
            let _ = fd.sync_all();
        }
        self.active = false;
        if self.is_same_parent_entry().unwrap_or(false) {
            let _ = unlinkat(self.parent_dir, &self.name, AtFlags::REMOVEDIR);
        }
    }

    fn sync_and_remove_after_replace(mut self) -> io::Result<()> {
        if let Some(fd) = self.fd.take() {
            fd.sync_all()?;
        }
        self.active = false;
        if !self.is_same_parent_entry()? {
            // Another writer moved or replaced the staging directory name after `target`
            // already landed; never unlink a foreign directory or report a false failure.
            return Ok(());
        }
        match unlinkat(self.parent_dir, &self.name, AtFlags::REMOVEDIR) {
            Ok(()) | Err(Errno::NOENT) => Ok(()),
            Err(Errno::NOTEMPTY | Errno::EXIST | Errno::NOTDIR)
                if !self.is_same_parent_entry().unwrap_or(true) =>
            {
                Ok(())
            }
            Err(err) => Err(err.into()),
        }
    }

    fn restore_or_preserve(
        self,
        source: &Path,
        src_name: &OsStr,
        is_dir: bool,
        primary_err: io::Error,
    ) -> io::Error {
        let restore_res = self
            .fd()
            .and_then(|fd| restore_entry_noreplace(fd, self.parent_dir, src_name, is_dir));
        match restore_res {
            Ok(()) => {
                self.sync_and_cleanup_best_effort();
                primary_err
            }
            Err(restore_err) => {
                let stage_name = self.preserve();
                let preserved = source.parent().map_or_else(
                    || PathBuf::from(&stage_name).join(STAGED_ENTRY),
                    |parent| parent.join(&stage_name).join(STAGED_ENTRY),
                );
                io::Error::new(
                    primary_err.kind(),
                    format!(
                        "{primary_err}; could not restore quarantined entry ({restore_err}); preserved at {}",
                        preserved.display()
                    ),
                )
            }
        }
    }
}

impl Drop for ExclusiveStageDir<'_> {
    fn drop(&mut self) {
        self.fd.take();
        if self.active && self.is_same_parent_entry().unwrap_or(false) {
            let _ = unlinkat(self.parent_dir, &self.name, AtFlags::REMOVEDIR);
        }
    }
}

fn create_unique_dir(parent_dir: &fs::File) -> io::Result<String> {
    let pid = std::process::id();
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.subsec_nanos());
    for _ in 0..MAX_STAGE_DIR_ATTEMPTS {
        let seq = STAGE_DIR_SEQ.fetch_add(1, Ordering::Relaxed);
        let name = format!(".navo-stage-{pid}-{seq}-{nonce:08x}");
        match mkdirat(parent_dir, &name, Mode::RWXU) {
            Ok(()) => return Ok(name),
            Err(Errno::EXIST) => continue,
            Err(err) => return Err(err.into()),
        }
    }
    Err(io::Error::new(
        io::ErrorKind::AlreadyExists,
        "could not allocate unique 0700 staging directory",
    ))
}

/// Restores a non-directory quarantined entry via `linkat`, unlinking `STAGED_ENTRY` ONLY after
/// `linkat` succeeds so a collision or link failure never deletes the quarantined entry.
pub(super) fn restore_entry_via_linkat(
    stage_fd: &fs::File,
    parent_dir: &fs::File,
    src_name: &OsStr,
) -> io::Result<()> {
    rustix::fs::linkat(
        stage_fd,
        STAGED_ENTRY,
        parent_dir,
        src_name,
        AtFlags::empty(),
    )?;
    unlinkat(stage_fd, STAGED_ENTRY, AtFlags::empty())?;
    Ok(())
}

fn restore_entry_noreplace(
    stage_fd: &fs::File,
    parent_dir: &fs::File,
    src_name: &OsStr,
    is_dir: bool,
) -> io::Result<()> {
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    match renameat_with(
        stage_fd,
        STAGED_ENTRY,
        parent_dir,
        src_name,
        RenameFlags::NOREPLACE,
    ) {
        Ok(()) => return Ok(()),
        Err(Errno::INVAL | Errno::NOSYS | Errno::OPNOTSUPP) => {}
        Err(err) => return Err(err.into()),
    }
    if is_dir {
        return Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "cannot restore quarantined directory without RENAME_NOREPLACE",
        ));
    }
    restore_entry_via_linkat(stage_fd, parent_dir, src_name)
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

/// Quarantines `source` inside an exclusively controlled `0700` directory on the target parent
/// filesystem and verifies its `(dev, ino)` against `staged` BEFORE touching `target`, then
/// atomically renames from that protected directory onto `target` and syncs the staging directory.
/// The caller (`replace_with_ops`) subsequently syncs `parent_dir`.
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

    let stage_dir = ExclusiveStageDir::create(parent_dir, parent_dev)?;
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
            return Err(stage_dir.restore_or_preserve(source, src_name, false, err));
        }
    }
    let quarantined = match statat(stage_dir.fd()?, STAGED_ENTRY, AtFlags::SYMLINK_NOFOLLOW) {
        Ok(stat) => stat,
        Err(err) => {
            return Err(stage_dir.restore_or_preserve(source, src_name, false, err.into()));
        }
    };
    if stat_identity(&quarantined) != (staged.dev, staged.ino) {
        let is_dir = FileType::from_raw_mode(quarantined.st_mode) == FileType::Directory;
        return Err(stage_dir.restore_or_preserve(source, src_name, is_dir, substituted_error()));
    }
    if let Err(err) = renameat(stage_dir.fd()?, STAGED_ENTRY, parent_dir, dst_name) {
        return Err(stage_dir.restore_or_preserve(source, src_name, false, err.into()));
    }
    verify_entry_identity(parent_dir, dst_name, staged)?;
    unlink_same_inode_leftover(stage_dir.fd()?, staged)?;
    if let Some(hook) = hooks.after_target_replace.as_deref_mut() {
        let stage_path = stage_dir.path_under(source);
        hook(&stage_path)?;
    }
    stage_dir.sync_and_remove_after_replace()
}
