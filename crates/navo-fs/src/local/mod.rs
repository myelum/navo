#[cfg(any(windows, test))]
mod attribute_bits;
mod copy_pump;
mod flush;
mod guard;
mod hash;
#[cfg(windows)]
mod hidden;
mod link;
#[cfg(target_os = "linux")]
mod linux_watch;
mod listing;
mod owned;
#[cfg(windows)]
mod owned_windows;
#[cfg(any(windows, test))]
mod vault_protection;
#[cfg(target_os = "linux")]
use linux_watch as platform_watch;
#[cfg(any(windows, test))]
mod notify_info;
#[cfg(unix)]
mod unix;
#[cfg(unix)]
use unix as platform;
#[cfg(windows)]
mod windows;
#[cfg(windows)]
use windows as platform;
mod ops;
mod space;
mod stream;
#[cfg(any(unix, windows))]
mod verified;
#[cfg(windows)]
mod win_copy;
#[cfg(windows)]
mod win_details;
#[cfg(windows)]
mod win_list;
#[cfg(windows)]
mod win_lock;
#[cfg(windows)]
mod win_owner;
#[cfg(windows)]
mod win_rename_handle;
#[cfg(windows)]
mod win_replace;
#[cfg(windows)]
mod win_sizes;
#[cfg(windows)]
mod win_volume;
#[cfg(windows)]
mod win_watch;
#[cfg(windows)]
use win_watch as platform_watch;

use std::ffi::OsStr;
use std::fs::{self, DirEntry, Metadata};
use std::io;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use navo_core::{FsError, FsErrorKind, Location, LockHolder, ProviderId, ProviderPath};

pub(crate) use guard::refuse_reserved;
pub use guard::{MutationLocations, mutation_location, save_location};
pub use link::make_link;
#[cfg(test)]
pub(crate) use sidewise_fs::native::verbatim;
pub use sidewise_fs::native::{error, identity, native_identity, os_path};

#[cfg(any(unix, windows))]
use crate::SizeEntry;
#[cfg(any(windows, target_os = "linux"))]
use crate::watch::Depth;
use crate::{CancelToken, Capabilities, EntryKind, FsEntry, ListSink, Provider};
#[cfg(any(windows, target_os = "linux"))]
use crate::{Watch, WatchSink};

const DEFAULT_BATCH: usize = 512;

type Children<'a> = Box<dyn Iterator<Item = Result<FsEntry, FsError>> + 'a>;

#[derive(Debug, Clone)]
pub struct AutoTuning {
    pub unbuffered_from: u64,
    pub ssd_workers: usize,
    pub network_workers: usize,
    pub slow_workers: usize,
}

impl Default for AutoTuning {
    fn default() -> Self {
        Self {
            unbuffered_from: 256 * 1024 * 1024,
            ssd_workers: 4,
            network_workers: 8,
            slow_workers: 1,
        }
    }
}

#[derive(Debug, Clone)]
pub struct LocalFs {
    batch_size: usize,
    #[cfg(windows)]
    auto_tuning: AutoTuning,
    #[cfg(windows)]
    std_listing: bool,
}

impl LocalFs {
    #[must_use]
    pub fn new() -> Self {
        Self::with_auto_tuning(&AutoTuning::default())
    }

    #[must_use]
    #[cfg_attr(
        not(windows),
        expect(unused_variables, reason = "auto tuning is only used on Windows")
    )]
    pub fn with_auto_tuning(auto_tuning: &AutoTuning) -> Self {
        Self {
            batch_size: DEFAULT_BATCH,
            #[cfg(windows)]
            auto_tuning: auto_tuning.clone(),
            #[cfg(windows)]
            std_listing: false,
        }
    }

    #[must_use]
    pub fn with_batch_size(mut self, size: usize) -> Self {
        self.batch_size = size.max(1);
        self
    }

    #[must_use]
    pub fn with_std_listing(self) -> Self {
        Self {
            #[cfg(windows)]
            std_listing: true,
            ..self
        }
    }
}

impl Default for LocalFs {
    fn default() -> Self {
        Self::new()
    }
}

impl Provider for LocalFs {
    fn id(&self) -> ProviderId {
        ProviderId::local()
    }

    fn capabilities(&self) -> Capabilities {
        Capabilities {
            watch: cfg!(any(windows, target_os = "linux")),
            ..Capabilities::default()
        }
    }

    fn list(
        &self,
        folder: &Location,
        sink: &mut dyn ListSink,
        cancel: &CancelToken,
    ) -> Result<(), FsError> {
        let path = os_path(folder)?;
        let children = self.children(&path, folder, cancel)?;
        let job = listing::Job { folder, cancel };
        listing::pump(children, self.batch_size, sink, &job)
    }

    #[cfg(unix)]
    fn list_sizes(
        &self,
        folder: &Location,
        sink: &mut dyn FnMut(SizeEntry) -> std::ops::ControlFlow<()>,
        cancel: &CancelToken,
    ) -> Result<(), FsError> {
        unix::list_sizes(self.batch_size, folder, sink, cancel)
    }

    #[cfg(windows)]
    fn list_sizes(
        &self,
        folder: &Location,
        sink: &mut dyn FnMut(SizeEntry) -> std::ops::ControlFlow<()>,
        cancel: &CancelToken,
    ) -> Result<(), FsError> {
        win_sizes::list_sizes(self, folder, sink, cancel)
    }

    fn metadata(&self, location: &Location) -> Result<FsEntry, FsError> {
        let path = os_path(location)?;
        let metadata = fs::symlink_metadata(&path).map_err(|e| io_error(&e, location))?;
        let entry = match path.file_name() {
            Some(name) => entry(platform::entry_name(name), name, &metadata),
            None => entry(location.path().clone(), path.as_os_str(), &metadata),
        };
        Ok(followed(entry, &path))
    }

    fn details(&self, location: &Location) -> Result<crate::FileDetails, FsError> {
        platform::details(&os_path(location)?).map_err(|e| io_error(&e, location))
    }

    #[cfg(any(windows, target_os = "linux"))]
    fn watch(&self, folder: &Location, sink: WatchSink) -> Result<Watch, FsError> {
        let path = os_path(folder)?;
        Watch::start(folder, sink, |raw| {
            platform_watch::start(&path, folder, raw, Depth::Folder)
                .map_err(|e| io_error(&e, folder))
        })
    }

    #[cfg(any(windows, target_os = "linux"))]
    fn watch_tree(&self, folder: &Location, sink: WatchSink) -> Result<Watch, FsError> {
        let path = os_path(folder)?;
        Watch::start_tree(folder, sink, |raw| {
            platform_watch::start(&path, folder, raw, Depth::Subtree)
                .map_err(|e| io_error(&e, folder))
        })
    }

    #[cfg(windows)]
    fn watch_tree_names(&self, folder: &Location, sink: WatchSink) -> Result<Watch, FsError> {
        let path = os_path(folder)?;
        Watch::start_tree(folder, sink, |raw| {
            win_watch::start_names(&path, folder, raw, Depth::Subtree)
                .map_err(|e| io_error(&e, folder))
        })
    }
}

fn open_failure(failure: &io::Error, path: &Path, folder: &Location) -> FsError {
    let mut failure = io_error(failure, folder);
    if failure.kind == FsErrorKind::NotFound
        && fs::symlink_metadata(path).is_ok_and(|m| m.is_file())
    {
        failure.kind = FsErrorKind::NameInvalid;
    }
    failure
}

fn std_entry(child: io::Result<DirEntry>, folder: &Location) -> Option<Result<FsEntry, FsError>> {
    std_entry_with(child, folder, |entry, _, child| {
        followed(entry, &child.path())
    })
}

fn std_entry_with<T>(
    child: io::Result<DirEntry>,
    folder: &Location,
    convert: impl FnOnce(FsEntry, Option<&Metadata>, &DirEntry) -> T,
) -> Option<Result<T, FsError>> {
    let child = match child {
        Ok(child) => child,
        Err(e) => return Some(Err(io_error(&e, folder))),
    };
    let name = child.file_name();
    let metadata = match child.metadata() {
        Ok(metadata) => Some(metadata),
        Err(e) if e.kind() == io::ErrorKind::NotFound => return None,
        Err(_) => None,
    };
    let found = match &metadata {
        Some(metadata) => entry(platform::entry_name(&name), &name, metadata),
        None => bare_entry(&child, &name)?,
    };
    Some(Ok(convert(found, metadata.as_ref(), &child)))
}

fn entry(name: ProviderPath, os_name: &OsStr, metadata: &Metadata) -> FsEntry {
    let file_type = metadata.file_type();
    let kind = if file_type.is_symlink() {
        EntryKind::Link
    } else if file_type.is_dir() {
        EntryKind::Folder
    } else {
        EntryKind::File
    };
    FsEntry {
        name,
        kind,
        size: if kind == EntryKind::File {
            metadata.len()
        } else {
            0
        },
        modified_ms: modified_ms(metadata),
        attributes: platform::attributes(os_name, metadata),
    }
}

fn followed(mut entry: FsEntry, path: &Path) -> FsEntry {
    if entry.kind == EntryKind::Link {
        entry.attributes.link_to_folder = fs::metadata(path).is_ok_and(|m| m.is_dir());
    }
    entry
}

fn bare_entry(child: &DirEntry, name: &OsStr) -> Option<FsEntry> {
    let file_type = child.file_type().ok()?;
    let kind = if file_type.is_symlink() {
        EntryKind::Link
    } else if file_type.is_dir() {
        EntryKind::Folder
    } else {
        EntryKind::File
    };
    Some(FsEntry {
        name: platform::entry_name(name),
        kind,
        size: 0,
        modified_ms: None,
        attributes: platform::name_attributes(name),
    })
}

fn modified_ms(metadata: &Metadata) -> Option<i64> {
    ms_of(metadata.modified().ok()?)
}

fn ms_of(time: SystemTime) -> Option<i64> {
    match time.duration_since(UNIX_EPOCH) {
        Ok(after) => i64::try_from(after.as_millis()).ok(),
        Err(before) => i64::try_from(before.duration().as_millis())
            .ok()
            .map(i64::wrapping_neg),
    }
}

/// A move's source as read through its open handle `file`: file ID where the volume keeps one,
/// size, times and (on Windows) attribute bits.
fn copied_source(file: &fs::File, metadata: &Metadata) -> io::Result<crate::CopiedSource> {
    #[cfg(windows)]
    let attributes = Some(std::os::windows::fs::MetadataExt::file_attributes(metadata));
    #[cfg(not(windows))]
    let attributes = None;
    Ok(crate::CopiedSource {
        identity: identity::from_file(file)?,
        size: metadata.len(),
        modified_ms: modified_ms(metadata),
        created_ms: metadata.created().ok().and_then(ms_of),
        attributes,
    })
}

fn io_error(failure: &io::Error, location: &Location) -> FsError {
    let os_code = failure.raw_os_error();
    let kind = os_code.map_or_else(|| kind_of_io(failure.kind()), platform::error_kind);
    let holders = match kind {
        FsErrorKind::SharingViolation | FsErrorKind::Locked => lock_holders(location),
        _ => Vec::new(),
    };
    FsError {
        kind,
        location: Some(location.clone()),
        os_code,
        holders,
    }
}

#[cfg(windows)]
fn lock_holders(location: &Location) -> Vec<LockHolder> {
    os_path(location).map_or_else(|_| Vec::new(), |path| win_lock::holders(&path))
}

#[cfg(not(windows))]
fn lock_holders(_location: &Location) -> Vec<LockHolder> {
    Vec::new()
}

fn kind_of_io(kind: io::ErrorKind) -> FsErrorKind {
    match kind {
        io::ErrorKind::NotFound => FsErrorKind::NotFound,
        io::ErrorKind::PermissionDenied => FsErrorKind::AccessDenied,
        io::ErrorKind::NotADirectory | io::ErrorKind::InvalidFilename => FsErrorKind::NameInvalid,
        _ => FsErrorKind::Unknown,
    }
}

/// The volume root that contains `path`, spelled by the nearest ancestor of `path`.
#[cfg(windows)]
pub fn volume_mount_point(path: &Path) -> io::Result<std::path::PathBuf> {
    let mount = win_volume::mount_point(path)?;
    path.ancestors()
        .find(|level| win_volume::is_mount_point(level, &mount))
        .map(Path::to_path_buf)
        .ok_or_else(|| io::Error::other(format!("{} has no volume mount point", path.display())))
}

pub fn native_rename_atomic(
    source: &std::path::Path,
    target: &std::path::Path,
) -> std::io::Result<()> {
    platform::rename_atomic(source, target)
}

/// Moves `source` over `target` in one rename; on Windows the move is write-through, and a
/// target another process holds open falls back to a plain rename. A read-only target is refused.
pub fn native_replace(source: &Path, target: &Path) -> io::Result<()> {
    platform::replace_write_through(source, target)
}

pub(crate) fn rename_exclusive(source: &Path, target: &Path) -> io::Result<()> {
    platform::rename_new(source, target)
}

pub(crate) fn flush_folder(path: &Path) -> io::Result<()> {
    flush::flush(path)
}

pub(crate) fn local_io_error(failure: &io::Error, location: &Location) -> FsError {
    io_error(failure, location)
}

pub(crate) fn local_modified_ms(metadata: &Metadata) -> Option<i64> {
    modified_ms(metadata)
}

#[cfg(windows)]
pub(crate) fn remove_owned_path(path: &Path, expected: crate::FileIdentity) -> io::Result<()> {
    owned_windows::remove(path, expected)
}

#[cfg(test)]
mod tests;
