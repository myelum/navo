use navo_core::retention::RetentionId;
use rusqlite::OptionalExtension;
use rusqlite::types::Value;

use super::{FinishedJob, JobId, JobJournal, JournalError};

const LIVE_ENTRY: &str = "e.state NOT IN ('restored', 'purged', 'aborted')
    AND CASE WHEN json_valid(e.record) THEN json_extract(e.record, '$.expires_at') END > ?2";

#[derive(Debug, Clone, Copy)]
pub struct UndoKinds<'a> {
    pub rename: &'a str,
    pub moves: &'a str,
    pub retained: &'a [&'a str],
    pub now_ms: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Undoable {
    Rename(FinishedJob),
    Retained {
        id: JobId,
        created_at: i64,
        entries: Vec<RetentionId>,
    },
}

/// Summary of a completed job that ran after an undoable candidate.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LaterJob {
    pub id: JobId,
    pub kind: String,
    pub plan: Vec<u8>,
}

/// Upper bound on later jobs scanned when checking whether a newer non-undoable job supersedes
/// an older undo candidate.
const MAX_LATER_JOBS: usize = 64;

type Newest = (JobId, Option<Vec<u8>>, i64, bool);

impl JobJournal {
    pub fn newest_undoable(&self, kinds: UndoKinds<'_>) -> Result<Option<Undoable>, JournalError> {
        let Some((id, plan, created_at, restore_pending)) = self.newest_job(kinds)? else {
            return Ok(None);
        };
        Ok(Some(match plan {
            Some(plan) => Undoable::Rename(FinishedJob {
                id,
                plan,
                steps: self.steps(id)?,
                created_at,
                restore_pending,
            }),
            None => Undoable::Retained {
                id,
                created_at,
                entries: self.live_entries(id, kinds.now_ms)?,
            },
        }))
    }

    fn newest_job(&self, kinds: UndoKinds<'_>) -> Result<Option<Newest>, JournalError> {
        let marks = (5..kinds.retained.len() + 5)
            .map(|at| format!("?{at}"))
            .collect::<Vec<_>>()
            .join(", ");
        let sql = format!(
            "SELECT j.id, CASE WHEN j.kind IN (?1, ?4) THEN j.plan END, j.created_at, j.state = 'restore_pending'
             FROM job j
             WHERE (j.kind = ?1
                AND j.state IN ('done', 'restore_pending', 'failed')
                AND EXISTS
                    (SELECT 1 FROM job_step s WHERE s.job_id = j.id AND s.state = 'done'
                        AND (s.detail IS NULL OR s.detail <> ?3)))
                OR (j.kind = ?4
                AND j.state IN ('done', 'restore_pending', 'failed', 'cancelled')
                AND EXISTS
                    (SELECT 1 FROM job_step s WHERE s.job_id = j.id AND s.state = 'done'
                        AND s.detail IS NOT NULL AND s.detail <> ?3)
                AND NOT EXISTS
                    (SELECT 1 FROM job_step s WHERE s.job_id = j.id AND s.state = 'done'
                        AND s.detail IS NULL))
                OR (j.state = 'done' AND j.kind IN ({marks}) AND EXISTS
                    (SELECT 1 FROM retained_entry e WHERE e.job_id = j.id AND {LIVE_ENTRY}))
             ORDER BY j.created_at DESC, j.id DESC LIMIT 1"
        );
        let mut values = vec![
            Value::from(kinds.rename.to_owned()),
            Value::from(kinds.now_ms),
            Value::Blob(b"undone".to_vec()),
            Value::from(kinds.moves.to_owned()),
        ];
        values.extend(
            kinds
                .retained
                .iter()
                .map(|kind| Value::from((*kind).to_owned())),
        );
        Ok(self
            .db
            .connection()
            .query_row(&sql, rusqlite::params_from_iter(values), |row| {
                Ok((JobId(row.get(0)?), row.get(1)?, row.get(2)?, row.get(3)?))
            })
            .optional()?)
    }

    /// Returns finished jobs with at least one completed step recorded strictly after
    /// `(after_created_at, after_id)`, excluding undone jobs, newest first.
    pub fn jobs_after(
        &self,
        after_created_at: i64,
        after_id: JobId,
    ) -> Result<Vec<LaterJob>, JournalError> {
        let limit = i64::try_from(MAX_LATER_JOBS).unwrap_or(64);
        let mut statement = self.db.connection().prepare(
            "SELECT j.id, j.kind, j.plan
             FROM job j
             WHERE j.state IN ('done', 'failed', 'cancelled')
               AND (j.created_at > ?1 OR (j.created_at = ?1 AND j.id > ?2))
               AND EXISTS (SELECT 1 FROM job_step s WHERE s.job_id = j.id AND s.state = 'done')
             ORDER BY j.created_at DESC, j.id DESC
             LIMIT ?3",
        )?;
        let rows = statement
            .query_map(
                rusqlite::params![after_created_at, after_id.0, limit],
                |row| {
                    Ok(LaterJob {
                        id: JobId(row.get(0)?),
                        kind: row.get(1)?,
                        plan: row.get(2)?,
                    })
                },
            )?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    fn live_entries(&self, job: JobId, now_ms: i64) -> Result<Vec<RetentionId>, JournalError> {
        let mut statement = self.db.connection().prepare(&format!(
            "SELECT e.id FROM retained_entry e WHERE e.job_id = ?1 AND {LIVE_ENTRY} ORDER BY e.id"
        ))?;
        let ids = statement
            .query_map(rusqlite::params![job.0, now_ms], |row| {
                row.get(0).map(RetentionId)
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(ids)
    }
}
