//! Unix handle-verified durable replacement through an exclusively controlled `0700` staging dir.
use std::ffi::OsStr;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};
use std::{fs, io, path::Path};

use rustix::fs::{
    AtFlags, FileType, Mode, OFlags, Stat, fstat, mkdirat, open, openat, renameat, statat, unlinkat,
};
#[cfg(any(target_os = "linux", target_os = "macos"))]
use rustix::fs::{RenameFlags, renameat_with};
use rustix::io::Errno;
use rustix::process::{Uid, geteuid};

const STAGED_ENTRY: &str = "staged";
const MAX_STAGE_DIR_ATTEMPTS: usize = 16;

static STAGE_DIR_SEQ: AtomicU64 = AtomicU64::new(0);

/// Open regular-file handle and pinned `(dev, ino)` identity for a staged sibling on Unix.
pub(super) struct UnixStaged {
    file: fs::File,
    dev: i128,
    ino: i128,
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

/// Verifies `stage_fd` is a same-filesystem directory owned by `euid` with `0700` access
/// (owner `rwx`, zero group/other bits so POSIX ACL masks also grant no non-owner access).
pub(super) fn verify_exclusive_stage_dir(stage_fd: &fs::File, parent_dev: i128) -> io::Result<()> {
    let stat = fstat(stage_fd)?;
    let mode = Mode::from_raw_mode(stat.st_mode);
    let exclusive = FileType::from_raw_mode(stat.st_mode) == FileType::Directory
        && i128::from(stat.st_dev) == parent_dev
        && Uid::from_raw(stat.st_uid) == geteuid()
        && mode.contains(Mode::RWXU)
        && !mode.intersects(Mode::RWXG | Mode::RWXO);
    if !exclusive {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "failed to establish exclusively controlled 0700 staging directory",
        ));
    }
    Ok(())
}

struct ExclusiveStageDir<'a> {
    parent_dir: &'a fs::File,
    name: String,
    fd: Option<fs::File>,
    active: bool,
}

impl<'a> ExclusiveStageDir<'a> {
    fn create(parent_dir: &'a fs::File, parent_dev: i128) -> io::Result<Self> {
        let name = create_unique_dir(parent_dir)?;
        let mut guard = Self {
            parent_dir,
            name,
            fd: None,
            active: true,
        };
        let fd: fs::File = openat(
            parent_dir,
            &guard.name,
            OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
            Mode::empty(),
        )?
        .into();
        verify_exclusive_stage_dir(&fd, parent_dev)?;
        guard.fd = Some(fd);
        Ok(guard)
    }

    fn fd(&self) -> io::Result<&fs::File> {
        self.fd
            .as_ref()
            .ok_or_else(|| io::Error::other("staging directory already closed"))
    }

    fn sync_and_remove(mut self) -> io::Result<()> {
        if let Some(fd) = self.fd.take() {
            fd.sync_all()?;
        }
        self.active = false;
        unlinkat(self.parent_dir, &self.name, AtFlags::REMOVEDIR)?;
        Ok(())
    }
}

impl Drop for ExclusiveStageDir<'_> {
    fn drop(&mut self) {
        self.fd.take();
        if self.active {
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

fn restore_entry_noreplace(
    stage_fd: &fs::File,
    parent_dir: &fs::File,
    src_name: &OsStr,
    is_dir: bool,
) {
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    if renameat_with(
        stage_fd,
        STAGED_ENTRY,
        parent_dir,
        src_name,
        RenameFlags::NOREPLACE,
    )
    .is_ok()
    {
        return;
    }
    if !is_dir {
        let _ = rustix::fs::linkat(
            stage_fd,
            STAGED_ENTRY,
            parent_dir,
            src_name,
            AtFlags::empty(),
        );
        let _ = unlinkat(stage_fd, STAGED_ENTRY, AtFlags::empty());
    } else {
        let _ = unlinkat(stage_fd, STAGED_ENTRY, AtFlags::REMOVEDIR);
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
    replace_staged_with_hook(parent_dir, staged, source, target, &mut || Ok(()))
}

pub(super) fn replace_staged_with_hook(
    parent_dir: &fs::File,
    staged: &UnixStaged,
    source: &Path,
    target: &Path,
    before_quarantine_move: &mut dyn FnMut() -> io::Result<()>,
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
    before_quarantine_move()?;
    move_and_verify_quarantined(parent_dir, stage_dir.fd()?, src_name, staged)?;
    if let Err(err) = renameat(stage_dir.fd()?, STAGED_ENTRY, parent_dir, dst_name) {
        restore_entry_noreplace(stage_dir.fd()?, parent_dir, src_name, false);
        return Err(err.into());
    }
    verify_entry_identity(parent_dir, dst_name, staged)?;
    stage_dir.sync_and_remove()
}

fn move_and_verify_quarantined(
    parent_dir: &fs::File,
    stage_fd: &fs::File,
    src_name: &OsStr,
    staged: &UnixStaged,
) -> io::Result<()> {
    match renameat(parent_dir, src_name, stage_fd, STAGED_ENTRY) {
        Ok(()) => {}
        Err(Errno::NOENT) => return Err(substituted_error()),
        Err(err) => return Err(err.into()),
    }
    let quarantined = statat(stage_fd, STAGED_ENTRY, AtFlags::SYMLINK_NOFOLLOW)?;
    if stat_identity(&quarantined) != (staged.dev, staged.ino) {
        let is_dir = FileType::from_raw_mode(quarantined.st_mode) == FileType::Directory;
        restore_entry_noreplace(stage_fd, parent_dir, src_name, is_dir);
        return Err(substituted_error());
    }
    Ok(())
}
