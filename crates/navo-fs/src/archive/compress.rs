//! Safe local-to-ZIP creation: streams selected local files and folder trees into an owned
//! sibling temporary ZIP, enforces link/special/recursion/budget guards, publishes exclusively
//! without clobbering, and journals `PlacedFile` for stamp-verified undo. `ArchiveFs` stays
//! strictly read-only.

mod temp;
mod walk;

use std::fs::File;
use std::io::{BufWriter, Read, Write};
use std::path::Path;

use navo_core::{FsError, FsErrorKind, Location, OpKind, OperationPlan, Step, Totals};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

use super::{MAX_ENTRIES, UNPACK_BUDGET, UnsafeReason};
use crate::local::{local_io_error, local_modified_ms};
use crate::{CancelToken, FileStamp, JobContext, PlacedFile, Progress, StepOutcome};
use temp::OwnedTemp;
use walk::{
    WalkItem, WalkItemKind, WalkedPlan, open_regular_nofollow, validate_destination, walk_all,
};

const CHUNK: usize = 64 * 1024;

/// Resource limits enforced while scanning and streaming a new ZIP archive.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CompressLimits {
    pub max_entries: usize,
    pub max_bytes: u64,
}

impl Default for CompressLimits {
    fn default() -> Self {
        Self {
            max_entries: MAX_ENTRIES,
            max_bytes: UNPACK_BUDGET,
        }
    }
}

/// Request to compress one or more local files/folders into a brand-new local ZIP file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompressRequest {
    pub sources: Vec<Location>,
    pub target: Location,
    pub limits: CompressLimits,
}

impl CompressRequest {
    #[must_use]
    pub fn new(sources: Vec<Location>, target: Location) -> Self {
        Self {
            sources,
            target,
            limits: CompressLimits::default(),
        }
    }
}

/// Summary returned after the finished ZIP has been exclusively published to `target`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompressResult {
    pub target: Location,
    pub stamp: FileStamp,
    pub entries: usize,
    pub bytes_read: u64,
}

/// Typed failure from ZIP compression; any failure leaves zero final ZIP and cleans only the
/// owned temporary file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CompressError {
    EmptySelection,
    NotLocal(Location),
    AlreadyExists(Location),
    OutputInsideInput {
        source: Box<Location>,
        target: Box<Location>,
    },
    UnsafeName {
        name: String,
        reason: UnsafeReason,
    },
    InvalidDestination(String),
    DuplicateEntry(String),
    SymlinkRefused(Location),
    SpecialFileRefused(Location),
    TooManyEntries {
        limit: usize,
    },
    OverBudget {
        limit: u64,
    },
    Cancelled,
    Fs(Box<FsError>),
}

impl CompressError {
    pub(crate) fn fs(error: FsError) -> Self {
        Self::Fs(Box::new(error))
    }

    /// Maps this failure to an `FsError` for journal/job reporting.
    #[must_use]
    pub fn to_fs_error(&self, fallback: &Location) -> FsError {
        let (kind, loc) = match self {
            Self::Cancelled => (FsErrorKind::Cancelled, fallback),
            Self::AlreadyExists(target) => (FsErrorKind::NameInvalid, target),
            Self::NotLocal(place)
            | Self::SymlinkRefused(place)
            | Self::SpecialFileRefused(place) => (FsErrorKind::NotSupportedYet, place),
            Self::OutputInsideInput { target, .. } => (FsErrorKind::NameInvalid, target.as_ref()),
            Self::EmptySelection
            | Self::UnsafeName { .. }
            | Self::InvalidDestination(_)
            | Self::DuplicateEntry(_) => (FsErrorKind::NameInvalid, fallback),
            Self::TooManyEntries { .. } | Self::OverBudget { .. } => {
                (FsErrorKind::DiskFull, fallback)
            }
            Self::Fs(error) => return error.as_ref().clone(),
        };
        FsError {
            location: Some(loc.clone()),
            ..FsError::new(kind)
        }
    }
}

#[cfg(test)]
pub(crate) struct CompressHooks<'a> {
    pub before_publish: Option<&'a mut dyn FnMut(&Path)>,
    pub on_chunk: Option<&'a mut dyn FnMut(u64)>,
}

struct StreamCtx<'a, 'b> {
    target: &'a Location,
    max_bytes: u64,
    bytes_read: u64,
    state: Progress,
    progress: &'a mut dyn FnMut(&Progress),
    cancel: &'a CancelToken,
    on_chunk: Option<&'b mut dyn FnMut(u64)>,
}

/// Builds the single-output journaled `OperationPlan` representing a ZIP compression job so
/// Navo's rollback undoes only the newly placed ZIP when its `FileStamp` still matches.
pub fn compress_plan(
    sources: &[Location],
    target: &Location,
) -> Result<OperationPlan, CompressError> {
    let Some(first) = sources.first() else {
        return Err(CompressError::EmptySelection);
    };
    Ok(OperationPlan {
        kind: OpKind::Copy,
        steps: vec![Step::CopyFile {
            source: first.clone(),
            target: target.clone(),
            size: 0,
        }],
        conflicts: Vec::new(),
        risks: Vec::new(),
        totals: Totals {
            files: u64::try_from(sources.len()).unwrap_or(u64::MAX),
            folders: 0,
            bytes: 0,
        },
    })
}

/// Streams `request.sources` into a newly created ZIP at `request.target` without touching any
/// existing destination file.
pub fn compress_to_zip(
    request: &CompressRequest,
    progress: &mut dyn FnMut(&Progress),
    cancel: &CancelToken,
) -> Result<CompressResult, CompressError> {
    compress_impl(request, progress, cancel, None, None)
}

/// Executes a journaled ZIP compression job: compresses exclusively, records `PlacedFile` with
/// `FileStamp` in `ctx.log` (when overwrite-retention is not active), and marks step 0 done.
pub fn run_compress_job(
    request: &CompressRequest,
    ctx: &mut JobContext<'_>,
) -> Result<CompressResult, CompressError> {
    let result = compress_to_zip(request, ctx.progress, ctx.cancel)?;
    if !ctx.log.preserve_overwrites() {
        ctx.log
            .journal_placed(&PlacedFile {
                target: result.target.clone(),
                stamp: result.stamp,
                source: None,
            })
            .map_err(CompressError::fs)?;
    }
    ctx.log
        .step(0, StepOutcome::Done)
        .map_err(CompressError::fs)?;
    Ok(result)
}

#[cfg(test)]
pub(crate) fn compress_to_zip_with_hooks(
    request: &CompressRequest,
    progress: &mut dyn FnMut(&Progress),
    cancel: &CancelToken,
    hooks: CompressHooks<'_>,
) -> Result<CompressResult, CompressError> {
    compress_impl(
        request,
        progress,
        cancel,
        hooks.before_publish,
        hooks.on_chunk,
    )
}

fn compress_impl(
    request: &CompressRequest,
    progress: &mut dyn FnMut(&Progress),
    cancel: &CancelToken,
    before_publish: Option<&mut dyn FnMut(&Path)>,
    on_chunk: Option<&mut dyn FnMut(u64)>,
) -> Result<CompressResult, CompressError> {
    if request.sources.is_empty() {
        return Err(CompressError::EmptySelection);
    }
    if cancel.is_cancelled() {
        return Err(CompressError::Cancelled);
    }
    let dest = validate_destination(&request.target)?;
    let plan = walk_all(&dest, request, cancel)?;
    let (temp, file) = OwnedTemp::create(&dest.parent, &request.target)?;
    let mut stream = StreamCtx {
        target: &request.target,
        max_bytes: request.limits.max_bytes,
        bytes_read: 0,
        state: Progress {
            bytes_done: 0,
            bytes_total: plan.total_bytes,
            files_done: 0,
            files_total: plan.total_files,
            current: None,
            paused: false,
        },
        progress,
        cancel,
        on_chunk,
    };
    let stamp = write_zip(file, &plan, &mut stream)?;
    if cancel.is_cancelled() {
        return Err(CompressError::Cancelled);
    }
    if let Some(hook) = before_publish {
        hook(&dest.path);
    }
    temp.publish(&dest, &request.target)?;
    Ok(CompressResult {
        target: request.target.clone(),
        stamp,
        entries: plan.items.len(),
        bytes_read: stream.bytes_read,
    })
}

fn write_zip(
    file: File,
    plan: &WalkedPlan,
    ctx: &mut StreamCtx<'_, '_>,
) -> Result<FileStamp, CompressError> {
    let mut writer = ZipWriter::new(BufWriter::new(file));
    let mut buf = vec![0_u8; CHUNK];
    for item in &plan.items {
        write_item(&mut writer, item, &mut buf, ctx)?;
    }
    let buffered = writer.finish().map_err(|e| zip_err(e, ctx.target))?;
    let file = buffered
        .into_inner()
        .map_err(|e| CompressError::fs(local_io_error(&e.into_error(), ctx.target)))?;
    file.sync_all()
        .map_err(|e| CompressError::fs(local_io_error(&e, ctx.target)))?;
    let meta = file
        .metadata()
        .map_err(|e| CompressError::fs(local_io_error(&e, ctx.target)))?;
    Ok(FileStamp {
        size: meta.len(),
        modified_ms: local_modified_ms(&meta),
    })
}

fn write_item(
    writer: &mut ZipWriter<BufWriter<File>>,
    item: &WalkItem,
    buf: &mut [u8],
    ctx: &mut StreamCtx<'_, '_>,
) -> Result<(), CompressError> {
    check_cancel_or_pause(ctx)?;
    ctx.state.current = Some(item.location.clone());
    (ctx.progress)(&ctx.state);
    match item.kind {
        WalkItemKind::Dir => {
            let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
            writer
                .add_directory(&item.zip_name, opts)
                .map_err(|e| zip_err(e, ctx.target))
        }
        WalkItemKind::File { size } => {
            let opts = SimpleFileOptions::default()
                .compression_method(CompressionMethod::Deflated)
                .large_file(size >= u64::from(u32::MAX));
            writer
                .start_file(&item.zip_name, opts)
                .map_err(|e| zip_err(e, ctx.target))?;
            let mut reader = open_regular_nofollow(&item.path, &item.location)?;
            pump_file(&mut reader, writer, buf, (&item.location, ctx))?;
            ctx.state.files_done = ctx.state.files_done.saturating_add(1);
            (ctx.progress)(&ctx.state);
            Ok(())
        }
    }
}

fn pump_file(
    reader: &mut File,
    writer: &mut ZipWriter<BufWriter<File>>,
    buf: &mut [u8],
    (source, ctx): (&Location, &mut StreamCtx<'_, '_>),
) -> Result<(), CompressError> {
    loop {
        check_cancel_or_pause(ctx)?;
        let read = reader
            .read(buf)
            .map_err(|e| CompressError::fs(local_io_error(&e, source)))?;
        if read == 0 {
            return Ok(());
        }
        let read_u64 = u64::try_from(read).unwrap_or(u64::MAX);
        ctx.bytes_read = ctx
            .bytes_read
            .checked_add(read_u64)
            .filter(|total| *total <= ctx.max_bytes)
            .ok_or(CompressError::OverBudget {
                limit: ctx.max_bytes,
            })?;
        writer
            .write_all(&buf[..read])
            .map_err(|e| CompressError::fs(local_io_error(&e, ctx.target)))?;
        ctx.state.bytes_done = ctx.bytes_read;
        ctx.state.bytes_total = ctx.state.bytes_total.max(ctx.bytes_read);
        (ctx.progress)(&ctx.state);
        if let Some(hook) = ctx.on_chunk.as_deref_mut() {
            hook(ctx.bytes_read);
        }
    }
}

fn check_cancel_or_pause(ctx: &mut StreamCtx<'_, '_>) -> Result<(), CompressError> {
    if ctx.cancel.is_cancelled() {
        return Err(CompressError::Cancelled);
    }
    if ctx.cancel.is_paused() {
        ctx.state.paused = true;
        (ctx.progress)(&ctx.state);
        ctx.cancel.wait_while_paused();
        ctx.state.paused = false;
        (ctx.progress)(&ctx.state);
        if ctx.cancel.is_cancelled() {
            return Err(CompressError::Cancelled);
        }
    }
    Ok(())
}

fn zip_err(err: zip::result::ZipError, target: &Location) -> CompressError {
    match err {
        zip::result::ZipError::Io(io_err) => CompressError::fs(local_io_error(&io_err, target)),
        other => CompressError::InvalidDestination(other.to_string()),
    }
}
