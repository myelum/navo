use crate::db::{Db, DbError};
use rusqlite::OptionalExtension;

mod evidence;
mod held;
mod newest_undo;
mod prune;
mod retained;
mod undoable;

pub use evidence::StepEvidence;
pub use newest_undo::{LaterJob, UndoKinds, Undoable};
pub use prune::{PruneLimits, VacuumOnce};
pub use undoable::FinishedJob;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct JobId(pub i64);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JobState {
    Running,
    Done,
    Failed,
    Cancelled,
    RolledBack,
    Undone,
    RestorePending,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StepState {
    Pending,
    Done,
    Failed,
    Skipped,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JournalStep {
    pub seq: u32,
    pub state: StepState,
    pub detail: Option<Vec<u8>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnfinishedJob {
    pub id: JobId,
    pub kind: String,
    pub plan: Vec<u8>,
    pub created_at: i64,
    pub steps: Vec<JournalStep>,
}

#[derive(Debug, thiserror::Error)]
pub enum JournalError {
    #[error(transparent)]
    Retention(#[from] crate::RetentionStoreError),
    #[error(transparent)]
    Db(#[from] DbError),
    #[error(transparent)]
    Sqlite(#[from] rusqlite::Error),
    #[error("unknown job {0:?}")]
    UnknownJob(JobId),
    #[error("unknown step {seq} of job {job:?}")]
    UnknownStep { job: JobId, seq: u32 },
    #[error("the durable evidence for step {seq} of job {job:?} changed")]
    EvidenceChanged { job: JobId, seq: u32 },
    #[error("bad state text {0:?}")]
    BadState(String),
}

impl JournalError {
    fn is_busy(&self) -> bool {
        let busy = |error: &rusqlite::Error| {
            matches!(
                error.sqlite_error_code(),
                Some(rusqlite::ErrorCode::DatabaseBusy | rusqlite::ErrorCode::DatabaseLocked)
            )
        };
        match self {
            Self::Sqlite(error) | Self::Db(DbError::Sqlite(error)) => busy(error),
            _ => false,
        }
    }

    #[must_use]
    pub fn is_corruption(&self) -> bool {
        match self {
            Self::Db(error) => error.is_corruption(),
            Self::Sqlite(error) => crate::db::is_corrupt_sqlite(error),
            Self::Retention(error) => error.is_corruption(),
            _ => false,
        }
    }
}

pub struct JobJournal {
    db: Db,
}

impl JobJournal {
    pub fn hold_access_guard(&mut self, guard: std::sync::Arc<dyn Send + Sync>) {
        self.db.hold_access_guard(guard);
    }

    pub fn database(&self) -> &Db {
        &self.db
    }

    pub fn new(db: Db) -> Result<Self, JournalError> {
        db.connection().execute_batch(
            "PRAGMA synchronous = FULL;
             PRAGMA foreign_keys = ON;",
        )?;
        Ok(Self { db })
    }

    pub fn create_job(
        &mut self,
        kind: &str,
        plan: &[u8],
        steps: u32,
        created_at: i64,
    ) -> Result<JobId, JournalError> {
        let transaction = self.db.connection().unchecked_transaction()?;
        transaction.execute(
            "INSERT INTO job (kind, state, created_at, plan) VALUES (?1, 'running', ?2, ?3)",
            rusqlite::params![kind, created_at, plan],
        )?;
        let id = transaction.last_insert_rowid();
        {
            let mut insert = transaction
                .prepare("INSERT INTO job_step (job_id, seq, state) VALUES (?1, ?2, 'pending')")?;
            for seq in 0..steps {
                insert.execute(rusqlite::params![id, seq])?;
            }
        }
        transaction.commit()?;
        Ok(JobId(id))
    }

    pub fn mark_step(
        &mut self,
        job: JobId,
        seq: u32,
        state: StepState,
        detail: Option<&[u8]>,
    ) -> Result<(), JournalError> {
        let transaction = self.db.connection().unchecked_transaction()?;
        let changed = transaction.execute(
            "UPDATE job_step SET state = ?3, detail = ?4 WHERE job_id = ?1 AND seq = ?2",
            rusqlite::params![job.0, seq, step_text(state), detail],
        )?;
        if changed == 0 {
            return Err(self.missing(job, seq)?);
        }
        transaction.commit()?;
        Ok(())
    }

    pub fn mark_steps(
        &mut self,
        job: JobId,
        steps: &[(u32, StepState)],
    ) -> Result<(), JournalError> {
        let transaction = self.db.connection().unchecked_transaction()?;
        let unknown = mark_each(&transaction, job, steps)?;
        if let Some(seq) = unknown {
            return Err(self.missing(job, seq)?);
        }
        transaction.commit()?;
        Ok(())
    }

    pub fn finish(&mut self, job: JobId, state: JobState) -> Result<(), JournalError> {
        let changed = self.db.connection().execute(
            "UPDATE job SET state = ?2 WHERE id = ?1",
            rusqlite::params![job.0, job_text(state)],
        )?;
        if changed == 0 {
            return Err(JournalError::UnknownJob(job));
        }
        Ok(())
    }

    pub fn unfinished(&self) -> Result<Vec<UnfinishedJob>, JournalError> {
        self.jobs_in(JobState::Running)
    }

    pub fn restore_pending(&self) -> Result<Vec<UnfinishedJob>, JournalError> {
        self.jobs_in(JobState::RestorePending)
    }

    /// Ids and plans of failed jobs of `kind` that still hold undo rows, newest first.
    pub fn failed_holding(
        &self,
        kind: &str,
        limit: u32,
    ) -> Result<Vec<(JobId, Vec<u8>)>, JournalError> {
        let mut jobs = self.db.connection().prepare(
            "SELECT id, plan FROM job WHERE state = 'failed' AND kind = ?1
             AND EXISTS (SELECT 1 FROM undo WHERE undo.job_id = job.id)
             ORDER BY created_at DESC, id DESC LIMIT ?2",
        )?;
        let rows = jobs
            .query_map(rusqlite::params![kind, limit], |row| {
                Ok((JobId(row.get(0)?), row.get(1)?))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    pub fn count_failed_holding(&self, kind: &str) -> Result<u32, JournalError> {
        let count: i64 = self.db.connection().query_row(
            "SELECT COUNT(*) FROM job WHERE state = 'failed' AND kind = ?1
             AND EXISTS (SELECT 1 FROM undo WHERE undo.job_id = job.id)",
            [kind],
            |row| row.get(0),
        )?;
        Ok(u32::try_from(count).unwrap_or(u32::MAX))
    }

    pub fn read_job(&self, id: JobId) -> Result<(JobState, UnfinishedJob), JournalError> {
        let (state, kind, plan, created_at): (String, String, Vec<u8>, i64) = self
            .db
            .connection()
            .query_row(
                "SELECT state, kind, plan, created_at FROM job WHERE id=?1",
                [id.0],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
            )
            .optional()?
            .ok_or(JournalError::UnknownJob(id))?;
        let state = match state.as_str() {
            "running" => JobState::Running,
            "done" => JobState::Done,
            "failed" => JobState::Failed,
            "cancelled" => JobState::Cancelled,
            "rolled_back" => JobState::RolledBack,
            "undone" => JobState::Undone,
            "restore_pending" => JobState::RestorePending,
            _ => return Err(JournalError::BadState(state)),
        };
        Ok((
            state,
            UnfinishedJob {
                id,
                kind,
                plan,
                created_at,
                steps: self.steps(id)?,
            },
        ))
    }

    fn jobs_in(&self, state: JobState) -> Result<Vec<UnfinishedJob>, JournalError> {
        let mut jobs = self.db.connection().prepare(
            "SELECT id, kind, plan, created_at FROM job WHERE state = ?1
             ORDER BY created_at, id",
        )?;
        let rows = jobs
            .query_map([job_text(state)], |row| {
                Ok(UnfinishedJob {
                    id: JobId(row.get(0)?),
                    kind: row.get(1)?,
                    plan: row.get(2)?,
                    created_at: row.get(3)?,
                    steps: Vec::new(),
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        rows.into_iter()
            .map(|mut job| {
                job.steps = self.steps(job.id)?;
                Ok(job)
            })
            .collect()
    }

    pub(super) fn steps(&self, job: JobId) -> Result<Vec<JournalStep>, JournalError> {
        let mut statement = self
            .db
            .connection()
            .prepare("SELECT seq, state, detail FROM job_step WHERE job_id = ?1 ORDER BY seq")?;
        let raw = statement
            .query_map([job.0], |row| {
                Ok((
                    row.get::<_, u32>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, Option<Vec<u8>>>(2)?,
                ))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        raw.into_iter()
            .map(|(seq, state, detail)| {
                Ok(JournalStep {
                    seq,
                    state: parse_step(&state)?,
                    detail,
                })
            })
            .collect()
    }

    fn missing(&self, job: JobId, seq: u32) -> Result<JournalError, JournalError> {
        let exists: bool = self.db.connection().query_row(
            "SELECT EXISTS (SELECT 1 FROM job WHERE id = ?1)",
            [job.0],
            |row| row.get(0),
        )?;
        Ok(if exists {
            JournalError::UnknownStep { job, seq }
        } else {
            JournalError::UnknownJob(job)
        })
    }
}

fn mark_each(
    transaction: &rusqlite::Transaction<'_>,
    job: JobId,
    steps: &[(u32, StepState)],
) -> Result<Option<u32>, JournalError> {
    let mut update = transaction.prepare_cached(
        "UPDATE job_step SET state = ?3, detail = NULL WHERE job_id = ?1 AND seq = ?2",
    )?;
    for &(seq, state) in steps {
        if update.execute(rusqlite::params![job.0, seq, step_text(state)])? == 0 {
            return Ok(Some(seq));
        }
    }
    Ok(None)
}

fn step_text(state: StepState) -> &'static str {
    match state {
        StepState::Pending => "pending",
        StepState::Done => "done",
        StepState::Failed => "failed",
        StepState::Skipped => "skipped",
    }
}

fn parse_step(text: &str) -> Result<StepState, JournalError> {
    match text {
        "pending" => Ok(StepState::Pending),
        "done" => Ok(StepState::Done),
        "failed" => Ok(StepState::Failed),
        "skipped" => Ok(StepState::Skipped),
        other => Err(JournalError::BadState(other.to_owned())),
    }
}

fn job_text(state: JobState) -> &'static str {
    match state {
        JobState::Running => "running",
        JobState::Done => "done",
        JobState::Failed => "failed",
        JobState::Cancelled => "cancelled",
        JobState::RolledBack => "rolled_back",
        JobState::Undone => "undone",
        JobState::RestorePending => "restore_pending",
    }
}

#[cfg(test)]
mod tests;
