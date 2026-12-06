//! Strict replacement and persistence barriers for synced sibling files.
use std::{fs, io, path::Path};

/// Creates a new sibling staging file configured for handle-bound durable replacement.
///
/// On Windows, opens with `FILE_WRITE_DATA | FILE_READ_ATTRIBUTES | DELETE | SYNCHRONIZE` and
/// `FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_WRITE_THROUGH` so callers retain one live handle
/// from creation through `native_replace_*_file` with zero close/reopen substitution window.
/// On Linux, creates with `O_CREAT | O_EXCL | O_NOFOLLOW | O_CLOEXEC`.
pub fn create_staged_sibling(path: &Path) -> io::Result<fs::File> {
    #[cfg(windows)]
    {
        windows::create_staged_sibling(path)
    }
    #[cfg(target_os = "linux")]
    {
        unix_fs::create_staged_sibling(path)
    }
    #[cfg(all(not(windows), not(target_os = "linux")))]
    {
        fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(path)
    }
}

/// Replaces a target with a synced, create-new sibling on a local filesystem.
/// Caller stages a unique sibling in an exclusively controlled directory and excludes
/// symlinks/reparse redirection; prefer `native_replace_durable_file` when retaining the
/// creation handle. Errors include flush failures and detected concurrent substitution.
pub fn native_replace_durable(source: &Path, target: &Path) -> io::Result<()> {
    let mut fs = SystemDurableFs { preopened: None };
    replace_with_ops(&mut fs, source, target, false)
}

/// Replaces a target using the caller's already-open `staged` handle (created via
/// `create_staged_sibling`) without closing or reopening by path.
pub fn native_replace_durable_file(
    staged: fs::File,
    source: &Path,
    target: &Path,
) -> io::Result<()> {
    let mut fs = SystemDurableFs {
        preopened: Some(staged),
    };
    replace_with_ops(&mut fs, source, target, false)
}

/// Replaces a target with a synced, create-new sibling for non-elevated user-space callers.
/// Always flushes the staged file handle before handle-bound atomic replacement; on Windows,
/// tolerates `PermissionDenied` on raw-volume barrier open only when write-through NTFS
/// `FileRenameInfoEx` succeeds and commits the renamed file handle via `FlushFileBuffers`.
pub fn native_replace_user_durable(source: &Path, target: &Path) -> io::Result<()> {
    #[cfg(not(windows))]
    {
        native_replace_durable(source, target)
    }
    #[cfg(windows)]
    {
        let mut fs = SystemDurableFs { preopened: None };
        replace_with_ops(&mut fs, source, target, true)
    }
}

/// Replaces a target for non-elevated callers using the already-open `staged` handle (created via
/// `create_staged_sibling`) so no close/reopen window exists between write and atomic replacement.
pub fn native_replace_user_durable_file(
    staged: fs::File,
    source: &Path,
    target: &Path,
) -> io::Result<()> {
    #[cfg(not(windows))]
    {
        native_replace_durable_file(staged, source, target)
    }
    #[cfg(windows)]
    {
        let mut fs = SystemDurableFs {
            preopened: Some(staged),
        };
        replace_with_ops(&mut fs, source, target, true)
    }
}

/// Low-level filesystem primitives backing crash-consistent atomic replacement.
trait DurableFsOps {
    type Barrier;
    type Staged;

    /// Opens the Unix parent directory or Windows containing volume barrier handle.
    fn open_barrier(&mut self, parent: &Path) -> io::Result<Self::Barrier>;

    /// Opens or adopts the staged source file without following symlinks or reparse points.
    fn open_staged(
        &mut self,
        barrier: Option<&Self::Barrier>,
        source: &Path,
    ) -> io::Result<Self::Staged>;

    /// Flushes staged file data and metadata to non-volatile storage before replacement.
    fn flush_staged(&mut self, staged: &mut Self::Staged) -> io::Result<()>;

    /// Atomically replaces `target` with `staged`, preserving or verifying the staged identity.
    fn replace_staged(
        &mut self,
        barrier: Option<&Self::Barrier>,
        staged: &mut Self::Staged,
        source: &Path,
        target: &Path,
    ) -> io::Result<()>;

    /// Commits post-rename metadata on the still-open renamed handle when volume barrier was denied.
    fn flush_after_rename(&mut self, staged: &mut Self::Staged) -> io::Result<()>;

    /// Flushes the acquired barrier handle after replacement.
    fn flush_barrier(&mut self, barrier: Self::Barrier) -> io::Result<()>;
}

/// Runs the strict replacement state machine: validate -> barrier -> open/adopt staged ->
/// flush staged -> atomic replace -> post-replace persistence barrier.
fn replace_with_ops<O: DurableFsOps>(
    ops: &mut O,
    source: &Path,
    target: &Path,
    allow_barrier_permission_denied: bool,
) -> io::Result<()> {
    let parent = target.parent().ok_or(io::ErrorKind::InvalidInput)?;
    if source.parent() != Some(parent) || source == target {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let barrier = match ops.open_barrier(parent) {
        Ok(handle) => Some(handle),
        Err(error)
            if allow_barrier_permission_denied
                && error.kind() == io::ErrorKind::PermissionDenied =>
        {
            None
        }
        Err(error) => return Err(error),
    };
    let mut staged = ops.open_staged(barrier.as_ref(), source)?;
    ops.flush_staged(&mut staged)?;
    ops.replace_staged(barrier.as_ref(), &mut staged, source, target)?;
    match barrier {
        Some(handle) => {
            drop(staged);
            ops.flush_barrier(handle)
        }
        None => ops.flush_after_rename(&mut staged),
    }
}

struct SystemDurableFs {
    preopened: Option<fs::File>,
}

#[cfg(target_os = "linux")]
mod unix_fs {
    use super::*;
    use rustix::fs::{AtFlags, FileType, Mode, OFlags, fstat, open, openat, renameat, statat};
    use rustix::io::Errno;

    pub(super) struct UnixStaged {
        file: fs::File,
        dev: u64,
        ino: u64,
    }

    pub(super) fn create_staged_sibling(path: &Path) -> io::Result<fs::File> {
        let flags =
            OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC;
        let mode = Mode::RUSR | Mode::WUSR | Mode::RGRP | Mode::WGRP | Mode::ROTH | Mode::WOTH;
        Ok(open(path, flags, mode)?.into())
    }

    pub(super) fn open_barrier(parent: &Path) -> io::Result<fs::File> {
        let fd = open(
            parent.join("."),
            OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC,
            Mode::empty(),
        )?;
        Ok(fd.into())
    }

    pub(super) fn adopt_staged(file: fs::File) -> io::Result<UnixStaged> {
        let stat = fstat(&file)?;
        if FileType::from_raw_mode(stat.st_mode) != FileType::RegularFile {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "staged source must be a regular file",
            ));
        }
        Ok(UnixStaged {
            file,
            dev: stat.st_dev,
            ino: stat.st_ino,
        })
    }

    pub(super) fn open_staged(parent_dir: &fs::File, source: &Path) -> io::Result<UnixStaged> {
        let name = source.file_name().ok_or(io::ErrorKind::InvalidInput)?;
        // O_NONBLOCK guarantees a substituted FIFO never hangs openat before fstat rejects it.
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

    /// Renames `source` to `target` inside the pinned `parent_dir` while holding `staged.file`
    /// open so its `(dev, ino)` cannot be reused, then verifies `target` landed on that exact
    /// flushed inode. POSIX `renameat(2)` resolves names in `parent_dir`, so preventing another
    /// writer from racing before `renameat` requires exclusive control over the directory; this
    /// post-check guarantees substitution never returns `Ok(())`.
    pub(super) fn replace_staged(
        parent_dir: &fs::File,
        staged: &UnixStaged,
        source: &Path,
        target: &Path,
    ) -> io::Result<()> {
        let src_name = source.file_name().ok_or(io::ErrorKind::InvalidInput)?;
        let dst_name = target.file_name().ok_or(io::ErrorKind::InvalidInput)?;
        renameat(parent_dir, src_name, parent_dir, dst_name)?;
        let landed = statat(parent_dir, dst_name, AtFlags::SYMLINK_NOFOLLOW)?;
        if (landed.st_dev, landed.st_ino) != (staged.dev, staged.ino) {
            return Err(io::Error::other(
                "staged source was substituted concurrently during durable replace",
            ));
        }
        Ok(())
    }
}

#[cfg(target_os = "linux")]
impl DurableFsOps for SystemDurableFs {
    type Barrier = fs::File;
    type Staged = unix_fs::UnixStaged;

    fn open_barrier(&mut self, parent: &Path) -> io::Result<Self::Barrier> {
        unix_fs::open_barrier(parent)
    }

    fn open_staged(
        &mut self,
        barrier: Option<&Self::Barrier>,
        source: &Path,
    ) -> io::Result<Self::Staged> {
        if let Some(file) = self.preopened.take() {
            return unix_fs::adopt_staged(file);
        }
        let parent_dir = barrier.ok_or(io::ErrorKind::InvalidInput)?;
        unix_fs::open_staged(parent_dir, source)
    }

    fn flush_staged(&mut self, staged: &mut Self::Staged) -> io::Result<()> {
        unix_fs::flush_staged(staged)
    }

    fn replace_staged(
        &mut self,
        barrier: Option<&Self::Barrier>,
        staged: &mut Self::Staged,
        source: &Path,
        target: &Path,
    ) -> io::Result<()> {
        let parent_dir = barrier.ok_or(io::ErrorKind::InvalidInput)?;
        unix_fs::replace_staged(parent_dir, staged, source, target)
    }

    fn flush_after_rename(&mut self, _staged: &mut Self::Staged) -> io::Result<()> {
        Ok(())
    }

    fn flush_barrier(&mut self, barrier: Self::Barrier) -> io::Result<()> {
        barrier.sync_all()
    }
}

#[cfg(all(unix, not(target_os = "linux")))]
mod other_unix_fs {
    use super::*;
    use std::os::unix::fs::MetadataExt;

    pub(super) struct UnixStaged {
        pub(super) file: fs::File,
        dev: u64,
        ino: u64,
    }

    pub(super) fn adopt(file: fs::File) -> io::Result<UnixStaged> {
        let meta = file.metadata()?;
        if !meta.is_file() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "staged source must be a regular file",
            ));
        }
        Ok(UnixStaged {
            file,
            dev: meta.dev(),
            ino: meta.ino(),
        })
    }

    pub(super) fn open_staged(source: &Path) -> io::Result<UnixStaged> {
        let meta = fs::symlink_metadata(source)?;
        if meta.file_type().is_symlink() || !meta.is_file() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "staged source must be a regular non-symlink file",
            ));
        }
        let file = match fs::File::open(source) {
            Ok(file) => file,
            Err(err) if err.kind() == io::ErrorKind::PermissionDenied => {
                fs::OpenOptions::new().write(true).open(source)?
            }
            Err(err) => return Err(err),
        };
        adopt(file)
    }

    pub(super) fn verify_landed(staged: &UnixStaged, target: &Path) -> io::Result<()> {
        let landed = fs::symlink_metadata(target)?;
        if (landed.dev(), landed.ino()) != (staged.dev, staged.ino) {
            return Err(io::Error::other(
                "staged source was substituted concurrently during durable replace",
            ));
        }
        Ok(())
    }
}

#[cfg(all(unix, not(target_os = "linux")))]
impl DurableFsOps for SystemDurableFs {
    type Barrier = fs::File;
    type Staged = other_unix_fs::UnixStaged;

    fn open_barrier(&mut self, parent: &Path) -> io::Result<Self::Barrier> {
        fs::File::open(parent.join("."))
    }

    fn open_staged(
        &mut self,
        _barrier: Option<&Self::Barrier>,
        source: &Path,
    ) -> io::Result<Self::Staged> {
        if let Some(file) = self.preopened.take() {
            return other_unix_fs::adopt(file);
        }
        other_unix_fs::open_staged(source)
    }

    fn flush_staged(&mut self, staged: &mut Self::Staged) -> io::Result<()> {
        staged.file.sync_all()
    }

    fn replace_staged(
        &mut self,
        _barrier: Option<&Self::Barrier>,
        staged: &mut Self::Staged,
        source: &Path,
        target: &Path,
    ) -> io::Result<()> {
        fs::rename(source, target)?;
        other_unix_fs::verify_landed(staged, target)
    }

    fn flush_after_rename(&mut self, _staged: &mut Self::Staged) -> io::Result<()> {
        Ok(())
    }

    fn flush_barrier(&mut self, barrier: Self::Barrier) -> io::Result<()> {
        barrier.sync_all()
    }
}

#[cfg(windows)]
impl DurableFsOps for SystemDurableFs {
    type Barrier = fs::File;
    type Staged = windows::StagedFile;

    fn open_barrier(&mut self, parent: &Path) -> io::Result<Self::Barrier> {
        windows::open_barrier(parent)
    }

    fn open_staged(
        &mut self,
        _barrier: Option<&Self::Barrier>,
        source: &Path,
    ) -> io::Result<Self::Staged> {
        if let Some(file) = self.preopened.take() {
            return windows::adopt_staged(file);
        }
        windows::open_staged(source)
    }

    fn flush_staged(&mut self, staged: &mut Self::Staged) -> io::Result<()> {
        staged.flush()
    }

    fn replace_staged(
        &mut self,
        barrier: Option<&Self::Barrier>,
        staged: &mut Self::Staged,
        _source: &Path,
        target: &Path,
    ) -> io::Result<()> {
        windows::replace_staged(staged, target, barrier.is_some())
    }

    fn flush_after_rename(&mut self, staged: &mut Self::Staged) -> io::Result<()> {
        staged.flush()
    }

    fn flush_barrier(&mut self, barrier: Self::Barrier) -> io::Result<()> {
        // On Windows File::sync_all calls FlushFileBuffers on the volume handle.
        barrier.sync_all()
    }
}

#[cfg(windows)]
#[path = "durable_replace_windows.rs"]
mod windows;

#[cfg(test)]
#[path = "durable_replace_tests.rs"]
mod tests;
