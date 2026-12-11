//! Owned sibling temporary ZIP file management: exclusive creation, identity-verified cleanup on
//! cancel/error, and exclusive non-clobbering publish.

use std::fs::{self, File, OpenOptions};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use navo_core::Location;

use super::CompressError;
use super::walk::{ValidatedTarget, is_symlink_or_reparse};
use crate::local::{flush_folder, identity, local_io_error, rename_exclusive};
use crate::{ALREADY_EXISTS_CODES, FileIdentity, TEMP_SUFFIX};

const TEMP_ATTEMPTS: usize = 16;

static TEMP_SEQ: AtomicU64 = AtomicU64::new(1);

pub(super) struct OwnedTemp {
    path: PathBuf,
    identity: Option<FileIdentity>,
    published: bool,
}

impl OwnedTemp {
    pub(super) fn create(parent: &Path, target: &Location) -> Result<(Self, File), CompressError> {
        let pid = std::process::id();
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.subsec_nanos());
        for _ in 0..TEMP_ATTEMPTS {
            let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
            let name = format!(".navo-zip-{pid}-{seq}-{nanos}{TEMP_SUFFIX}");
            let path = parent.join(name);
            match open_temp_exclusive(&path) {
                Ok(file) => {
                    let id = identity::from_file(&file).ok().flatten();
                    return Ok((
                        Self {
                            path,
                            identity: id,
                            published: false,
                        },
                        file,
                    ));
                }
                Err(err) if is_already_exists(&err) => continue,
                Err(err) => return Err(CompressError::fs(local_io_error(&err, target))),
            }
        }
        Err(CompressError::InvalidDestination(
            "could not allocate temporary archive file".to_owned(),
        ))
    }

    pub(super) fn publish(
        mut self,
        dest: &ValidatedTarget,
        target: &Location,
    ) -> Result<(), CompressError> {
        match rename_exclusive(&self.path, &dest.path) {
            Ok(()) => {
                self.published = true;
                let _ = flush_folder(&dest.parent);
                Ok(())
            }
            Err(err) if is_already_exists(&err) => {
                Err(CompressError::AlreadyExists(target.clone()))
            }
            Err(err) => Err(CompressError::fs(local_io_error(&err, target))),
        }
    }
}

impl Drop for OwnedTemp {
    fn drop(&mut self) {
        if self.published {
            return;
        }
        remove_owned_temp(&self.path, self.identity);
    }
}

fn open_temp_exclusive(path: &Path) -> io::Result<File> {
    let mut opts = OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        let flags = (rustix::fs::OFlags::NOFOLLOW | rustix::fs::OFlags::CLOEXEC)
            .bits()
            .cast_signed();
        opts.custom_flags(flags);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        use windows_sys::Win32::Storage::FileSystem::FILE_FLAG_OPEN_REPARSE_POINT;
        opts.custom_flags(FILE_FLAG_OPEN_REPARSE_POINT);
    }
    opts.open(path)
}

fn remove_owned_temp(path: &Path, expected: Option<FileIdentity>) {
    #[cfg(windows)]
    if let Some(id) = expected {
        let _ = crate::local::remove_owned_path(path, id);
        return;
    }
    if let Some(id) = expected
        && identity::read(path).ok().flatten() != Some(id)
    {
        return;
    }
    if fs::symlink_metadata(path).is_ok_and(|meta| meta.is_file() && !is_symlink_or_reparse(&meta))
    {
        let _ = fs::remove_file(path);
    }
}

fn is_already_exists(err: &io::Error) -> bool {
    err.kind() == io::ErrorKind::AlreadyExists
        || err
            .raw_os_error()
            .is_some_and(|code| ALREADY_EXISTS_CODES.contains(&code))
}
