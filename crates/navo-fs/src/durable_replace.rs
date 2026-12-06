//! Strict replacement and persistence barriers for synced sibling files.
use std::{fs, io, path::Path};

/// Creates a new sibling staging file configured for handle-bound durable replacement.
///
/// On Windows, opens with `FILE_WRITE_DATA | FILE_READ_ATTRIBUTES | DELETE | SYNCHRONIZE` and
/// `FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_WRITE_THROUGH` so callers retain one live handle
/// from creation through `native_replace_*_file` with zero close/reopen substitution window.
/// On Unix, creates with `O_CREAT | O_EXCL | O_NOFOLLOW | O_CLOEXEC`.
pub fn create_staged_sibling(path: &Path) -> io::Result<fs::File> {
    #[cfg(windows)]
    {
        windows::create_staged_sibling(path)
    }
    #[cfg(unix)]
    {
        unix::create_staged_sibling(path)
    }
    #[cfg(all(not(windows), not(unix)))]
    {
        fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(path)
    }
}

/// Safely removes a caller-staged sibling file ONLY when the platform can verify `path` still
/// refers to the exact regular file pinned by the still-open `staged` handle without risking a
/// substituted occupant or a concurrently renamed live destination.
///
/// - On Unix, enforces cross-UID parent isolation (owner-only `0700` or sticky parent owned by
///   `euid`, ACL-verified) plus live-handle `fstat` `(dev, ino)` pinning; retaining `staged`
///   across cleanup prevents OS `(dev, ino)` recycling. Under POSIX, same-UID processes share
///   discretionary privilege and no `unlinkat_by_inode` syscall exists; this checks cross-UID
///   isolation plus live-handle inode pinning rather than excluding same-UID writers.
/// - On Windows and other non-Unix platforms, conservatively retains the staged sibling as a
///   no-op without issuing path-based `remove_file` or `FileDispositionInfo`. Because Windows
///   staged handles created by [`create_staged_sibling`] permit `FILE_SHARE_DELETE`, userspace
///   cannot atomically exclude concurrent renames between identity verification and
///   `FileDispositionInfo` across process termination, and post-disposition queries or rollback on
///   the same handle are unsupported; retaining avoids ever deleting a substituted occupant or a
///   concurrently renamed live destination. Successful replaces still move the staged file
///   atomically onto the destination with zero leftover files.
pub fn remove_staged_sibling_if_same(path: &Path, staged: &fs::File) {
    #[cfg(unix)]
    {
        unix::remove_staged_sibling_if_same(path, staged);
    }
    #[cfg(not(unix))]
    {
        let _ = (path, staged);
    }
}

/// Replaces a target with a synced, create-new sibling on a local filesystem.
/// Caller stages a unique sibling and excludes symlinks/reparse redirection; prefer
/// `native_replace_durable_file` when retaining the creation handle. Errors include flush
/// failures and detected concurrent substitution before target mutation.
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
/// Always flushes the staged file handle before atomic replacement; on Windows, tolerates
/// `PermissionDenied` on raw-volume barrier open only when write-through NTFS `FileRenameInfoEx`
/// succeeds and commits the renamed file handle via `FlushFileBuffers`.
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

#[cfg(unix)]
impl DurableFsOps for SystemDurableFs {
    type Barrier = fs::File;
    type Staged = unix::UnixStaged;

    fn open_barrier(&mut self, parent: &Path) -> io::Result<Self::Barrier> {
        unix::open_barrier(parent)
    }

    fn open_staged(
        &mut self,
        barrier: Option<&Self::Barrier>,
        source: &Path,
    ) -> io::Result<Self::Staged> {
        if let Some(file) = self.preopened.take() {
            return unix::adopt_staged(file);
        }
        let parent_dir = barrier.ok_or(io::ErrorKind::InvalidInput)?;
        unix::open_staged(parent_dir, source)
    }

    fn flush_staged(&mut self, staged: &mut Self::Staged) -> io::Result<()> {
        unix::flush_staged(staged)
    }

    fn replace_staged(
        &mut self,
        barrier: Option<&Self::Barrier>,
        staged: &mut Self::Staged,
        source: &Path,
        target: &Path,
    ) -> io::Result<()> {
        let parent_dir = barrier.ok_or(io::ErrorKind::InvalidInput)?;
        unix::replace_staged(parent_dir, staged, source, target)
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

#[cfg(all(unix, test))]
pub(crate) fn native_replace_user_durable_file_with_hooks(
    staged: fs::File,
    source: &Path,
    target: &Path,
    hooks: &mut unix::ReplaceHooks<'_>,
) -> io::Result<()> {
    let parent = target.parent().ok_or(io::ErrorKind::InvalidInput)?;
    if source.parent() != Some(parent) || source == target {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let parent_dir = unix::open_barrier(parent)?;
    let staged = unix::adopt_staged(staged)?;
    unix::flush_staged(&staged)?;
    unix::replace_staged_with_hooks(&parent_dir, &staged, source, target, hooks)?;
    parent_dir.sync_all()
}

#[cfg(unix)]
#[path = "durable_replace_unix.rs"]
pub(crate) mod unix;

#[cfg(windows)]
#[path = "durable_replace_windows.rs"]
mod windows;

#[cfg(test)]
#[path = "durable_replace_tests.rs"]
mod tests;
