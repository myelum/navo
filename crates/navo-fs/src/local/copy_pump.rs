use std::cell::RefCell;
#[cfg(not(windows))]
use std::fs;
use std::fs::File;
use std::io::{Read, Write};
#[cfg(not(windows))]
use std::path::Path;
#[cfg(not(windows))]
use std::time::SystemTime;

use navo_core::{FsError, FsErrorKind, Location};

#[cfg(not(windows))]
use super::{copied_source, identity, os_path};
use super::{error, io_error};
const CHUNK: usize = 1 << 20;

thread_local! {
    static BUFFER: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
    #[cfg(test)]
    static ALLOCATIONS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

pub(super) enum PumpError {
    Read(std::io::Error),
    Write(std::io::Error),
    Cancelled,
}

impl PumpError {
    pub(super) fn located(self, source: &Location, target: &Location) -> FsError {
        match self {
            Self::Read(e)
                if e.get_ref()
                    .is_some_and(|error| error.is::<crate::git::FilterReadError>()) =>
            {
                error(FsErrorKind::SourceFilterFailed, source)
            }
            Self::Read(e) => match e
                .get_ref()
                .and_then(|e| e.downcast_ref::<navo_git::GitError>())
            {
                Some(navo_git::GitError::Timeout) => error(FsErrorKind::Timeout, source),
                Some(navo_git::GitError::Paused) => error(FsErrorKind::Locked, source),
                Some(navo_git::GitError::Command { .. }) => {
                    error(FsErrorKind::SourceFilterFailed, source)
                }
                _ => io_error(&e, source),
            },
            Self::Write(e) => io_error(&e, target),
            Self::Cancelled => error(FsErrorKind::Cancelled, target),
        }
    }
}

pub(super) fn pump<R: Read + ?Sized>(
    input: &mut R,
    output: &mut File,
    control: &mut crate::CopyControl<'_>,
) -> Result<u64, PumpError> {
    with_buffer(|buffer| pump_into(input, output, control, buffer, None))
}

/// Streams `input` into `output` using the 1 MiB thread-local buffer while computing the BLAKE3
/// digest of the copied bytes in-flight.
#[cfg(not(windows))]
pub(super) fn pump_hashed<R: Read + ?Sized>(
    input: &mut R,
    output: &mut File,
    control: &mut crate::CopyControl<'_>,
) -> Result<(u64, [u8; 32]), PumpError> {
    let mut hasher = blake3::Hasher::new();
    let total = with_buffer(|buffer| pump_into(input, output, control, buffer, Some(&mut hasher)))?;
    Ok((total, *hasher.finalize().as_bytes()))
}

#[cfg(not(windows))]
#[derive(PartialEq, Eq)]
struct SourceSnapshot {
    len: u64,
    modified: Option<SystemTime>,
    #[cfg(unix)]
    unix: (u64, u64, i64, i64),
}

#[cfg(not(windows))]
impl SourceSnapshot {
    fn from_meta(metadata: &fs::Metadata) -> Self {
        #[cfg(unix)]
        let unix = {
            use std::os::unix::fs::MetadataExt;
            (
                metadata.dev(),
                metadata.ino(),
                metadata.ctime(),
                metadata.ctime_nsec(),
            )
        };
        Self {
            len: metadata.len(),
            modified: metadata.modified().ok(),
            #[cfg(unix)]
            unix,
        }
    }
}

/// Verifies that the source handle and path still match `before` after streaming so concurrent
/// in-place edits or path swaps fall back to `ReadAgain`. On coarse-timestamp filesystems (such as
/// FAT/exFAT on Linux, ~2 s granularity), `ctime` precision is the strongest metadata signal
/// available without an unconditional second source read.
#[cfg(not(windows))]
fn source_unchanged(
    input: &File,
    source_path: &Path,
    before: &SourceSnapshot,
    read: crate::CopiedSource,
    total: u64,
) -> bool {
    if total != before.len || before.modified.is_none() || !read.proves() {
        return false;
    }
    let Ok(after_meta) = input.metadata() else {
        return false;
    };
    if SourceSnapshot::from_meta(&after_meta) != *before {
        return false;
    }
    if copied_source(input, &after_meta).ok() != Some(read) {
        return false;
    }
    fs::symlink_metadata(source_path)
        .is_ok_and(|path_meta| SourceSnapshot::from_meta(&path_meta) == *before)
}

/// Copies `request.source` into the new file `request.target` in a single sequential read,
/// computing the source BLAKE3 digest in-flight and capturing `CopiedSource` from that same open
/// source handle. Returns `digest: None` if the source changed during the copy so verification
/// falls back to re-hashing the source on disk.
#[cfg(not(windows))]
pub(super) fn copy_stream_hashed(
    request: crate::MoveCopy<'_>,
    mut control: crate::CopyControl<'_>,
) -> Result<(u64, crate::CopiedSource, Option<[u8; 32]>), FsError> {
    if control.cancel.is_cancelled() {
        return Err(error(FsErrorKind::Cancelled, request.target));
    }
    let source_path = os_path(request.source)?;
    let mut input =
        File::open(&source_path).map_err(|failure| io_error(&failure, request.source))?;
    let metadata = input
        .metadata()
        .map_err(|failure| io_error(&failure, request.source))?;
    let before = SourceSnapshot::from_meta(&metadata);
    let read =
        copied_source(&input, &metadata).map_err(|failure| io_error(&failure, request.source))?;
    let target_path = os_path(request.target)?;
    let mut output = File::options()
        .write(true)
        .create_new(true)
        .open(&target_path)
        .map_err(|failure| io_error(&failure, request.target))?;
    let strict_stamp = request.created.is_some();
    if let Some(created) = request.created {
        let found = identity::from_file(&output)
            .map_err(|failure| io_error(&failure, request.target))?
            .ok_or_else(|| error(FsErrorKind::IdentityUnavailable, request.target))?;
        created(found)?;
    }
    let (total, hash) = pump_hashed(&mut input, &mut output, &mut control)
        .map_err(|failure| failure.located(request.source, request.target))?;
    let digest = source_unchanged(&input, &source_path, &before, read, total).then_some(hash);
    finish_copied_output(output, &target_path, &metadata, strict_stamp)
        .map_err(|failure| io_error(&failure, request.target))?;
    Ok((total, read, digest))
}

#[cfg(not(windows))]
fn finish_copied_output(
    output: File,
    target_path: &Path,
    metadata: &fs::Metadata,
    strict_stamp: bool,
) -> std::io::Result<()> {
    if let Ok(modified) = metadata.modified() {
        let stamped = output.set_modified(modified);
        if strict_stamp {
            stamped?;
        }
    }
    output.sync_all()?;
    if metadata.permissions().readonly() {
        let mut permissions = metadata.permissions();
        permissions.set_readonly(true);
        let applied = output.set_permissions(permissions);
        if strict_stamp {
            applied?;
        } else if applied.is_err() {
            drop(output);
            let mut perms = metadata.permissions();
            perms.set_readonly(true);
            let _ = fs::set_permissions(target_path, perms);
        }
    }
    Ok(())
}

fn with_buffer<T>(run: impl FnOnce(&mut [u8]) -> T) -> T {
    let mut buffer = BUFFER.with_borrow_mut(std::mem::take);
    if buffer.len() < CHUNK {
        buffer.resize(CHUNK, 0);
        #[cfg(test)]
        ALLOCATIONS.with(|count| count.set(count.get() + 1));
    }
    let result = run(&mut buffer);
    BUFFER.with_borrow_mut(|slot| *slot = buffer);
    result
}

fn pump_into<R: Read + ?Sized>(
    input: &mut R,
    output: &mut File,
    control: &mut crate::CopyControl<'_>,
    buffer: &mut [u8],
    mut hasher: Option<&mut blake3::Hasher>,
) -> Result<u64, PumpError> {
    let mut total = 0_u64;
    loop {
        if control.cancel.is_cancelled() {
            return Err(PumpError::Cancelled);
        }
        let read = match input.read(buffer) {
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
            result => result.map_err(PumpError::Read)?,
        };
        if read == 0 {
            return Ok(total);
        }
        let chunk = buffer.get(..read).unwrap_or_default();
        if let Some(state) = hasher.as_deref_mut() {
            state.update(chunk);
        }
        output.write_all(chunk).map_err(PumpError::Write)?;
        total += read as u64;
        (control.progress)(total);
    }
}

#[cfg(test)]
pub(super) fn allocations() -> usize {
    ALLOCATIONS.with(std::cell::Cell::get)
}

#[cfg(test)]
mod tests {
    use navo_core::{FsErrorKind, Location, ProviderPath};
    use navo_git::GitError;

    use super::PumpError;

    #[test]
    fn a_paused_read_is_locked_at_the_source() {
        let source = Location::local(ProviderPath::from_text("/source")).unwrap();
        let target = Location::local(ProviderPath::from_text("/target")).unwrap();
        let error =
            PumpError::Read(std::io::Error::other(GitError::Paused)).located(&source, &target);
        assert_eq!(error.kind, FsErrorKind::Locked);
        assert_eq!(error.location.as_ref(), Some(&source));
    }
}
