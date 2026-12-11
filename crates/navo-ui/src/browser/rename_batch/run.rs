use std::collections::HashSet;

use navo_core::{FsError, FsErrorKind, Location, OpKind, OperationPlan, Step};
use navo_fs::{
    HeldFile, JobContext, JobLog, JobOutcome, Journaled, PlacedFile, Progress, ProviderOps,
    RenameOutcome, StepOutcome, is_rename_temporary, roll_back, run_rename, undo_move,
};

use super::hooks::{RenameReport, is_item};

pub(in crate::browser) fn run_batch(
    plan: &OperationPlan,
    ctx: &mut JobContext<'_>,
) -> (JobOutcome, RenameReport) {
    match run_rename(plan, ctx) {
        RenameOutcome::Done => (JobOutcome::Done, RenameReport::default()),
        RenameOutcome::Cancelled => (JobOutcome::Cancelled, RenameReport::default()),
        RenameOutcome::PutBack { seq, error } => {
            (JobOutcome::Failed { seq, error }, RenameReport::default())
        }
        RenameOutcome::Stuck {
            error,
            left,
            applied,
        } => {
            let seq = left.first().map_or(0, |first| seq_of(plan, first));
            let report = RenameReport {
                left,
                applied,
                skipped: 0,
                ..RenameReport::default()
            };
            (JobOutcome::Failed { seq, error }, report)
        }
    }
}

fn seq_of(plan: &OperationPlan, target: &Location) -> u32 {
    (0_u32..)
        .zip(&plan.steps)
        .find(|(_, step)| matches!(step, Step::Rename { target: at, .. } if at == target))
        .map_or(0, |(seq, _)| seq)
}

fn run_save_undo(
    plan: &OperationPlan,
    done: &[u32],
    ctx: &mut JobContext<'_>,
) -> (JobOutcome, RenameReport) {
    let (ops, cancel) = (ctx.ops, ctx.cancel);
    let log = &mut *ctx.log;
    let Some(result) = log.undo_save(plan, done, ops, cancel) else {
        return save_failed(plan, FsError::new(FsErrorKind::NotSupportedYet));
    };
    match result {
        Ok(done) => {
            let missing = usize::try_from(done.missing).unwrap_or(usize::MAX);
            if done.missing > 0 {
                let (outcome, mut report) = save_failed(plan, FsError::new(FsErrorKind::NotFound));
                report.missing = missing;
                return (outcome, report);
            }
            let report = RenameReport {
                missing,
                ..RenameReport::default()
            };
            (JobOutcome::Done, report)
        }
        Err(error) => save_failed(plan, error),
    }
}

fn save_failed(plan: &OperationPlan, error: FsError) -> (JobOutcome, RenameReport) {
    let seq = (0_u32..)
        .zip(&plan.steps)
        .find(|(_, step)| matches!(step, Step::WriteFile { .. }))
        .map_or(0, |(seq, _)| seq);
    (JobOutcome::Failed { seq, error }, RenameReport::default())
}

struct Counting<'a> {
    inner: &'a mut dyn JobLog,
    progress: &'a mut dyn FnMut(&Progress),
    state: Progress,
    plan: &'a OperationPlan,
    skipped: usize,
}

impl JobLog for Counting<'_> {
    fn rename_identity(&self, seq: u32) -> Result<Option<navo_fs::FileIdentity>, FsError> {
        self.inner.rename_identity(seq)
    }

    fn rename_stamp(&self, seq: u32) -> Result<Option<navo_fs::FileStamp>, FsError> {
        self.inner.rename_stamp(seq)
    }

    fn step(&mut self, seq: u32, outcome: StepOutcome) -> Result<(), FsError> {
        self.inner.step(seq, outcome)
    }

    fn undone(&mut self, seq: u32, outcome: StepOutcome) -> Result<(), FsError> {
        let result = self.inner.undone(seq, outcome);
        let step = usize::try_from(seq)
            .ok()
            .and_then(|at| self.plan.steps.get(at));
        if outcome == StepOutcome::Skipped && step.is_some_and(is_item) {
            self.skipped += 1;
        }
        if outcome == StepOutcome::Done
            && let Some(step) = step.filter(|step| is_item(step))
        {
            self.state.files_done += 1;
            if let Step::Rename { target, .. } | Step::CopyFile { target, .. } = step {
                self.state.current = Some(target.clone());
            }
            (self.progress)(&self.state);
        }
        result
    }

    fn journal_held(&mut self, held: &HeldFile) -> Result<bool, FsError> {
        self.inner.journal_held(held)
    }
}

fn run_copy_undo(
    plan: &OperationPlan,
    done: &[u32],
    ctx: &mut JobContext<'_>,
) -> (JobOutcome, RenameReport) {
    let mut placed = Vec::new();
    for &seq in done {
        let Some(Step::CopyFile { target, .. }) =
            usize::try_from(seq).ok().and_then(|at| plan.steps.get(at))
        else {
            continue;
        };
        match ctx.log.rename_stamp(seq) {
            Ok(Some(stamp)) => placed.push(PlacedFile {
                target: target.clone(),
                stamp,
                source: None,
            }),
            Ok(None) => {}
            Err(error) => {
                return (JobOutcome::Failed { seq, error }, RenameReport::default());
            }
        }
    }
    let JobContext {
        ops,
        log,
        cancel,
        progress,
    } = ctx;
    let mut counting = Counting {
        inner: &mut **log,
        progress: &mut **progress,
        state: Progress {
            bytes_done: 0,
            bytes_total: 0,
            files_done: 0,
            files_total: plan.totals.files,
            current: None,
            paused: false,
        },
        plan,
        skipped: 0,
    };
    let outcome = roll_back(
        &Journaled {
            plan,
            done,
            held: &[],
            placed: &placed,
            held_unreadable: false,
            unsure: None,
            unmarked_removals: None,
        },
        &mut JobContext {
            ops: *ops,
            log: &mut counting,
            cancel,
            progress: &mut |_| {},
        },
    );
    let report = RenameReport {
        skipped: counting.skipped,
        ..RenameReport::default()
    };
    (outcome, report)
}

pub fn run_undo(
    plan: &OperationPlan,
    done: &[u32],
    ctx: &mut JobContext<'_>,
) -> (JobOutcome, RenameReport) {
    if plan.kind == OpKind::Save {
        return run_save_undo(plan, done, ctx);
    }
    if plan.kind == OpKind::Copy {
        return run_copy_undo(plan, done, ctx);
    }
    let JobContext {
        ops, log, progress, ..
    } = ctx;
    let ops: &dyn ProviderOps = *ops;
    let mut counting = Counting {
        inner: &mut **log,
        progress: &mut **progress,
        state: Progress {
            bytes_done: 0,
            bytes_total: 0,
            files_done: 0,
            files_total: plan.totals.files,
            current: None,
            paused: false,
        },
        plan,
        skipped: 0,
    };
    let done: HashSet<u32> = done.iter().copied().collect();
    let mut skipped = 0;
    let mut first = None;
    let steps: Vec<(u32, &Step)> = (0_u32..).zip(&plan.steps).collect();
    for &(seq, step) in steps.iter().rev() {
        if !matches!(step, Step::Rename { .. }) || !done.contains(&seq) {
            continue;
        }
        let result = undo_step(ops, &counting, (seq, step));
        if matches!(result, Ok(StepOutcome::Skipped)) {
            skipped += usize::from(is_item(step));
        }
        first = logged(seq, result, &mut counting);
        if first.is_some() {
            break;
        }
    }
    let (left, unsure) = left_under_temporary_names(plan, ops);
    let report = RenameReport {
        left,
        skipped,
        ..RenameReport::default()
    };
    let outcome = first.or(unsure).unwrap_or(JobOutcome::Done);
    (outcome, report)
}

fn undo_step(
    ops: &dyn ProviderOps,
    log: &Counting<'_>,
    (seq, step): (u32, &Step),
) -> Result<StepOutcome, FsError> {
    let Step::Rename { source, target } = step else {
        return Ok(StepOutcome::Skipped);
    };
    if log.plan.kind == OpKind::Move {
        return undo_move(ops, log, (seq, step));
    }
    if still_undoable(ops, log, (seq, source, target))? {
        ops.rename(target, source).map(|()| StepOutcome::Done)
    } else {
        Ok(StepOutcome::Skipped)
    }
}

fn logged(
    seq: u32,
    result: Result<StepOutcome, FsError>,
    log: &mut dyn JobLog,
) -> Option<JobOutcome> {
    let written = match result {
        Ok(outcome) => log.undone(seq, outcome),
        Err(error) => {
            let _ = log.undone(seq, StepOutcome::Failed);
            Err(error)
        }
    };
    written.err().map(|error| JobOutcome::Failed { seq, error })
}

fn is_there(ops: &dyn ProviderOps, location: &Location) -> Result<bool, FsError> {
    match ops.metadata(location) {
        Ok(_) => Ok(true),
        Err(error) if error.kind == FsErrorKind::NotFound => Ok(false),
        Err(error) => Err(error),
    }
}

fn still_undoable(
    ops: &dyn ProviderOps,
    log: &Counting<'_>,
    (seq, source, target): (u32, &Location, &Location),
) -> Result<bool, FsError> {
    if !is_there(ops, target)? {
        return Ok(false);
    }
    let identity = log.rename_identity(seq)?;
    let matches = ops.matches_identity(target, identity)?;
    if !matches
        && identity.is_some_and(|identity| identity.kind == navo_fs::FileIdentityKind::WindowsIndex)
    {
        return Err(FsError {
            location: Some(target.clone()),
            ..FsError::new(FsErrorKind::IdentityUnavailable)
        });
    }
    if is_there(ops, source)?
        && !log
            .plan
            .steps
            .iter()
            .any(|step| matches!(step, Step::Rename { target, .. } if target.same_place(source)))
    {
        return Ok(false);
    }
    Ok(matches)
}

fn left_under_temporary_names(
    plan: &OperationPlan,
    ops: &dyn ProviderOps,
) -> (Vec<Location>, Option<JobOutcome>) {
    let mut left = Vec::new();
    let mut unsure = None;
    for target in plan.steps.iter().filter_map(|step| match step {
        Step::Rename { target, .. } if is_rename_temporary(target) => Some(target),
        _ => None,
    }) {
        match is_there(ops, target) {
            Ok(false) => continue,
            Ok(true) => {}
            Err(error) => {
                let seq = seq_of(plan, target);
                unsure.get_or_insert(JobOutcome::Failed { seq, error });
            }
        }
        left.push(target.clone());
    }
    (left, unsure)
}
