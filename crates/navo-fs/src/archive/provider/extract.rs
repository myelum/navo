//! Safe whole-archive scan for native `Extract…`: validates archive identity and limits, refuses
//! encrypted/truncated/over-budget archives, skips unsafe names and links with explicit reasons,
//! and emits pre-order `ScannedItem` trees for the streamed copy planner.

use std::collections::HashSet;
use std::path::Path;

use navo_core::{FsError, FsErrorKind, ItemKind, Location, ScannedItem};

use crate::{CancelToken, EntryKind, FileStamp};

use super::super::{ArchiveKind, MAX_ENTRIES, UNPACK_BUDGET};
use super::diagnostics::{ArchiveProblem, UnsafeReason};
use super::index::{self, ArchiveIndex};
use super::reading::state_ms;
use super::{ArchiveFs, location};

/// Resource limits enforced when scanning an archive for extraction.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ExtractLimits {
    pub max_entries: usize,
    pub max_bytes: u64,
}

impl Default for ExtractLimits {
    fn default() -> Self {
        Self {
            max_entries: MAX_ENTRIES,
            max_bytes: UNPACK_BUDGET,
        }
    }
}

/// Why an individual archive entry was skipped during extraction planning.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExtractSkipReason {
    Unsafe(UnsafeReason),
    Special(ArchiveKind),
}

/// An entry omitted from extraction with the reason it was refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtractSkipped {
    pub name: String,
    pub reason: ExtractSkipReason,
}

/// Result of scanning an archive for safe extraction.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtractScan {
    pub items: Vec<ScannedItem>,
    pub skipped: Vec<ExtractSkipped>,
}

/// Fatal extraction-scan error that must stop planning before any write occurs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ExtractError {
    Changed,
    Truncated { limit: usize },
    OverBudget { limit: u64 },
    Encrypted { name: String },
    NotAnArchive,
    UnsupportedMethod,
    Damaged(String),
    Cancelled,
    Fs(FsError),
}

struct WalkCtx<'a> {
    archive_path: &'a Path,
    index: &'a ArchiveIndex,
    zip_symlinks: &'a HashSet<usize>,
    limits: ExtractLimits,
    cancel: &'a CancelToken,
    total_bytes: u64,
    skipped: Vec<ExtractSkipped>,
}

impl ArchiveFs {
    /// Scans `archive_root` under default safety limits, verifying `expected` stamp when given.
    pub fn scan_extract(
        &self,
        archive_root: &Location,
        expected: Option<FileStamp>,
        cancel: &CancelToken,
    ) -> Result<ExtractScan, ExtractError> {
        self.scan_extract_with_limits(archive_root, expected, ExtractLimits::default(), cancel)
    }

    /// Scans `archive_root` under explicit `limits`, verifying `expected` stamp when given.
    pub fn scan_extract_with_limits(
        &self,
        archive_root: &Location,
        expected: Option<FileStamp>,
        limits: ExtractLimits,
        cancel: &CancelToken,
    ) -> Result<ExtractScan, ExtractError> {
        let found = self.parse(archive_root).map_err(ExtractError::Fs)?;
        if !found.inner.is_empty() {
            return Err(ExtractError::Fs(super::errors::name_invalid(archive_root)));
        }
        let index = match self.load(&found.archive, archive_root, cancel) {
            Ok(index) => index,
            Err(error) => return Err(self.classify_load_error(archive_root, error)),
        };
        if cancel.is_cancelled() {
            return Err(ExtractError::Cancelled);
        }
        verify_stamp(self, archive_root, &index, expected)?;
        check_index_safety(self, archive_root, &index, limits)?;

        let zip_symlinks = index.zip_symlinks();
        let mut ctx = WalkCtx {
            archive_path: &found.archive,
            index: &index,
            zip_symlinks: &zip_symlinks,
            limits,
            cancel,
            total_bytes: 0,
            skipped: collect_unsafe(&index),
        };
        let items = walk_folder(&mut ctx, b"", 0)?;
        Ok(ExtractScan {
            items,
            skipped: ctx.skipped,
        })
    }

    fn classify_load_error(&self, location: &Location, error: FsError) -> ExtractError {
        if error.kind == FsErrorKind::Cancelled {
            return ExtractError::Cancelled;
        }
        match self.last_problem(location) {
            Some(ArchiveProblem::Encrypted { name }) => ExtractError::Encrypted { name },
            Some(ArchiveProblem::NotAnArchive) => ExtractError::NotAnArchive,
            Some(ArchiveProblem::Changed) => ExtractError::Changed,
            Some(ArchiveProblem::Damaged { detail })
                if detail == super::super::UNSUPPORTED_METHOD =>
            {
                ExtractError::UnsupportedMethod
            }
            Some(ArchiveProblem::Damaged { detail }) => ExtractError::Damaged(detail),
            _ => ExtractError::Fs(error),
        }
    }
}

fn verify_stamp(
    archive: &ArchiveFs,
    archive_root: &Location,
    index: &ArchiveIndex,
    expected: Option<FileStamp>,
) -> Result<(), ExtractError> {
    let Some(expected) = expected else {
        return Ok(());
    };
    let actual_ms = state_ms(index);
    let size_matches = index.state.size == expected.size;
    let time_matches = expected.modified_ms.is_none() || actual_ms == expected.modified_ms;
    if !size_matches || !time_matches {
        archive.record(archive_root, ArchiveProblem::Changed);
        return Err(ExtractError::Changed);
    }
    Ok(())
}

fn check_index_safety(
    archive: &ArchiveFs,
    archive_root: &Location,
    index: &ArchiveIndex,
    limits: ExtractLimits,
) -> Result<(), ExtractError> {
    if index.truncated || index.entries().len() > limits.max_entries {
        archive.record(
            archive_root,
            ArchiveProblem::Truncated {
                limit: limits.max_entries,
            },
        );
        return Err(ExtractError::Truncated {
            limit: limits.max_entries,
        });
    }
    if let Some(encrypted) = index.entries().iter().find(|entry| entry.is_encrypted) {
        archive.record(
            archive_root,
            ArchiveProblem::Encrypted {
                name: encrypted.name.clone(),
            },
        );
        return Err(ExtractError::Encrypted {
            name: encrypted.name.clone(),
        });
    }
    Ok(())
}

fn collect_unsafe(index: &ArchiveIndex) -> Vec<ExtractSkipped> {
    index
        .unsafe_entries()
        .iter()
        .filter_map(|(name, _)| {
            let reason = index::unsafe_reason(name)?;
            Some(ExtractSkipped {
                name: name.clone(),
                reason: ExtractSkipReason::Unsafe(reason),
            })
        })
        .collect()
}

fn walk_folder(
    ctx: &mut WalkCtx<'_>,
    inner: &[u8],
    depth: u32,
) -> Result<Vec<ScannedItem>, ExtractError> {
    if ctx.cancel.is_cancelled() {
        return Err(ExtractError::Cancelled);
    }
    let mut out = Vec::new();
    for child in ctx.index.safe_children(inner) {
        if ctx.cancel.is_cancelled() {
            return Err(ExtractError::Cancelled);
        }
        let path_bytes = join_inner(inner, &child.name);
        let display = String::from_utf8_lossy(&path_bytes).into_owned();
        if let Some(kind) = special_kind(ctx, &path_bytes, child.special) {
            ctx.skipped.push(ExtractSkipped {
                name: display,
                reason: ExtractSkipReason::Special(kind),
            });
            continue;
        }
        if child.kind == EntryKind::Folder {
            push_folder(
                ctx,
                (&path_bytes, &display, depth, child.modified_ms),
                &mut out,
            )?;
        } else {
            push_file(
                ctx,
                (&display, depth, child.size, child.modified_ms),
                &mut out,
            )?;
        }
    }
    Ok(out)
}

fn push_folder(
    ctx: &mut WalkCtx<'_>,
    (path_bytes, display, depth, modified_ms): (&[u8], &str, u32, Option<i64>),
    out: &mut Vec<ScannedItem>,
) -> Result<(), ExtractError> {
    let children = walk_folder(ctx, path_bytes, depth + 1)?;
    let explicit = ctx
        .index
        .lookup(path_bytes)
        .is_some_and(|entry| entry.kind.is_folder());
    if !explicit && children.is_empty() {
        return Ok(());
    }
    let loc = location::location(ctx.archive_path, display)
        .map_err(|_| ExtractError::Fs(FsError::new(FsErrorKind::NameInvalid)))?;
    out.push(ScannedItem {
        location: loc,
        depth,
        kind: ItemKind::Folder,
        size: 0,
        modified_ms,
    });
    out.extend(children);
    Ok(())
}

fn push_file(
    ctx: &mut WalkCtx<'_>,
    (display, depth, size, modified_ms): (&str, u32, u64, Option<i64>),
    out: &mut Vec<ScannedItem>,
) -> Result<(), ExtractError> {
    let next_total = ctx
        .total_bytes
        .checked_add(size)
        .filter(|total| *total <= ctx.limits.max_bytes)
        .ok_or(ExtractError::OverBudget {
            limit: ctx.limits.max_bytes,
        })?;
    ctx.total_bytes = next_total;
    let loc = location::location(ctx.archive_path, display)
        .map_err(|_| ExtractError::Fs(FsError::new(FsErrorKind::NameInvalid)))?;
    out.push(ScannedItem {
        location: loc,
        depth,
        kind: ItemKind::File,
        size,
        modified_ms,
    });
    Ok(())
}

fn special_kind(
    ctx: &WalkCtx<'_>,
    path_bytes: &[u8],
    listed_special: Option<ArchiveKind>,
) -> Option<ArchiveKind> {
    if let Some(kind) = listed_special {
        return Some(kind);
    }
    let (entry_index, entry) = ctx.index.lookup_with_index(path_bytes)?;
    if entry.kind.is_special() {
        return Some(entry.kind);
    }
    ctx.zip_symlinks
        .contains(&entry_index)
        .then_some(ArchiveKind::Symlink)
}

fn join_inner(parent: &[u8], name: &[u8]) -> Vec<u8> {
    if parent.is_empty() {
        return name.to_vec();
    }
    let mut joined = Vec::with_capacity(parent.len() + 1 + name.len());
    joined.extend_from_slice(parent);
    joined.push(b'/');
    joined.extend_from_slice(name);
    joined
}
