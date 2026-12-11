use super::super::{SharedJournal, copy_undo, held, identity, lock};
use navo_core::{FsError, FsErrorKind, Location, OpKind};
use navo_fs::{
    CancelToken, FileIdentity, FileStamp, HeldFile, JobContext, JobLog, JobOutcome, Journaled,
    KeptCopy, ProviderOps, StepOutcome, clean_up, roll_back, unmarked_removals,
};
use navo_store::{JobId, JobState, JournalError, StepState, UnfinishedJob};

struct Recovery<'a> {
    journal: &'a SharedJournal,
    job: JobId,
    kept_beside: u32,
    plain_moves: Vec<u32>,
    refused: u32,
    kept: Vec<Location>,
}

impl JobLog for Recovery<'_> {
    fn rename_identity(&self, seq: u32) -> Result<Option<FileIdentity>, FsError> {
        identity::read(self.journal, self.job, seq)
    }

    fn rename_stamp(&self, seq: u32) -> Result<Option<FileStamp>, FsError> {
        identity::read_stamp(self.journal, self.job, seq)
    }

    fn step(&mut self, _: u32, _: StepOutcome) -> Result<(), FsError> {
        Ok(())
    }

    fn undone(&mut self, seq: u32, outcome: StepOutcome) -> Result<(), FsError> {
        if outcome == StepOutcome::Failed {
            return Ok(());
        }
        if outcome == StepOutcome::Skipped && self.plain_moves.contains(&seq) {
            self.refused += 1;
            return Ok(());
        }
        lock(self.journal)
            .mark_undone(self.job, seq)
            .map_err(|_| FsError::new(FsErrorKind::Unknown))
    }

    fn journal_held(&mut self, _: &HeldFile) -> Result<bool, FsError> {
        Ok(false)
    }

    fn kept_beside(&mut self, _: &HeldFile, _: &Location) {
        self.kept_beside += 1;
    }

    fn kept_copy(&mut self, kept: &KeptCopy) {
        self.kept.push(kept.location.clone());
    }
}

fn left_to_undo(job: &UnfinishedJob) -> Vec<u32> {
    job.steps
        .iter()
        .filter(|step| step.state == StepState::Done && !step.is_undone())
        .map(|step| step.seq)
        .collect()
}

/// Rolls back an unfinished job; also returns the move copies the rollback kept at their targets.
pub(super) fn undo(
    journal: &SharedJournal,
    job: &UnfinishedJob,
    ops: &dyn ProviderOps,
    experimental: bool,
) -> Result<(JobState, Vec<Location>), JournalError> {
    let held = held::held_of(journal, job.id)?;
    let (state, kept) = roll_back_job(journal, job, &held, (ops, experimental));
    let state = match state {
        JobState::RolledBack if held.unreadable > 0 => JobState::RestorePending,
        other => other,
    };
    Ok((state, kept))
}

fn roll_back_job(
    journal: &SharedJournal,
    job: &UnfinishedJob,
    held: &held::Held,
    (ops, experimental): (&dyn ProviderOps, bool),
) -> (JobState, Vec<Location>) {
    let Ok(plan) = copy_undo::decode_plan(&job.plan) else {
        return (unrestored(&held.files, false), Vec::new());
    };
    let renames = plan.kind == OpKind::Rename || super::moves::has_plain_moves(&plan);
    if experimental && navo_fs::check_mutation(&plan, ops, &CancelToken::new()).is_err() {
        return (JobState::RestorePending, Vec::new());
    }
    let mut done = left_to_undo(job);
    let _ = clean_up(&plan, &done, ops);
    let mut log = Recovery {
        journal,
        job: job.id,
        kept_beside: 0,
        plain_moves: super::moves::plain_moves(&plan, &held.files),
        refused: 0,
        kept: Vec::new(),
    };
    let settled = super::moves::settle_pending((&plan, job), &held.files, (&log, ops));
    done.extend(&settled.completed);
    done.sort_unstable();
    let unmarked = unmarked_removals(&plan, pending_steps(job));
    let mut placed = held.placed.clone();
    placed.extend(copy_undo::placed_files(&plan, job));
    let outcome = roll_back(
        &Journaled {
            plan: &plan,
            done: &done,
            held: &held.files,
            placed: &placed,
            held_unreadable: held.unreadable > 0,
            unsure: unsure_step(plan.kind, job),
            unmarked_removals: Some(unmarked),
        },
        &mut JobContext {
            ops,
            log: &mut log,
            cancel: &CancelToken::new(),
            progress: &mut |_| {},
        },
    );
    if log.kept_beside > 0 {
        tracing::warn!(
            job = job.id.0,
            files = log.kept_beside,
            "old files restored beside newer ones as \"(before copy)\""
        );
    }
    let state = match outcome {
        JobOutcome::Done if settled.unresolved == 0 && log.refused == 0 => JobState::RolledBack,
        JobOutcome::Done => JobState::RestorePending,
        JobOutcome::Cancelled | JobOutcome::Failed { .. } | JobOutcome::Kept { .. } => {
            unrestored(&held.files, renames)
        }
    };
    (state, log.kept)
}

/// The steps whose journal row is still pending: they had not finished when the job stopped.
fn pending_steps(job: &UnfinishedJob) -> impl Iterator<Item = u32> + '_ {
    job.steps
        .iter()
        .filter(|step| step.state == StepState::Pending)
        .map(|step| step.seq)
}

fn unsure_step(kind: OpKind, job: &UnfinishedJob) -> Option<u32> {
    let step = job
        .steps
        .iter()
        .find(|step| step.state != StepState::Done)?;
    match kind {
        OpKind::Rename => Some(step.seq),
        OpKind::Link if step.state == StepState::Pending => Some(step.seq),
        _ => None,
    }
}

fn unrestored(held: &[HeldFile], renames: bool) -> JobState {
    if held.is_empty() && !renames {
        JobState::Failed
    } else {
        JobState::RestorePending
    }
}
