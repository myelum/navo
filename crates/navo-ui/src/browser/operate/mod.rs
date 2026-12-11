use std::sync::Arc;
use std::time::{Duration, Instant};

use navo_core::{Command, ConflictPolicy, FsError, FsErrorKind, Location, OpKind, Tab};
use navo_fs::{CancelToken, CopyMode, JobKind, JobOutcome, JobSlot, Priority, volume_of};

use super::{Browser, Message, RenameReport};

mod clashes;
mod compress;
mod from_results;
mod keep;
mod paste;
pub(in crate::browser) mod queue;
mod reporter;
mod retain;
mod stream;
mod types;
mod verify;
mod work;

pub use clashes::{Clash, Facts, SHOWN as CLASHES_SHOWN};
pub use from_results::{ResultRow, ResultsRequest, RowStamp};
pub use paste::{PasteRefusal, drop_refusal, refusal_from, same_volume};
pub use queue::SlowVolume;
use stream::planned_on;
pub use stream::{Explain, Refused, StreamPaste};
use types::PlannedOp;
pub use types::*;
pub(in crate::browser) use work::Run;
use work::{lands_inside, start_progress};

impl Browser {
    pub fn set_operations(&mut self, operations: Operations) {
        self.operations = operations;
    }

    pub fn set_copy_mode(&mut self, mode: CopyMode) {
        self.copying.mode = mode;
    }

    #[cfg(test)]
    pub(crate) fn set_class_of(&mut self, class_of: ClassOf) {
        self.copying.class_of = class_of;
    }

    #[must_use]
    pub fn copy_mode(&self) -> CopyMode {
        self.copying.mode
    }

    #[must_use]
    pub fn pending(&self) -> Option<&PendingOp> {
        self.pending.as_ref()
    }

    #[must_use]
    pub fn jobs(&self) -> &[JobView] {
        &self.jobs
    }

    #[must_use]
    pub fn running(&self) -> bool {
        self.jobs.iter().any(|job| job.status.is_active())
    }

    pub fn prepare(&mut self, kind: OpKind) -> bool {
        self.op_request(kind)
            .is_some_and(|request| self.submit_plan(request))
    }

    fn submit_plan(&mut self, mut request: OpRequest) -> bool {
        let Some(volume) = planned_on(&request).map(volume_of) else {
            return false;
        };
        if !keep::is_replan(&request) {
            self.pending = None;
        }
        let retention = self.operations.retention_checks();
        let slow = self.slow_volume();
        let (class_of, scanner) = (self.copying.class_of, self.stream_scanner(&request));
        let (provider, sender, wake) = (
            Arc::clone(&self.provider),
            self.sender.clone(),
            Arc::clone(&self.wake),
        );
        let slot = JobSlot {
            volume,
            priority: Priority::Visible,
            owner: self.owner.id(),
        };
        self.in_flight += 1;
        self.plans.queue(request.id);
        self.pools.queue(JobKind::Listing).submit(
            slot,
            Box::new(move |cancel| {
                let scan = (provider.as_ref(), scanner.as_deref());
                let result = stream::plan_scanned(&mut request, scan, cancel).map(|plan| {
                    let facts = (&retention, &slow, class_of);
                    retain::planned_op(provider.as_ref(), plan, &request, facts)
                });
                let _ = sender.send(Message::Job(JobUpdate::Planned {
                    request: Box::new(request),
                    result,
                }));
                wake();
            }),
        );
        true
    }

    pub fn dismiss(&mut self) -> bool {
        self.pending.take().is_some()
    }

    /// True while the plan `id` is queued and its answer has not arrived.
    #[must_use]
    pub fn plan_in_flight(&self, id: u64) -> bool {
        self.plans.awaits(id)
    }

    /// Drops the plan `id` wherever it is: a waiting one is dismissed and an answer still on its
    /// way is ignored.
    pub fn cancel_plan(&mut self, id: u64) {
        if self
            .pending
            .as_ref()
            .is_some_and(|pending| pending.id == id)
        {
            self.pending = None;
        }
        self.plans.drop_queued(id);
    }

    pub fn confirm(&mut self) -> bool {
        if self.pending.as_ref().is_some_and(PendingOp::is_planning) {
            return false;
        }
        let Some(pending) = self.pending.take() else {
            return false;
        };
        if pending.undo.is_some() {
            return self.start_undo(pending);
        }
        self.start_job(pending, Run::Plain, None);
        true
    }

    pub(in crate::browser) fn start_job(
        &mut self,
        pending: PendingOp,
        run: Run,
        first_new: Option<String>,
    ) {
        self.invalidate_undo();
        self.jobs
            .retain(|job| job.status.is_active() || job.status.is_lasting());
        let cancel = CancelToken::new();
        let view = JobView {
            id: pending.id,
            kind: pending.plan.kind,
            from: pending
                .sources
                .first()
                .filter(|_| pending.stream.is_none())
                .and_then(Location::parent),
            target: pending.target.clone(),
            sources: pending.sources.len(),
            progress: start_progress(&pending.plan),
            status: JobStatus::Queued,
            is_waiting: false,
            cancel: cancel.clone(),
            source_tab: pending.source_tab,
            undo: matches!(run, Run::Undo { .. }),
            report: RenameReport {
                skipped: pending.skipped_sources(),
                ..RenameReport::default()
            },
            first_new,
            refused: pending
                .stream
                .as_ref()
                .map(|stream| stream.refused.clone())
                .unwrap_or_default(),
        };
        self.jobs.push(view);
        if matches!(run, Run::Plain) {
            let job = (pending.id, pending.plan.kind);
            self.note_leaving(job, &pending.sources, pending.source_tab);
        }
        self.enqueue_job(pending, run, cancel);
    }

    pub fn shutdown(&mut self, wait: Duration) -> bool {
        let queued: Vec<_> = self
            .jobs
            .iter()
            .filter(|job| job.status == JobStatus::Queued)
            .map(|job| job.id)
            .collect();
        for id in queued {
            self.cancel_queued(id);
        }
        for job in &self.jobs {
            if job.status == JobStatus::Running {
                job.cancel.cancel();
            }
        }
        let deadline = Instant::now() + wait;
        while self.running() && Instant::now() < deadline {
            self.poll();
            std::thread::sleep(Duration::from_millis(5));
        }
        self.poll();
        !self.running()
    }

    #[cfg(test)]
    pub(crate) fn jobs_mut(&mut self) -> &mut Vec<JobView> {
        &mut self.jobs
    }

    pub fn take_ended(&mut self) -> Vec<u64> {
        std::mem::take(&mut self.ended)
    }

    pub fn forget_jobs(&mut self, ids: &[u64]) -> bool {
        let before = self.jobs.len();
        self.jobs
            .retain(|job| job.status.is_active() || !ids.contains(&job.id));
        self.jobs.len() != before
    }

    pub fn dismiss_job(&mut self, id: u64) -> bool {
        self.forget_jobs(&[id])
    }

    pub fn cancel_job(&mut self, id: u64) -> bool {
        if self.cancel_queued(id) {
            self.start_queued();
            return true;
        }
        let Some(job) = self.jobs.iter().find(|job| job.id == id && !job.undo) else {
            return false;
        };
        job.cancel.cancel();
        true
    }

    pub fn pause_job(&mut self, id: u64) -> bool {
        self.steer_running(id, CancelToken::pause)
    }

    pub fn resume_job(&mut self, id: u64) -> bool {
        self.steer_running(id, CancelToken::resume)
    }

    fn steer_running(&self, id: u64, steer: fn(&CancelToken)) -> bool {
        let running = self
            .jobs
            .iter()
            .find(|job| job.id == id && job.status == JobStatus::Running && !job.undo);
        running.map(|job| steer(&job.cancel)).is_some()
    }

    pub(super) fn accept_job(&mut self, update: JobUpdate) -> bool {
        match update {
            JobUpdate::Planned { request, result } => self.accept_plan(*request, result),
            JobUpdate::Classified { id, volumes } => self.accept_classified(id, volumes),
            JobUpdate::Progress { id, progress } => {
                self.with_job(id, |job| job.progress = progress)
            }
            JobUpdate::Waiting { id, is_waiting } => {
                self.with_job(id, |job| job.is_waiting = is_waiting)
            }
            JobUpdate::Done { id, ended } => self.finish_job(id, ended),
            JobUpdate::RetentionUnknown { id, pending } => self.ask_without_retention(id, *pending),
        }
    }

    #[must_use]
    pub fn selected_sources(&self) -> Vec<Location> {
        selected_sources(self.state.active_tab())
    }

    fn op_request(&mut self, kind: OpKind) -> Option<OpRequest> {
        let sources = self.selected_sources();
        let tab = self.state.active_tab();
        let target = match kind {
            OpKind::Copy | OpKind::Move | OpKind::Link => Some(self.other_location()?),
            OpKind::Recycle | OpKind::Delete => None,
            OpKind::Rename | OpKind::Save => return None,
        };
        if sources.is_empty()
            || self.operate_refusal(kind).is_some()
            || target
                .as_ref()
                .is_some_and(|t| lands_inside(t, tab.location(), &sources))
        {
            return None;
        }
        let same_volume = target
            .as_ref()
            .is_some_and(|t| volume_of(t) == volume_of(tab.base_or_location()));
        let structure = keep::structure_for(tab, kind, same_volume);
        let source_tab = tab.id();
        self.next_op += 1;
        Some(OpRequest {
            id: self.next_op,
            kind,
            target,
            same_volume,
            protected: self.operations.protected.clone(),
            source_tab,
            asks: true,
            stream: self.archive_stream(&sources),
            structure,
            sources,
            policy: ConflictPolicy::Ask,
            results: None,
        })
    }

    fn other_location(&self) -> Option<Location> {
        self.state
            .pane(self.target_pane()?)
            .map(|pane| pane.active().location().clone())
    }

    fn accept_plan(&mut self, request: OpRequest, result: Result<PlannedOp, String>) -> bool {
        if self.plans.arrived(request.id) || self.is_stale_replan(&request) {
            return false;
        }
        self.invalidate_undo();
        match result {
            Ok(planned) => {
                let (asks, target_class) = (request.asks, planned.target_class);
                let pending = retain::pending_op(request, planned);
                let conflicts = pending.stream.is_some() && !pending.plan.conflicts.is_empty();
                let asks = asks || pending.is_protected() || conflicts;
                self.dialog_opened();
                self.offer_verify(&pending, target_class);
                self.pending = Some(pending);
                if !asks {
                    self.confirm();
                }
            }
            Err(message) => {
                if keep::is_replan(&request) {
                    self.pending = None;
                }
                self.jobs.push(JobView::plan_failed(request, message));
            }
        }
        true
    }

    fn with_job(&mut self, id: u64, change: impl FnOnce(&mut JobView)) -> bool {
        let Some(job) = self.jobs.iter_mut().find(|job| job.id == id) else {
            return false;
        };
        change(job);
        true
    }

    fn finish_job(&mut self, id: u64, ended: Ended) -> bool {
        self.invalidate_undo();
        let Ended {
            progress,
            outcome,
            mut report,
        } = ended;
        self.note_rename_error(id, &outcome);
        let status = ended_status(outcome, &report);
        let mut source_tab = None;
        let mut landing = None;
        let mut undo = false;
        let is_done = status == JobStatus::Done;
        if matches!(status, JobStatus::Done | JobStatus::Cancelled) {
            self.ended.push(id);
        }
        self.with_job(id, |job| {
            if let Some(progress) = progress {
                job.progress = progress;
            }
            job.status = status;
            job.is_waiting = false;
            // Keeps the conflict skips counted at start (start_job) next to the run's own.
            report.skipped += job.report.skipped;
            job.report = report;
            source_tab = Some(job.source_tab);
            landing = job.landing();
            undo = job.undo;
        });
        if is_done && let Some((tab, folder, name)) = landing {
            self.land_on(tab, &folder, name);
        }
        if is_done && !undo && source_tab == Some(self.state.active_tab().id()) {
            let _ = self.command(&Command::SelectionClear);
        }
        self.relist_answering();
        self.check_left(id);
        self.release_job(id);
        true
    }
}

/// How a finished job reads in the jobs panel. A job that kept files ends `Kept` unless it failed,
/// also when it was cancelled after keeping some, so its card stays until dismissed.
fn ended_status(outcome: Result<JobOutcome, String>, report: &RenameReport) -> JobStatus {
    let kept = || report.kept.first().map(|kept| kept.error().message());
    match outcome {
        Ok(JobOutcome::Kept { sources }) => JobStatus::Kept(
            sources
                .first()
                .map(|kept| kept.error().message())
                .or_else(kept)
                .unwrap_or_else(|| navo_l10n::tr("job-kept-unlisted")),
        ),
        Ok(JobOutcome::Done | JobOutcome::Cancelled) if !report.kept.is_empty() => {
            JobStatus::Kept(kept().unwrap_or_default())
        }
        Ok(JobOutcome::Done) => JobStatus::Done,
        Ok(JobOutcome::Cancelled) => JobStatus::Cancelled,
        Ok(JobOutcome::Failed { error, .. }) => JobStatus::Failed(failure_text(&error)),
        Err(message) => JobStatus::Failed(message),
    }
}

fn selected_sources(tab: &Tab) -> Vec<Location> {
    keep::selected_names(tab)
        .into_iter()
        .filter_map(|name| tab.entry_location(name).ok())
        .collect()
}

/// The text a failed job shows. A refusal to write over the source under another name reads from
/// the catalog; other kinds keep the shared error text.
fn failure_text(error: &FsError) -> String {
    match (&error.location, error.kind) {
        (Some(location), FsErrorKind::SameFile) => {
            let mut args = navo_l10n::FluentArgs::new();
            args.set("path", location.path().display().into_owned());
            navo_l10n::tr_args("job-same-file", &args)
        }
        _ => error.message(),
    }
}

#[cfg(test)]
mod tests;
