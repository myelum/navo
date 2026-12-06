//! Cross-UID isolated `0700` Unix staging-directory lifecycle, restoration, and preservation.
use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};
use std::{fs, io};

use rustix::fs::{AtFlags, Mode, OFlags, fstat, mkdirat, openat, statat, unlinkat};
#[cfg(any(target_os = "linux", target_os = "macos"))]
use rustix::fs::{RenameFlags, renameat_with};
use rustix::io::Errno;

use super::acl::{parent_prevents_foreign_swap, verify_exclusive_stage_dir_stat};
use super::{ReplaceHooks, STAGED_ENTRY, stat_identity};

const MAX_STAGE_DIR_ATTEMPTS: usize = 16;

static STAGE_DIR_SEQ: AtomicU64 = AtomicU64::new(0);

/// Target metadata for restoring or preserving a quarantined entry on failure.
pub(super) struct RestoreTarget<'a> {
    pub(super) source: &'a Path,
    pub(super) src_name: &'a OsStr,
    pub(super) is_dir: bool,
}

enum PreservationLocation {
    AnchoredRelative {
        rel_path: PathBuf,
        original_parent: PathBuf,
    },
    MovedOrReplaced(String),
    EntryMissing(String),
    Unverifiable(io::Error),
}

struct PreservationReport {
    location: PreservationLocation,
    stage_sync_err: Option<io::Error>,
    parent_sync_err: Option<io::Error>,
}

impl PreservationReport {
    fn format_detail(&self) -> String {
        let mut sync_notes = Vec::new();
        if let Some(err) = &self.stage_sync_err {
            sync_notes.push(format!("stage dir sync failed: {err}"));
        }
        if let Some(err) = &self.parent_sync_err {
            sync_notes.push(format!("parent dir sync failed: {err}"));
        }
        let durability_prefix = if sync_notes.is_empty() {
            String::new()
        } else {
            format!("durability not guaranteed ({}); ", sync_notes.join("; "))
        };
        match &self.location {
            PreservationLocation::AnchoredRelative {
                rel_path,
                original_parent,
            } => format!(
                "{durability_prefix}preserved relative to pinned parent directory as {} \
                 (originally under {}; current path may differ if an ancestor directory was \
                 renamed or the entry moved after verification)",
                rel_path.display(),
                original_parent.display(),
            ),
            PreservationLocation::MovedOrReplaced(name) => format!(
                "{durability_prefix}staging directory was moved or replaced concurrently \
                 (original name {name} is no longer valid; recovery location cannot be guaranteed)"
            ),
            PreservationLocation::EntryMissing(name) => format!(
                "{durability_prefix}quarantined entry is no longer present inside staging \
                 directory {name}; recovery location cannot be guaranteed"
            ),
            PreservationLocation::Unverifiable(err) => format!(
                "{durability_prefix}could not verify staging directory location \
                 ({err}; recovery location cannot be guaranteed)"
            ),
        }
    }
}

pub(super) struct ExclusiveStageDir<'a> {
    parent_dir: &'a fs::File,
    name: String,
    fd: Option<fs::File>,
    dev: i128,
    ino: i128,
    active: bool,
}

impl<'a> ExclusiveStageDir<'a> {
    /// Creates a unique `0700` staging directory under `parent_dir`, opens it with
    /// `O_DIRECTORY | O_NOFOLLOW`, pins `(dev, ino)` via `fstat`, and checks cross-UID ACL
    /// isolation. If the hook, `openat`, or `fstat` fails before `(dev, ino)` is pinned, the
    /// empty directory is conservatively retained rather than issuing an unverified `unlinkat`.
    pub(super) fn create(
        parent_dir: &'a fs::File,
        parent_dev: i128,
        source: &Path,
        hooks: &mut ReplaceHooks<'_>,
    ) -> io::Result<Self> {
        let name = create_unique_dir(parent_dir)?;
        if let Some(hook) = hooks.after_stage_mkdir.as_deref_mut() {
            let stage_path = path_under_sibling(source, &name);
            hook(&stage_path)?;
        }
        let open_flags = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
        let fd: fs::File = openat(parent_dir, &name, open_flags, Mode::empty())?.into();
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

    pub(super) fn fd(&self) -> io::Result<&fs::File> {
        self.fd
            .as_ref()
            .ok_or_else(|| io::Error::other("staging directory already closed"))
    }

    pub(super) fn path_under(&self, sibling: &Path) -> PathBuf {
        path_under_sibling(sibling, &self.name)
    }

    fn is_same_parent_entry(&self) -> io::Result<bool> {
        match statat(self.parent_dir, &self.name, AtFlags::SYMLINK_NOFOLLOW) {
            Ok(stat) => Ok(stat_identity(&stat) == (self.dev, self.ino)),
            Err(Errno::NOENT) => Ok(false),
            Err(err) => Err(err.into()),
        }
    }

    /// Disarms `Drop` cleanup, syncs both directories (capturing any errors), and verifies the
    /// parent entry still points to `(self.dev, self.ino)` while `self.fd` pins the inode before
    /// reporting a qualified parent-descriptor-relative recovery location.
    fn preserve(mut self, source: &Path, hooks: &mut ReplaceHooks<'_>) -> PreservationReport {
        self.active = false;
        let (entry_present, stage_sync_err) = match self.fd.as_ref() {
            Some(fd) => {
                let present = statat(fd, STAGED_ENTRY, AtFlags::SYMLINK_NOFOLLOW).is_ok();
                let err = sync_stage_fd(fd, hooks).err();
                (present, err)
            }
            None => (
                false,
                Some(io::Error::other("staging directory already closed")),
            ),
        };
        let parent_sync_err = sync_parent_fd(self.parent_dir, hooks).err();
        let location = if !entry_present {
            PreservationLocation::EntryMissing(std::mem::take(&mut self.name))
        } else {
            match self.is_same_parent_entry() {
                Ok(true) => {
                    let original_parent = match source.parent() {
                        Some(parent) if !parent.as_os_str().is_empty() => parent.to_path_buf(),
                        _ => PathBuf::from("."),
                    };
                    let rel_path = PathBuf::from(&self.name).join(STAGED_ENTRY);
                    PreservationLocation::AnchoredRelative {
                        rel_path,
                        original_parent,
                    }
                }
                Ok(false) => PreservationLocation::MovedOrReplaced(std::mem::take(&mut self.name)),
                Err(err) => PreservationLocation::Unverifiable(err),
            }
        };
        self.fd.take();
        PreservationReport {
            location,
            stage_sync_err,
            parent_sync_err,
        }
    }

    pub(super) fn sync_and_cleanup_best_effort(
        mut self,
        source: &Path,
        hooks: &mut ReplaceHooks<'_>,
    ) {
        if let Some(fd) = self.fd.as_ref() {
            let _ = sync_stage_fd(fd, hooks);
        }
        self.active = false;
        if self.is_same_parent_entry().unwrap_or(false) {
            run_before_remove_hook(hooks, &self.path_under(source));
            if parent_prevents_foreign_swap(self.parent_dir) {
                let _ = unlinkat(self.parent_dir, &self.name, AtFlags::REMOVEDIR);
            }
        }
        self.fd.take();
    }

    pub(super) fn sync_and_remove_after_replace(
        mut self,
        source: &Path,
        hooks: &mut ReplaceHooks<'_>,
    ) -> io::Result<()> {
        if let Some(fd) = self.fd.as_ref() {
            sync_stage_fd(fd, hooks)?;
        }
        self.active = false;
        if !self.is_same_parent_entry()? {
            // Another writer moved or replaced the staging directory name after `target`
            // already landed; never unlink a foreign directory or report a false failure.
            self.fd.take();
            return Ok(());
        }
        run_before_remove_hook(hooks, &self.path_under(source));
        if !parent_prevents_foreign_swap(self.parent_dir) {
            // Parent permits other UIDs to rename/swap entries; conservatively retain the empty
            // staging directory rather than risking a cross-UID TOCTOU deletion. (Under POSIX,
            // same-UID processes share discretionary privilege; `self.fd` stays open through
            // `unlinkat` below to prevent `(dev, ino)` recycling.)
            self.fd.take();
            return Ok(());
        }
        let result = match unlinkat(self.parent_dir, &self.name, AtFlags::REMOVEDIR) {
            Ok(()) | Err(Errno::NOENT) => Ok(()),
            Err(Errno::NOTEMPTY | Errno::EXIST | Errno::NOTDIR)
                if !self.is_same_parent_entry().unwrap_or(true) =>
            {
                Ok(())
            }
            Err(err) => Err(err.into()),
        };
        self.fd.take();
        result
    }

    pub(super) fn restore_or_preserve(
        self,
        target: RestoreTarget<'_>,
        primary_err: io::Error,
        hooks: &mut ReplaceHooks<'_>,
    ) -> io::Error {
        let restore_res = self.fd().and_then(|fd| {
            restore_entry_noreplace(fd, self.parent_dir, target.src_name, target.is_dir)
        });
        match restore_res {
            Ok(()) => {
                self.sync_and_cleanup_best_effort(target.source, hooks);
                primary_err
            }
            Err(restore_err) => {
                let report = self.preserve(target.source, hooks);
                io::Error::new(
                    primary_err.kind(),
                    format!(
                        "{primary_err}; could not restore quarantined entry ({restore_err}); {}",
                        report.format_detail()
                    ),
                )
            }
        }
    }

    pub(super) fn preserve_with_error(
        self,
        source: &Path,
        primary_err: io::Error,
        hooks: &mut ReplaceHooks<'_>,
    ) -> io::Error {
        let report = self.preserve(source, hooks);
        io::Error::new(
            primary_err.kind(),
            format!("{primary_err}; {}", report.format_detail()),
        )
    }
}

impl Drop for ExclusiveStageDir<'_> {
    fn drop(&mut self) {
        if self.active
            && parent_prevents_foreign_swap(self.parent_dir)
            && self.is_same_parent_entry().unwrap_or(false)
        {
            let _ = unlinkat(self.parent_dir, &self.name, AtFlags::REMOVEDIR);
        }
        self.fd.take();
    }
}

fn path_under_sibling(sibling: &Path, name: &str) -> PathBuf {
    sibling
        .parent()
        .map_or_else(|| PathBuf::from(name), |parent| parent.join(name))
}

fn sync_stage_fd(fd: &fs::File, hooks: &mut ReplaceHooks<'_>) -> io::Result<()> {
    if let Some(hook) = hooks.sync_stage_dir.as_deref_mut() {
        hook()?;
    }
    fd.sync_all()
}

fn sync_parent_fd(parent_dir: &fs::File, hooks: &mut ReplaceHooks<'_>) -> io::Result<()> {
    if let Some(hook) = hooks.sync_parent_dir.as_deref_mut() {
        hook()?;
    }
    parent_dir.sync_all()
}

fn run_before_remove_hook(hooks: &mut ReplaceHooks<'_>, stage_path: &Path) {
    if let Some(hook) = hooks.before_stage_dir_remove.as_deref_mut() {
        let _ = hook(stage_path);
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
pub(crate) fn restore_entry_via_linkat(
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
