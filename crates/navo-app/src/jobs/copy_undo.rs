//! Durable per-step `FileStamp` records for additive `OpKind::Copy` undo (`Compress to ZIP…`,
//! `Extract…`, and non-overwriting Copy/Paste). Stored in `job_step.detail` after completion so
//! `undo` rows stay empty and externally modified/replaced files are never deleted on `Ctrl+Z`.

use navo_core::retention::{COPY_RETAINED_KIND, RetainedWritePlan};
use navo_core::{FsError, FsErrorKind, OpKind, OperationPlan, Step};
use navo_fs::{EntryKind, FileStamp, PlacedFile, ProviderOps};
use navo_store::{JobId, StepState, UnfinishedJob};
use serde::{Deserialize, Serialize};

use super::{SharedJournal, lock};

const VERSION: u8 = 1;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct CopyUndoRecord {
    copy_undo: u8,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    size: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    modified_ms: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    folder: Option<bool>,
}

impl CopyUndoRecord {
    fn file(stamp: FileStamp) -> Option<Self> {
        Some(Self {
            copy_undo: VERSION,
            size: Some(stamp.size),
            modified_ms: Some(stamp.modified_ms?),
            folder: None,
        })
    }

    fn folder() -> Self {
        Self {
            copy_undo: VERSION,
            size: None,
            modified_ms: None,
            folder: Some(true),
        }
    }

    fn is_valid(&self) -> bool {
        if self.copy_undo != VERSION {
            return false;
        }
        let is_file = self.folder.is_none() && self.size.is_some() && self.modified_ms.is_some();
        let is_folder =
            self.folder == Some(true) && self.size.is_none() && self.modified_ms.is_none();
        is_file || is_folder
    }

    fn stamp(&self) -> Option<FileStamp> {
        if self.copy_undo != VERSION || self.folder.is_some() {
            return None;
        }
        Some(FileStamp {
            size: self.size?,
            modified_ms: Some(self.modified_ms?),
        })
    }
}

/// Decodes either a plain `OperationPlan` or the inner plan of a `RetainedWritePlan`.
pub(crate) fn decode_plan(bytes: &[u8]) -> Result<OperationPlan, String> {
    match serde_json::from_slice::<OperationPlan>(bytes) {
        Ok(plan) => Ok(plan),
        Err(first) => serde_json::from_slice::<RetainedWritePlan>(bytes)
            .map(|retained| retained.plan().clone())
            .map_err(|_| first.to_string()),
    }
}

/// Records durable per-step `FileStamp` / folder markers on a finished non-overwriting copy job
/// so `Ctrl+Z` can undo it safely without deleting externally modified files or touching vault rows.
pub(super) fn record_finished(
    journal: &SharedJournal,
    job_id: JobId,
    placed: &[PlacedFile],
    ops: &dyn ProviderOps,
) {
    let Ok((_, job)) = lock(journal).read_job(job_id) else {
        return;
    };
    if lock(journal)
        .retained_paths(job_id)
        .is_ok_and(|paths| !paths.is_empty())
    {
        return;
    }
    let Ok(plan) = decode_plan(&job.plan) else {
        return;
    };
    if plan.kind != OpKind::Copy {
        return;
    }
    let mut records = Vec::new();
    for step in job.steps.iter().filter(|s| s.state == StepState::Done) {
        let Some(planned) = usize::try_from(step.seq)
            .ok()
            .and_then(|at| plan.steps.get(at))
        else {
            return;
        };
        let record = match planned {
            Step::CopyFile { target, .. } => {
                let stamp = placed
                    .iter()
                    .rev()
                    .find(|file| file.target.same_place(target))
                    .map(|file| file.stamp)
                    .or_else(|| metadata_stamp(ops, target));
                let Some(record) = stamp.and_then(CopyUndoRecord::file) else {
                    return;
                };
                record
            }
            Step::MakeFolder { .. } => CopyUndoRecord::folder(),
            _ => return,
        };
        let Ok(bytes) = serde_json::to_vec(&record) else {
            return;
        };
        records.push((step.seq, bytes));
    }
    if records.is_empty() {
        return;
    }
    let mut guard = lock(journal);
    for (seq, bytes) in records {
        if guard
            .mark_step(job_id, seq, StepState::Done, Some(&bytes))
            .is_err()
        {
            return;
        }
    }
}

fn metadata_stamp(ops: &dyn ProviderOps, target: &navo_core::Location) -> Option<FileStamp> {
    let entry = ops.metadata(target).ok()?;
    if entry.kind != EntryKind::File {
        return None;
    }
    Some(FileStamp {
        size: entry.size,
        modified_ms: Some(entry.modified_ms?),
    })
}

/// Reads the `FileStamp` from a copy-undo step detail; returns `Ok(None)` for non-copy-undo details
/// so callers can fall back to `identity::read_stamp`.
pub(super) fn read_stamp(
    journal: &SharedJournal,
    job: JobId,
    seq: u32,
) -> Result<Option<FileStamp>, FsError> {
    let Some(bytes) = lock(journal)
        .step_detail(job, seq)
        .map_err(|_| FsError::new(FsErrorKind::Unknown))?
    else {
        return Ok(None);
    };
    if bytes == b"undone" {
        return Ok(None);
    }
    let Ok(record) = serde_json::from_slice::<CopyUndoRecord>(&bytes) else {
        return Ok(None);
    };
    Ok(record.stamp())
}

pub(super) fn is_valid(bytes: &[u8]) -> bool {
    serde_json::from_slice::<CopyUndoRecord>(bytes).is_ok_and(|record| record.is_valid())
}

pub(super) fn is_copy_undo_job(job: &UnfinishedJob) -> bool {
    if job.kind != "copy" && job.kind != COPY_RETAINED_KIND {
        return false;
    }
    if !decode_plan(&job.plan).is_ok_and(|plan| plan.kind == OpKind::Copy) {
        return false;
    }
    job.steps.iter().any(|step| {
        step.detail
            .as_deref()
            .is_some_and(|bytes| bytes == b"undone" || is_valid(bytes))
    })
}

pub(super) fn placed_files(plan: &OperationPlan, job: &UnfinishedJob) -> Vec<PlacedFile> {
    if plan.kind != OpKind::Copy {
        return Vec::new();
    }
    job.steps
        .iter()
        .filter_map(|step| {
            let bytes = step.detail.as_deref()?;
            if bytes == b"undone" {
                return None;
            }
            let stamp = serde_json::from_slice::<CopyUndoRecord>(bytes)
                .ok()?
                .stamp()?;
            let Step::CopyFile { target, .. } = plan.steps.get(usize::try_from(step.seq).ok()?)?
            else {
                return None;
            };
            Some(PlacedFile {
                target: target.clone(),
                stamp,
                source: None,
            })
        })
        .collect()
}
