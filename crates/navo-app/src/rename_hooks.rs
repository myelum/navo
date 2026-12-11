use std::sync::Arc;

use navo_core::retention::{
    COPY_RETAINED_KIND, MOVE_RETAINED_KIND, RETAINED_DELETE_KIND, RetainedWritePlan,
    SAVE_RETAINED_KIND,
};
use navo_core::{Location, OperationPlan, Step};
use navo_store::{FinishedJob, JobId, JobJournal, LaterJob, StepState, UndoKinds, Undoable};
use navo_ui::browser::{NamedPreset, RenameHooks, RenamePresetList, UndoKind, UndoOffer};

use crate::files::{SharedDb, lock as lock_db, now_ms};
use crate::jobs::{self, SharedJournal};

mod claim;
pub(crate) use claim::claim_undo;

const KIND: &str = "rename";
const MOVE_KIND: &str = "move";
const COPY_KIND: &str = "copy";
const RETAINED: [&str; 4] = [
    RETAINED_DELETE_KIND,
    COPY_RETAINED_KIND,
    MOVE_RETAINED_KIND,
    SAVE_RETAINED_KIND,
];

pub fn profile_hooks(
    journal: Option<SharedJournal>,
    db: Option<SharedDb>,
    dirs: Option<&navo_store::StoreDirs>,
    experimental: bool,
) -> RenameHooks {
    let undo = journal.clone();
    let mut result = RenameHooks {
        log: Some(crate::rename_log::writer(
            dirs.map(|dirs| dirs.config.join("rename.log")),
        )),
        ..hooks(journal, db)
    };
    if let Some(dirs) = dirs.cloned() {
        result.undo_log = Arc::new(move |offer: &UndoOffer| {
            let journal = undo.as_ref().ok_or_else(no_journal)?;
            let job = i64::try_from(offer.job).map_err(|error| error.to_string())?;
            jobs::profile_undo(journal, JobId(job), &dirs, experimental)
        });
    }
    result
}

pub fn hooks(journal: Option<SharedJournal>, db: Option<SharedDb>) -> RenameHooks {
    let (last, undo, retire) = (journal.clone(), journal.clone(), journal);
    let (list, save, delete) = (db.clone(), db.clone(), db);
    RenameHooks {
        log: None,
        last: Arc::new(move || match &last {
            Some(journal) => offer(journal),
            None => Ok(None),
        }),
        undo_log: Arc::new(move |offer: &UndoOffer| {
            let journal = undo.as_ref().ok_or_else(no_journal)?;
            let job = i64::try_from(offer.job).map_err(|error| error.to_string())?;
            jobs::claim_undo_log(journal, JobId(job))
        }),
        retire: Arc::new(move |offer: &UndoOffer| {
            let journal = retire.as_ref().ok_or_else(no_journal)?;
            retire_job(journal, offer)
        }),
        presets: Arc::new(move || presets(list.as_ref().ok_or_else(no_database)?)),
        save: Arc::new(move |name, rules| {
            save_preset(save.as_ref().ok_or_else(no_database)?, name, rules)
        }),
        delete: Arc::new(move |name| delete_preset(delete.as_ref().ok_or_else(no_database)?, name)),
    }
}

fn no_journal() -> String {
    "the job journal is not available".to_owned()
}

fn no_database() -> String {
    "the database is not available".to_owned()
}

fn offer(journal: &SharedJournal) -> Result<Option<UndoOffer>, String> {
    offer_locked(&jobs::lock(journal))
}

pub(crate) fn offer_locked(journal: &JobJournal) -> Result<Option<UndoOffer>, String> {
    let candidates = [
        newest_rename(journal)?,
        newest_save(journal)?,
        newest_copy(journal)?,
    ];
    let newest = candidates
        .into_iter()
        .flatten()
        .max_by_key(|offer| (offer.created_at, offer.job));
    let Some(candidate) = newest else {
        return Ok(None);
    };
    if !candidate.restore_pending && is_superseded(journal, &candidate)? {
        return Ok(None);
    }
    Ok(Some(candidate))
}

/// Offers the newest undoable rename, move or retained job.
fn newest_rename(journal: &JobJournal) -> Result<Option<UndoOffer>, String> {
    let kinds = UndoKinds {
        rename: KIND,
        moves: MOVE_KIND,
        retained: &RETAINED,
        now_ms: now_ms(),
    };
    let newest = journal
        .newest_undoable(kinds)
        .map_err(|error| error.to_string())?;
    match newest {
        None => Ok(None),
        Some(Undoable::Rename(job)) => decode(&job).map(Some),
        Some(Undoable::Retained {
            id,
            created_at,
            entries,
        }) => {
            let job = u64::try_from(id.0).map_err(|error| error.to_string())?;
            Ok(Some(UndoOffer::retained(job, created_at, entries)))
        }
    }
}

/// Offers the newest finished compare Save job that still has an old file to restore.
fn newest_save(journal: &JobJournal) -> Result<Option<UndoOffer>, String> {
    let kinds = UndoKinds {
        rename: "save",
        moves: "save",
        retained: &[],
        now_ms: now_ms(),
    };
    match journal
        .newest_undoable(kinds)
        .map_err(|error| error.to_string())?
    {
        Some(Undoable::Rename(job)) => decode(&job).map(Some),
        Some(Undoable::Retained { .. }) | None => Ok(None),
    }
}

/// Offers the newest finished additive Copy job (`copy` or `copy-retained-v1` with zero overwrites)
/// whose done steps carry durable `FileStamp` / folder markers.
fn newest_copy(journal: &JobJournal) -> Result<Option<UndoOffer>, String> {
    let mut best: Option<UndoOffer> = None;
    for copy_kind in [COPY_KIND, COPY_RETAINED_KIND] {
        let kinds = UndoKinds {
            rename: "",
            moves: copy_kind,
            retained: &[],
            now_ms: now_ms(),
        };
        let found = match journal
            .newest_undoable(kinds)
            .map_err(|error| error.to_string())?
        {
            Some(Undoable::Rename(job)) => Some(decode(&job)?),
            Some(Undoable::Retained { .. }) | None => None,
        };
        if let Some(offer) = found
            && best
                .as_ref()
                .is_none_or(|prev| (offer.created_at, offer.job) > (prev.created_at, prev.job))
        {
            best = Some(offer);
        }
    }
    Ok(best)
}

/// Returns true when a newer finished non-undoable job supersedes `offer`:
/// - Any newer non-undoable deletion (`recycle` or `delete`) acts as an undo barrier so `Ctrl+Z`
///   never silently skips past a delete to undo an earlier rename or move.
/// - Any other newer finished job whose mutated paths overlap `offer`'s targets invalidates it.
fn is_superseded(journal: &JobJournal, offer: &UndoOffer) -> Result<bool, String> {
    let job_id = i64::try_from(offer.job).map_err(|error| error.to_string())?;
    let later = journal
        .jobs_after(offer.created_at, JobId(job_id))
        .map_err(|error| error.to_string())?;
    if later.is_empty() {
        return Ok(false);
    }
    let targets = offer_targets(offer);
    for job in &later {
        if matches!(job.kind.as_str(), "recycle" | "delete") {
            return Ok(true);
        }
        if !targets.is_empty() && touches_any_target(job, &targets) {
            return Ok(true);
        }
    }
    Ok(false)
}

fn offer_targets(offer: &UndoOffer) -> Vec<&Location> {
    offer
        .done
        .iter()
        .filter_map(|&seq| {
            usize::try_from(seq)
                .ok()
                .and_then(|i| offer.plan.steps.get(i))
        })
        .filter_map(|step| match step {
            Step::Rename { target, .. }
            | Step::WriteFile { target, .. }
            | Step::CopyFile { target, .. }
            | Step::MakeFolder { target } => Some(target),
            _ => None,
        })
        .collect()
}

fn touches_any_target(job: &LaterJob, targets: &[&Location]) -> bool {
    let Some(plan) = decode_plan(&job.plan) else {
        return false;
    };
    plan.steps.iter().any(|step| {
        step_paths(step)
            .into_iter()
            .any(|path| overlaps_any(path, targets))
    })
}

fn decode_plan(bytes: &[u8]) -> Option<OperationPlan> {
    serde_json::from_slice::<OperationPlan>(bytes)
        .ok()
        .or_else(|| {
            serde_json::from_slice::<RetainedWritePlan>(bytes)
                .ok()
                .map(|retained| retained.plan().clone())
        })
}

fn step_paths(step: &Step) -> Vec<&Location> {
    match step {
        Step::CopyFile { source, target, .. } | Step::Rename { source, target } => {
            vec![source, target]
        }
        Step::MakeFolder { target } | Step::MakeLink { at: target, .. } => vec![target],
        Step::WriteFile { target, .. } => vec![target],
        Step::Recycle { location }
        | Step::RemoveFile { location }
        | Step::RemoveLink { location }
        | Step::RemoveFolder { location } => vec![location],
    }
}

fn overlaps_any(path: &Location, targets: &[&Location]) -> bool {
    targets
        .iter()
        .any(|target| contains_place(path, target) || contains_place(target, path))
}

fn contains_place(parent: &Location, child: &Location) -> bool {
    std::iter::successors(Some(child.clone()), Location::parent)
        .any(|level| level.same_place(parent))
}

fn retire_job(journal: &SharedJournal, offer: &UndoOffer) -> Result<(), String> {
    if !matches!(offer.kind, UndoKind::Retained(_)) {
        return Err("only a retained job is retired before its undo".to_owned());
    }
    let job = i64::try_from(offer.job).map_err(|error| error.to_string())?;
    claim_undo(journal, JobId(job), navo_store::JobState::Undone)?;
    tracing::info!(job, "retained undo retired the job");
    Ok(())
}

fn decode(job: &FinishedJob) -> Result<UndoOffer, String> {
    let plan = jobs::copy_undo::decode_plan(&job.plan)?;
    let done = job
        .steps
        .iter()
        .filter(|step| step.state == StepState::Done && !step.is_undone())
        .map(|step| step.seq)
        .collect();
    Ok(UndoOffer {
        job: u64::try_from(job.id.0).map_err(|error| error.to_string())?,
        plan,
        done,
        created_at: job.created_at,
        restore_pending: job.restore_pending,
        kind: UndoKind::Rename,
    })
}

fn presets(db: &SharedDb) -> Result<RenamePresetList, String> {
    let stored = lock_db(db).presets().map_err(|error| error.to_string())?;
    Ok(RenamePresetList {
        named: stored
            .named
            .into_iter()
            .map(|preset| NamedPreset {
                name: preset.name,
                rules: preset.rules,
            })
            .collect(),
        last_used: stored.last_used.map(|preset| preset.rules),
    })
}

fn save_preset(db: &SharedDb, name: &str, rules: &str) -> Result<(), String> {
    let db = lock_db(db);
    let saved = if name.is_empty() {
        db.save_last_used(rules, now_ms())
    } else {
        db.save_preset(name, rules, now_ms())
    };
    saved.map_err(|error| error.to_string())
}

fn delete_preset(db: &SharedDb, name: &str) -> Result<(), String> {
    if name.is_empty() {
        return Ok(());
    }
    lock_db(db)
        .delete_preset(name)
        .map_err(|error| error.to_string())
}

#[cfg(test)]
mod tests;
