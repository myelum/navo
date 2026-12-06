use navo_core::{FsError, FsErrorKind, Location, OpKind, OperationPlan, Step};

use super::aside::Aside;
use super::copy::{Copier, CopyStep, place};
use std::cell::RefCell;

use super::git_pause::{hold_paused, pause_job};
use super::hold::hold;
use super::live::Running;
use super::marks::Marks;
use super::remove::{Removals, remove};
use super::rename::{is_temporary, prepare};
use super::{DoneSet, Inputs, JobContext, JobOutcome, KeptSource, Progress, StepOutcome};

pub(super) fn current_of(step: &Step) -> Location {
    match step {
        Step::MakeFolder { target } => target.clone(),
        Step::MakeLink { at, .. } => at.clone(),
        Step::WriteFile { target, .. } => target.clone(),
        Step::CopyFile { source, .. } | Step::Rename { source, .. } => source.clone(),
        Step::Recycle { location }
        | Step::RemoveFile { location }
        | Step::RemoveLink { location }
        | Step::RemoveFolder { location } => location.clone(),
    }
}

pub(super) fn counted(kind: OpKind, step: &Step) -> (u64, u64) {
    match step {
        Step::CopyFile { size, .. } => (*size, 1),
        Step::WriteFile { staged_len, .. } => (*staged_len, 1),
        Step::RemoveFile { .. } | Step::MakeLink { .. } | Step::Recycle { .. } => (0, 1),
        Step::RemoveLink { .. } | Step::RemoveFolder { .. } if kind == OpKind::Delete => (0, 1),
        Step::Rename { target, .. } if kind == OpKind::Rename && !is_temporary(target) => (0, 1),
        _ => (0, 0),
    }
}

#[derive(Clone, Copy)]
pub(super) struct Job<'p> {
    pub plan: &'p OperationPlan,
    pub aside: &'p Aside,
    pub namespace: Option<&'p str>,
    pub removals: &'p Removals<'p>,
    pub inputs: Inputs<'p>,
    pub targets: &'p super::plan_targets::PlanTargets,
}

pub(super) fn run(plan: &OperationPlan, done: &[u32], ctx: &mut JobContext<'_>) -> JobOutcome {
    run_with(
        (plan, Inputs::default()),
        &DoneSet::of_plan(plan, done),
        ctx,
    )
}

/// Runs `plan` step by step with its `inputs`: source providers, verify counter and speed cap.
pub(super) fn run_with(
    (plan, inputs): (&OperationPlan, Inputs<'_>),
    done: &DoneSet,
    ctx: &mut JobContext<'_>,
) -> JobOutcome {
    if let Err((seq, error)) = super::remove::refuse_streamed_move(plan) {
        return JobOutcome::Failed { seq, error };
    }
    let aside = Aside::new();
    let Some(removals) = Removals::of(plan, ctx.ops, (ctx.cancel, &mut *ctx.progress)) else {
        return JobOutcome::Cancelled;
    };
    let namespace = namespace_of(ctx);
    let _running = namespace.as_deref().map(Running::new);
    let job = Job {
        plan,
        aside: &aside,
        namespace: namespace.as_deref(),
        removals: &removals,
        inputs,
        targets: &super::plan_targets::PlanTargets::of(plan),
    };
    walk(job, done, ctx)
}

pub(super) fn namespace_of(ctx: &JobContext<'_>) -> Option<String> {
    if ctx.log.preserve_overwrites() {
        ctx.log.temporary_namespace()
    } else {
        None
    }
}

pub(super) fn copier_of<'p, 'a: 'p>(job: Job<'p>, ctx: &JobContext<'a>) -> Copier<'p> {
    Copier {
        ops: ctx.ops,
        cancel: ctx.cancel,
        strict: ctx.log.preserve_overwrites(),
        namespace: job.namespace,
        removals: job.removals,
        sources: job.inputs.sources,
        targets: job.targets,
        verify: job.inputs.verify,
        throttle: job.inputs.throttle,
    }
}

fn walk(job: Job<'_>, done: &DoneSet, ctx: &mut JobContext<'_>) -> JobOutcome {
    let mut marks = Marks::new(job.plan.kind);
    let outcome = walk_marking((job, done), ctx, &mut marks);
    match marks.flush(ctx.log) {
        Err((seq, error)) if !matches!(outcome, JobOutcome::Failed { .. }) => {
            JobOutcome::Failed { seq, error }
        }
        _ => outcome,
    }
}

fn walk_marking(
    (job, done): (Job<'_>, &DoneSet),
    ctx: &mut JobContext<'_>,
    marks: &mut Marks,
) -> JobOutcome {
    let plan = job.plan;
    let first = (0_u32..)
        .zip(&plan.steps)
        .find(|(seq, _)| !done.contains(seq))
        .map_or(0, |(seq, _)| seq);
    if let Err((seq, error)) = precheck_writes(job, done, ctx) {
        return if error.kind == FsErrorKind::Cancelled {
            JobOutcome::Cancelled
        } else {
            JobOutcome::Failed { seq, error }
        };
    }
    let pauses = RefCell::new(match pause_job(plan, ctx) {
        Ok(pauses) => Some(pauses),
        Err(error) => return JobOutcome::Failed { seq: first, error },
    });
    let mut progress = Progress::start(plan);
    let mut kept = Vec::new();
    let mut sources = Vec::new();
    let mut failed = None;
    for (seq, step) in (0_u32..).zip(&plan.steps) {
        if done.contains(&seq) {
            advance(&mut progress, plan.kind, step);
            continue;
        }
        if ctx.cancel.is_paused()
            && let Err((seq, error)) = marks.flush(ctx.log)
        {
            return JobOutcome::Failed { seq, error };
        }
        if let Err(outcome) = hold_paused(plan, seq, ctx, &pauses, &mut progress) {
            return outcome;
        }
        progress.current = Some(current_of(step));
        let start = progress.bytes_done;
        let result = attempt_step(job, (seq, step), &kept, (ctx, &mut progress), &pauses);
        match result {
            Ok(outcome) => {
                note_kept(step, outcome, &mut kept);
                if let Err((seq, error)) = marks.record(ctx.log, (seq, step), outcome) {
                    return JobOutcome::Failed { seq, error };
                }
                if matches!(step, Step::CopyFile { .. }) && outcome == StepOutcome::Done {
                    progress.files_done += 1;
                } else {
                    progress.bytes_done = start;
                    advance(&mut progress, plan.kind, step);
                }
                (ctx.progress)(&progress);
            }
            Err(error) => {
                let failure = (seq, step, error);
                let leftovers = (&mut failed, &mut kept, &mut sources);
                if let Some(outcome) = step_failure(job, failure, (marks, ctx), leftovers) {
                    return outcome;
                }
            }
        }
    }
    ended(failed, sources)
}

/// The end of a job that ran every step: failed at its first failure, else kept or done.
pub(super) fn ended(failed: Option<(u32, FsError)>, mut sources: Vec<KeptSource>) -> JobOutcome {
    sources.sort_by_key(|kept| kept.seq);
    match failed {
        Some((seq, error)) => JobOutcome::Failed { seq, error },
        None if sources.is_empty() => JobOutcome::Done,
        None => JobOutcome::Kept { sources },
    }
}

/// Checks every pending WriteFile target before the job writes its first file.
pub(super) fn precheck_writes(
    job: Job<'_>,
    done: &DoneSet,
    ctx: &mut JobContext<'_>,
) -> Result<(), (u32, FsError)> {
    let pending = (0_u32..)
        .zip(&job.plan.steps)
        .filter(|(seq, step)| !done.contains(seq) && matches!(step, Step::WriteFile { .. }))
        .count();
    if pending < 2 {
        return Ok(());
    }
    for (seq, step) in (0_u32..).zip(&job.plan.steps) {
        let Step::WriteFile {
            target,
            staged,
            staged_len,
            expect,
        } = step
        else {
            continue;
        };
        if done.contains(&seq) {
            continue;
        }
        let write = super::write_file::Write {
            target,
            staged,
            staged_len: *staged_len,
            expect,
        };
        super::write_file::precheck(ctx, &write).map_err(|error| (seq, error))?;
    }
    Ok(())
}

fn attempt_step(
    job: Job<'_>,
    (seq, step): (u32, &Step),
    kept: &[Location],
    (ctx, progress): (&mut JobContext<'_>, &mut Progress),
    pauses: &RefCell<Option<Vec<crate::GitPauseGuard>>>,
) -> Result<StepOutcome, FsError> {
    if holds_kept(step, kept) {
        return Ok(StepOutcome::Skipped);
    }
    prepare(seq, (job, step), ctx).and_then(|()| apply(job, (seq, step), ctx, progress, pauses))
}

/// Stops the job at a failed step, except a recycle and a move's kept source: a recycle goes on
/// and ends failed at its first failure; a kept source is reported, its folders stay, and the
/// job ends `Kept` unless something else failed.
fn step_failure(
    job: Job<'_>,
    (seq, step, error): (u32, &Step, FsError),
    (marks, ctx): (&mut Marks, &mut JobContext<'_>),
    (failed, kept, sources): (
        &mut Option<(u32, FsError)>,
        &mut Vec<Location>,
        &mut Vec<KeptSource>,
    ),
) -> Option<JobOutcome> {
    if error.kind == FsErrorKind::Cancelled || ctx.cancel.is_cancelled() {
        return Some(JobOutcome::Cancelled);
    }
    marks.failed(ctx.log, seq);
    if let Some(source) = job.removals.kept((seq, step), &error) {
        ctx.log.kept_source(&source);
        kept.push(source.location.clone());
        sources.push(source);
        return None;
    }
    if job.plan.kind != OpKind::Recycle {
        return Some(JobOutcome::Failed { seq, error });
    }
    failed.get_or_insert((seq, error));
    None
}

pub(super) fn note_kept(step: &Step, outcome: StepOutcome, kept: &mut Vec<Location>) {
    if let Step::CopyFile { source, .. } = step
        && outcome != StepOutcome::Done
    {
        kept.push(source.clone());
    }
}

pub(super) fn holds_kept(step: &Step, kept: &[Location]) -> bool {
    let location = match step {
        Step::RemoveFile { location }
        | Step::RemoveLink { location }
        | Step::RemoveFolder { location } => location,
        _ => return false,
    };
    kept.iter().any(|source| {
        std::iter::successors(Some(source.clone()), Location::parent)
            .any(|ancestor| ancestor.same_place(location))
    })
}

fn advance(progress: &mut Progress, kind: OpKind, step: &Step) {
    let (bytes, files) = counted(kind, step);
    progress.bytes_done = progress.bytes_done.saturating_add(bytes);
    progress.files_done += files;
}

pub(super) fn apply(
    job: Job<'_>,
    (seq, step): (u32, &Step),
    ctx: &mut JobContext<'_>,
    progress: &mut Progress,
    pauses: &RefCell<Option<Vec<crate::GitPauseGuard>>>,
) -> Result<StepOutcome, FsError> {
    let ops = ctx.ops;
    let done = |result: Result<(), FsError>| result.map(|()| StepOutcome::Done);
    match step {
        Step::MakeFolder { target } => make_folder(ctx, target),
        Step::CopyFile {
            source,
            target,
            size,
        } => {
            let step = CopyStep {
                seq,
                source,
                target,
                size: *size,
            };
            copy_in_order(job, &step, ctx, progress, pauses)
        }
        Step::Rename { source, target } => done(rename_step(job, ctx, source, target)),
        Step::Recycle { location } => done(ops.recycle(location)),
        Step::RemoveFile { .. } | Step::RemoveLink { .. } | Step::RemoveFolder { .. } => {
            remove(ops, job.removals, step)
        }
        Step::MakeLink { target_of, at } => done(ops.make_link(target_of, at)),
        Step::WriteFile {
            target,
            staged,
            staged_len,
            expect,
        } => {
            let write = super::write_file::Write {
                target,
                staged,
                staged_len: *staged_len,
                expect,
            };
            super::write_file::run(job.aside, ctx, &write)
        }
    }
}

fn rename_step(
    job: Job<'_>,
    ctx: &mut JobContext<'_>,
    source: &Location,
    target: &Location,
) -> Result<(), FsError> {
    if job.targets.overwrites(target) {
        if ctx.ops.metadata(target).is_ok() {
            super::copy::refuse_alias(ctx.ops, source, target)?;
        }
        return job.aside.move_over(ctx, source, target);
    }
    if ctx.log.preserve_overwrites() {
        ctx.ops.rename_atomic(source, target)
    } else {
        ctx.ops.rename(source, target)
    }
}

fn copy_in_order(
    job: Job<'_>,
    step: &CopyStep<'_>,
    ctx: &mut JobContext<'_>,
    progress: &mut Progress,
    pauses: &RefCell<Option<Vec<crate::GitPauseGuard>>>,
) -> Result<StepOutcome, FsError> {
    super::temporary::prepare(ctx, step, job.namespace)?;
    let copier = copier_of(job, ctx);
    let base = progress.bytes_done;
    let mut estimate = step.size;
    let (cancel, report) = (ctx.cancel, &mut *ctx.progress);
    let mut on_bytes = |bytes: u64| {
        let total = estimate.max(bytes);
        progress.adjust_total(estimate, total);
        estimate = total;
        progress.bytes_done = base.saturating_add(bytes);
        report(progress);
        if cancel.is_paused() {
            pauses.replace(None);
        }
        hold(cancel, progress, report);
    };
    let mut created = |identity| ctx.log.created_temporary((step.seq, identity), ctx.ops);
    let copied = super::retry::copy(
        &copier,
        step,
        super::copy::CopyHooks {
            progress: &mut on_bytes,
            created: &mut created,
        },
    )?;
    let written = copied.bytes().unwrap_or(step.size);
    progress.adjust_total(estimate, written);
    progress.bytes_done = base.saturating_add(written);
    place(job.aside, ctx, copied, step.target)
}

fn make_folder(ctx: &mut JobContext<'_>, target: &Location) -> Result<StepOutcome, FsError> {
    let existing = ctx.ops.metadata(target);
    if existing.is_ok_and(|entry| entry.kind == crate::EntryKind::Folder) {
        return Ok(StepOutcome::Skipped);
    }
    ctx.ops.create_folder(target).map(|()| StepOutcome::Done)
}
