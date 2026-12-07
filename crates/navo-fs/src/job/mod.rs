mod aside;
mod copy;
mod done_set;
mod git_pause;
mod hold;
mod link;
mod live;
mod marks;
mod moved;
mod parallel;
mod plan_targets;
mod pool;
mod remove;
mod rename;
mod restore;
mod retry;
mod rollback_lookup;
mod run;
mod source;
mod stream;
mod temporary;
mod throttle;
mod undo;
mod verify;
mod workers;
mod write_file;

use navo_core::{FsError, FsErrorKind, Location, OpKind, OperationPlan};

use crate::{CancelToken, FileIdentity, ProviderOps};
use done_set::DoneSet;

pub use aside::HELD_PREFIX;
pub(crate) use live::{Running, is_running_temporary};
pub use moved::{PreparedMove, recorded_proof, settle_prepared_move, undo_move};
pub use rename::{RenameOutcome, is_temporary as is_rename_temporary};
pub use rollback_lookup::PlaceIndex;
pub use source::{SourceContent, SourceIdentity, SourceMetadata, SourceOps, Sources, TempCreated};
pub use verify::{VerifyCount, VerifyMode};
pub use workers::{CopyMode, WorkerCounts, copy_workers, job_workers};

pub use navo_core::TEMP_SUFFIX;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StepOutcome {
    Done,
    Skipped,
    Failed,
}

/// Why a move left a source file or folder in place after its copy landed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KeptReason {
    /// The source changed after, or while, its copy read it.
    Changed,
    /// The source's volume keeps nothing that tells the copied file from a replacement.
    Unconfirmed,
    /// The job resumed after the copy, so this run holds no proof of what the copy read.
    Resumed,
    /// Removing the source failed for another reason, such as a folder that is no longer empty.
    NotRemoved(FsError),
}

/// A move's source that stayed in place: its copy landed and the original was kept.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeptSource {
    pub seq: u32,
    pub location: Location,
    pub reason: KeptReason,
}

impl KeptSource {
    /// The file error that stands for this kept source where a single error is shown. A
    /// resumed source has no matching kind: it reads as `Unknown`, so it never blames the drive.
    #[must_use]
    pub fn error(&self) -> FsError {
        let kind = match &self.reason {
            KeptReason::Changed => FsErrorKind::ChangedOnDisk,
            KeptReason::Unconfirmed => FsErrorKind::IdentityUnavailable,
            KeptReason::Resumed => FsErrorKind::Unknown,
            KeptReason::NotRemoved(error) => return error.clone(),
        };
        FsError {
            location: Some(self.location.clone()),
            ..FsError::new(kind)
        }
    }
}

/// A move's copy that a rollback left at its target: the source path does not prove it still
/// holds the file the copy read, so the copy may be the only one, or a duplicate of the source.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeptCopy {
    pub seq: u32,
    pub location: Location,
}

/// One file a job kept in place where it meant to remove it; the jobs panel lists each one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KeptFile {
    Source(KeptSource),
    Copy(KeptCopy),
}

impl KeptFile {
    /// The file error that stands for this kept file where a single error is shown. A kept copy
    /// reads as `Unknown` at its target: its source may be the original, so nothing is blamed.
    #[must_use]
    pub fn error(&self) -> FsError {
        match self {
            Self::Source(kept) => kept.error(),
            Self::Copy(kept) => FsError {
                location: Some(kept.location.clone()),
                ..FsError::new(FsErrorKind::Unknown)
            },
        }
    }
}

/// The result of undoing a Save plan: its steps and how many done steps had no held old file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SaveUndo {
    pub outcome: StepOutcome,
    pub missing: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FileStamp {
    pub size: u64,
    pub modified_ms: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HeldFile {
    pub original: Location,
    pub held: Location,
    pub placed: Option<FileStamp>,
    pub volume: Option<u64>,
    pub placed_hash: Option<[u8; 32]>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlacedFile {
    pub target: Location,
    pub stamp: FileStamp,
    /// A move's source as its copy read it: a rollback removes the copy only while the source
    /// path still holds that file. `None` for plain copies and for rows from older builds.
    pub source: Option<crate::CopiedSource>,
}

pub trait JobLog {
    fn preserve_overwrites(&self) -> bool {
        false
    }
    fn temporary_namespace(&self) -> Option<String> {
        None
    }
    fn prepare_temporary(
        &mut self,
        _proof: &navo_core::retention::CopyTemporary,
    ) -> Result<(), FsError> {
        Err(FsError::new(navo_core::FsErrorKind::NotSupportedYet))
    }
    fn created_temporary(
        &mut self,
        _created: (u32, FileIdentity),
        _ops: &dyn ProviderOps,
    ) -> Result<(), FsError> {
        Err(FsError::new(navo_core::FsErrorKind::NotSupportedYet))
    }
    fn retire_temporary(&mut self, _seq: u32, _ops: &dyn ProviderOps) -> Result<(), FsError> {
        Err(FsError::new(navo_core::FsErrorKind::NotSupportedYet))
    }
    fn journal_proved_held(
        &mut self,
        _held: &HeldFile,
        _proof: &navo_core::retention::OverwriteProof,
    ) -> Result<bool, FsError> {
        Err(FsError::new(navo_core::FsErrorKind::NotSupportedYet))
    }
    fn prepare_rename(&mut self, _seq: u32, _identity: FileIdentity) -> Result<(), FsError> {
        Ok(())
    }
    fn rename_identity(&self, _seq: u32) -> Result<Option<FileIdentity>, FsError> {
        Ok(None)
    }
    fn prepare_move(&mut self, seq: u32, proof: crate::MoveProof) -> Result<(), FsError> {
        self.prepare_rename(seq, proof.identity())
    }
    fn rename_stamp(&self, _seq: u32) -> Result<Option<FileStamp>, FsError> {
        Ok(None)
    }
    fn step(&mut self, seq: u32, outcome: StepOutcome) -> Result<(), FsError>;
    fn steps(&mut self, marks: &[(u32, StepOutcome)]) -> Result<(), FsError> {
        marks
            .iter()
            .try_for_each(|&(seq, outcome)| self.step(seq, outcome))
    }
    fn undone(&mut self, seq: u32, outcome: StepOutcome) -> Result<(), FsError>;

    /// Restores the old files of a Save plan; `None` when this log cannot undo saves.
    fn undo_save(
        &mut self,
        _plan: &OperationPlan,
        _done: &[u32],
        _ops: &dyn ProviderOps,
        _cancel: &CancelToken,
    ) -> Option<Result<SaveUndo, FsError>> {
        None
    }

    fn journal_held(&mut self, held: &HeldFile) -> Result<bool, FsError>;
    fn journal_placed(&mut self, _placed: &PlacedFile) -> Result<(), FsError> {
        Ok(())
    }
    fn kept_beside(&mut self, _held: &HeldFile, _beside: &Location) {}
    /// Reports a move's source kept in place, as soon as it is kept: the move goes on and ends
    /// `JobOutcome::Kept`, or `Failed`/`Cancelled` when something later stops it, so a log that
    /// shows kept sources collects them here rather than from the outcome.
    fn kept_source(&mut self, _kept: &KeptSource) {}
    /// Reports a move's copy that a rollback kept at its target, as soon as it is kept.
    fn kept_copy(&mut self, _kept: &KeptCopy) {}
    fn held_stranded(&mut self, _held: &HeldFile) {}
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Progress {
    pub bytes_done: u64,
    pub bytes_total: u64,
    pub files_done: u64,
    pub files_total: u64,
    pub current: Option<Location>,
    pub paused: bool,
}

impl Progress {
    pub(super) fn adjust_total(&mut self, previous: u64, actual: u64) {
        self.bytes_total = self
            .bytes_total
            .saturating_sub(previous)
            .saturating_add(actual);
    }

    pub fn start(plan: &OperationPlan) -> Self {
        Self {
            bytes_done: 0,
            bytes_total: moved_bytes(plan),
            files_done: 0,
            files_total: progress_files(plan),
            current: None,
            paused: false,
        }
    }

    pub fn finished(plan: &OperationPlan) -> Self {
        let start = Self::start(plan);
        Self {
            bytes_done: start.bytes_total,
            files_done: start.files_total,
            ..start
        }
    }
}

/// The files a plan's progress counts: every step of a recycle or delete, else the file total.
fn progress_files(plan: &OperationPlan) -> u64 {
    if plan.kind == OpKind::Recycle {
        return u64::try_from(plan.steps.len()).unwrap_or(u64::MAX);
    }
    if plan.kind == OpKind::Delete {
        return plan.steps.iter().fold(0u64, |sum, step| {
            sum.saturating_add(run::counted(plan.kind, step).1)
        });
    }
    plan.totals.files
}

/// The bytes a plan's progress counts, summed over its steps.
fn moved_bytes(plan: &OperationPlan) -> u64 {
    plan.steps.iter().fold(0u64, |sum, step| {
        sum.saturating_add(run::counted(plan.kind, step).0)
    })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum JobOutcome {
    Done,
    Cancelled,
    Failed {
        seq: u32,
        error: FsError,
    },
    /// Every step ran, but a move kept these sources in place: it completed with problems.
    Kept {
        sources: Vec<KeptSource>,
    },
}

pub struct JobContext<'a> {
    pub ops: &'a dyn ProviderOps,
    pub log: &'a mut dyn JobLog,
    pub cancel: &'a CancelToken,
    pub progress: &'a mut dyn FnMut(&Progress),
}

#[must_use]
pub fn run_job(plan: &OperationPlan, done: &[u32], ctx: &mut JobContext<'_>) -> JobOutcome {
    run::run(plan, done, ctx)
}

#[must_use]
pub fn run_job_parallel(
    plan: &OperationPlan,
    done: &[u32],
    ctx: &mut JobContext<'_>,
    workers: usize,
) -> JobOutcome {
    if workers <= 1 || plan.kind == OpKind::Rename {
        return run::run(plan, done, ctx);
    }
    parallel::run(plan, done, ctx, workers)
}

/// Runs a plan whose copies may read from the providers in `sources`.
#[must_use]
pub fn run_job_with_sources(
    plan: &OperationPlan,
    done: &[u32],
    ctx: &mut JobContext<'_>,
    sources: &Sources,
) -> JobOutcome {
    run::run_with(
        (plan, Inputs::of(Some(sources), None)),
        &DoneSet::of_plan(plan, done),
        ctx,
    )
}

/// Parallel form of [`run_job_with_sources`].
#[must_use]
pub fn run_job_parallel_with_sources(
    (plan, sources): (&OperationPlan, &Sources),
    done: &[u32],
    ctx: &mut JobContext<'_>,
    workers: usize,
) -> JobOutcome {
    let done = &DoneSet::of_plan(plan, done);
    if workers <= 1 || plan.kind == OpKind::Rename {
        return run::run_with((plan, Inputs::of(Some(sources), None)), done, ctx);
    }
    parallel::run_with((plan, Inputs::of(Some(sources), None)), done, ctx, workers)
}

/// How [`run_job_with`] runs a plan: worker threads, source providers, the verify counter and
/// the speed cap in bytes per second (`None` copies at full speed).
pub struct JobOptions<'s> {
    pub workers: usize,
    pub sources: Option<&'s Sources>,
    pub verify: Option<&'s VerifyCount>,
    pub speed_cap: Option<std::num::NonZeroU64>,
}

/// What a job reads beside its plan: source providers, the verify counter and the speed cap.
#[derive(Clone, Copy, Default)]
struct Inputs<'s> {
    sources: Option<&'s Sources>,
    verify: Option<&'s VerifyCount>,
    throttle: Option<&'s throttle::Throttle>,
}

impl<'s> Inputs<'s> {
    /// Inputs with `sources` and `verify` and no speed cap.
    fn of(sources: Option<&'s Sources>, verify: Option<&'s VerifyCount>) -> Self {
        Self {
            sources,
            verify,
            throttle: None,
        }
    }
}

/// Runs a plan with `options`: step by step for one worker or a rename, else on a worker pool.
#[must_use]
pub fn run_job_with(
    plan: &OperationPlan,
    done: &[u32],
    ctx: &mut JobContext<'_>,
    options: JobOptions<'_>,
) -> JobOutcome {
    let done = &DoneSet::of_plan(plan, done);
    let throttle = options.speed_cap.map(throttle::Throttle::new);
    let input = (
        plan,
        Inputs {
            throttle: throttle.as_ref(),
            ..Inputs::of(options.sources, options.verify)
        },
    );
    if options.workers <= 1 || plan.kind == OpKind::Rename {
        return run::run_with(input, done, ctx);
    }
    parallel::run_with(input, done, ctx, options.workers)
}

#[must_use]
pub fn run_rename(plan: &OperationPlan, ctx: &mut JobContext<'_>) -> RenameOutcome {
    rename::run_rename(plan, ctx)
}

pub struct Journaled<'a> {
    pub plan: &'a OperationPlan,
    pub done: &'a [u32],
    pub held: &'a [HeldFile],
    pub placed: &'a [PlacedFile],
    pub held_unreadable: bool,
    pub unsure: Option<u32>,
    /// The seqs whose removal may have run without its done row, from [`unmarked_removals`];
    /// `None` when unknown, so every move copy under a no-ID proof compares bytes (D165).
    pub unmarked_removals: Option<std::ops::Range<u32>>,
}

#[must_use]
pub fn roll_back(job: &Journaled<'_>, ctx: &mut JobContext<'_>) -> JobOutcome {
    undo::roll_back(job, ctx)
}

/// Undoes a finished save: restores the held old file only while the target is the exact placed file.
pub fn undo_write(held: &HeldFile, ctx: &mut JobContext<'_>) -> Result<StepOutcome, FsError> {
    aside::undo_write(held, ctx)
}

/// The seqs of `plan` whose removal may have run without its done row, given the steps whose
/// journal row is still pending; worked out once per rollback for [`Journaled`] (D165).
pub fn unmarked_removals(
    plan: &OperationPlan,
    pending: impl IntoIterator<Item = u32>,
) -> std::ops::Range<u32> {
    undo::unmarked_removals(plan, pending)
}

pub fn release_held(held: &[HeldFile], ops: &dyn ProviderOps) -> Result<(), FsError> {
    restore::release(held, ops)
}

pub fn clean_up(plan: &OperationPlan, done: &[u32], ops: &dyn ProviderOps) -> Result<u32, FsError> {
    undo::clean_up(plan, done, ops)
}

#[cfg(test)]
mod tests;
