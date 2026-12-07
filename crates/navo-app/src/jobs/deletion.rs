use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

use navo_core::retention::RetainedDeletePlan;
use navo_core::{FsError, FsErrorKind, Location, Step};
use navo_fs::{JobLog, JobOutcome, Progress, StepOutcome};
use navo_retention::{CaptureRequest, RetentionRun, Vault};
use navo_store::StepState;
use navo_ui::browser::LoggedOperation;

use super::{JournalLog, identity, lock};

const MARK_BATCH: usize = 512;

mod recovery;
pub(super) use recovery::recover;

#[derive(Clone)]
pub(super) struct RetainedJob {
    pub data: PathBuf,
    pub plan: RetainedDeletePlan,
    #[cfg(test)]
    pub ceiling: Option<navo_core::Location>,
}

pub(super) fn execute(log: &mut JournalLog, mut operation: LoggedOperation<'_>) -> JobOutcome {
    let Some(job) = log.retained.clone() else {
        return failed(FsError::new(FsErrorKind::Unknown));
    };
    let outcome = capture(log, &job, &mut operation);
    if outcome != JobOutcome::Done {
        let restored = recovery::runtime_rollback(log, &job.data, operation.ops);
        log.put_back_failed = !restored;
    }
    outcome
}

fn capture(
    log: &mut JournalLog,
    job: &RetainedJob,
    operation: &mut LoggedOperation<'_>,
) -> JobOutcome {
    if job.plan.plan() != operation.plan {
        return failed(FsError::new(FsErrorKind::Unknown));
    }
    let roots = job.plan.root_steps();
    let result =
        capture_all(log, job, &roots, operation).and_then(|()| mark_steps(log, &roots, operation));
    match result {
        Ok(()) => JobOutcome::Done,
        Err(_) if operation.cancel.is_cancelled() => JobOutcome::Cancelled,
        Err(error) => {
            tracing::warn!(job = log.job.0, %error, "retained delete stopped; attempting rollback");
            failed(FsError::new(FsErrorKind::Unknown))
        }
    }
}

fn capture_all(
    log: &JournalLog,
    job: &RetainedJob,
    roots: &[(u32, Location)],
    operation: &mut LoggedOperation<'_>,
) -> Result<(), String> {
    let (_, stored) = lock(&log.journal)
        .read_job(log.job)
        .map_err(|error| error.to_string())?;
    let (db, _) = crate::crash::open_db(&navo_store::StoreDirs::journal_in(&job.data))
        .map_err(|error| error.to_string())?;
    let mut vault = Vault::new(db, &job.data, operation.ops).map_err(|error| error.to_string())?;
    #[cfg(test)]
    if let Some(ceiling) = &job.ceiling {
        vault.limit_vaults_to(ceiling.clone());
    }
    let counts = root_step_counts(roots, &operation.plan.steps);
    let mut progress = initial_progress(operation.plan);
    let pre_finalize_cap = progress.files_total.saturating_sub(1);
    let mut completed_units = 0_u64;
    for ((seq, root), root_units) in roots.iter().zip(counts) {
        if operation.cancel.is_cancelled() {
            return Err("delete cancelled".to_owned());
        }
        let identity = operation
            .ops
            .file_identity(root)
            .map_err(|error| format!("{error:?}"))?
            .ok_or("the delete provider has no stable identity")?;
        identity::record(&log.journal, log.job, (*seq, identity))
            .map_err(|error| format!("{error:?}"))?;
        let expected_visits = root_units.saturating_mul(3).max(1);
        let mut report = |seen: navo_retention::RetentionProgress| {
            let in_root = seen
                .visited
                .saturating_mul(root_units)
                .checked_div(expected_visits)
                .unwrap_or(0)
                .min(root_units);
            let done = completed_units
                .saturating_add(in_root)
                .min(pre_finalize_cap);
            progress.files_done = progress.files_done.max(done);
            progress.current = Some(seen.current);
            progress.paused = operation.cancel.is_paused();
            (operation.progress)(&progress);
            operation.cancel.wait_while_paused();
        };
        let entry = vault
            .capture(
                &CaptureRequest {
                    source: root,
                    policy: job.plan.policy(),
                    created_at: stored.created_at,
                    job: Some(log.job),
                },
                &mut RetentionRun::new(operation.cancel, &mut report),
            )
            .map_err(|error| error.to_string())?;
        if entry.record.nodes[0].identity != identity {
            return Err("the delete source changed after its journal intent".to_owned());
        }
        completed_units = completed_units.saturating_add(root_units);
        progress.files_done = progress
            .files_done
            .max(completed_units.min(pre_finalize_cap));
        progress.current = Some(root.clone());
        progress.paused = operation.cancel.is_paused();
        (operation.progress)(&progress);
    }
    Ok(())
}

/// Counts how many planned delete steps belong to each root's subtree.
fn root_step_counts(roots: &[(u32, Location)], steps: &[Step]) -> Vec<u64> {
    let by_path: HashMap<&Location, usize> = roots
        .iter()
        .enumerate()
        .map(|(index, (_, root))| (root, index))
        .collect();
    let mut counts = vec![0_u64; roots.len()];
    for step in steps {
        let Some(location) = removed_location(step) else {
            continue;
        };
        let owner = std::iter::successors(Some(location.clone()), Location::parent)
            .find_map(|ancestor| by_path.get(&ancestor).copied())
            .or_else(|| {
                std::iter::successors(Some(location.clone()), Location::parent).find_map(
                    |ancestor| {
                        roots
                            .iter()
                            .position(|(_, root)| root.same_place(&ancestor))
                    },
                )
            });
        if let Some(index) = owner {
            counts[index] = counts[index].saturating_add(1);
        }
    }
    counts
}

fn removed_location(step: &Step) -> Option<&Location> {
    match step {
        Step::RemoveFile { location }
        | Step::RemoveLink { location }
        | Step::RemoveFolder { location } => Some(location),
        _ => None,
    }
}

fn initial_progress(plan: &navo_core::OperationPlan) -> Progress {
    Progress::start(plan)
}

fn mark_steps(
    log: &mut JournalLog,
    roots: &[(u32, Location)],
    operation: &mut LoggedOperation<'_>,
) -> Result<(), String> {
    let root_seqs: HashSet<u32> = roots.iter().map(|(seq, _)| *seq).collect();
    let mut batch = Vec::with_capacity(MARK_BATCH);
    for (seq, _) in (0_u32..).zip(&operation.plan.steps) {
        if root_seqs.contains(&seq) {
            continue;
        }
        batch.push((seq, StepState::Done));
        if batch.len() == MARK_BATCH {
            flush_batch(log, operation, &mut batch)?;
        }
    }
    if !batch.is_empty() {
        flush_batch(log, operation, &mut batch)?;
    }
    for (seq, _) in roots {
        if operation.cancel.is_cancelled() {
            return Err("delete cancelled".to_owned());
        }
        log.step(*seq, StepOutcome::Done)
            .map_err(|error| format!("{error:?}"))?;
        #[cfg(test)]
        tests::after_mark_commit();
    }
    if operation.cancel.is_cancelled() {
        return Err("delete cancelled".to_owned());
    }
    (operation.progress)(&Progress::finished(operation.plan));
    Ok(())
}

fn flush_batch(
    log: &JournalLog,
    operation: &LoggedOperation<'_>,
    batch: &mut Vec<(u32, StepState)>,
) -> Result<(), String> {
    if operation.cancel.is_cancelled() {
        return Err("delete cancelled".to_owned());
    }
    lock(&log.journal)
        .mark_steps(log.job, batch)
        .map_err(|error| format!("{error:?}"))?;
    batch.clear();
    #[cfg(test)]
    tests::after_mark_commit();
    Ok(())
}

fn failed(error: FsError) -> JobOutcome {
    JobOutcome::Failed { seq: 0, error }
}

#[cfg(test)]
mod tests;
