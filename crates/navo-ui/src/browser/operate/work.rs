use navo_core::{FsError, Location, OpKind, OperationPlan, PlanRequest, plan, plan_keeping};
use navo_fs::{
    AutoTuning, CancelToken, DriveClass, JobContext, JobOutcome, KeptFile, Progress, ProviderOps,
    VerifyCount, WorkerCounts, existing_at, job_workers, scan,
};

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;
use std::sync::mpsc::Sender;

use super::keep::existing_kept;
use super::reporter::Reporter;
use super::{
    Copying, Ended, JobUpdate, LogFactory, LogRefusal, LoggedOperation, OpLog, OpRequest, PendingOp,
};
use crate::browser::{
    Message, RenameReport, UndoLogFactory, UndoOffer, Waker, WriteRenameLog, run_batch, run_undo,
};

pub(super) fn lands_inside(target: &Location, folder: &Location, sources: &[Location]) -> bool {
    if target == folder {
        return true;
    }
    let mut current = Some(target.clone());
    while let Some(location) = current {
        if sources.contains(&location) {
            return true;
        }
        current = location.parent();
    }
    false
}

pub(super) fn start_progress(plan: &OperationPlan) -> Progress {
    Progress::start(plan)
}

pub(super) fn plan_for(
    provider: &dyn ProviderOps,
    request: &OpRequest,
    cancel: &CancelToken,
) -> Result<OperationPlan, FsError> {
    let items = match &request.stream {
        Some(stream) => stream.items.clone(),
        None => scan(provider, &request.sources, cancel)?,
    };
    let kept = request
        .structure
        .as_ref()
        .filter(|s| s.keep)
        .map(|s| &s.base);
    let existing = match (&request.target, kept) {
        (Some(target), Some(base)) => existing_kept(provider, &items, (target, base), cancel)?,
        (Some(target), None) => existing_at(provider, &items, target, cancel)?,
        (None, _) => Vec::new(),
    };
    let same_volume = if request.same_volume
        && let Some(source) = request.sources.first().and_then(Location::parent)
        && let Some(target) = &request.target
    {
        match (
            provider.volume_serial(&source).ok().flatten(),
            provider.volume_serial(target).ok().flatten(),
        ) {
            (Some(source), Some(target)) => source == target,
            _ => true,
        }
    } else {
        request.same_volume
    };
    let plan_request = PlanRequest {
        kind: request.kind,
        items,
        target: request.target.clone(),
        existing,
        policy: request.policy.clone(),
        same_volume,
        protected: request.protected.clone(),
    };
    Ok(match kept {
        Some(base) => plan_keeping(&plan_request, base),
        None => plan(&plan_request),
    })
}

pub(super) fn worker_count(
    Copying { mode, class_of }: Copying,
    kind: OpKind,
    source: Option<&Location>,
    target: Option<&Location>,
) -> usize {
    let class = |place: Option<&Location>| place.map_or(DriveClass::Unknown, class_of);
    let target = match kind {
        OpKind::Delete => target.or(source),
        _ => target,
    };
    let counts = WorkerCounts::from(&AutoTuning::default());
    job_workers(mode, class(source), class(target), counts)
}

pub(in crate::browser) enum Run {
    Plain,
    Compress(crate::browser::CompressRequest),
    Rename {
        log: Option<WriteRenameLog>,
    },
    Undo {
        offer: UndoOffer,
        log: UndoLogFactory,
    },
}

pub(super) struct JobWork {
    pub id: u64,
    pub copying: Copying,
    pub verify: Option<Arc<VerifyCount>>,
    pub pending: PendingOp,
    pub ops: Arc<dyn ProviderOps>,
    pub factory: LogFactory,
    pub run: Run,
    pub cancel: CancelToken,
    pub sender: Sender<Message>,
    pub wake: Waker,
}

impl JobWork {
    pub(super) fn run(self) {
        let mut reporter = Reporter::new(
            self.id,
            self.pending.stream.as_ref(),
            (&self.sender, &self.wake),
        );
        let mut kept = Vec::new();
        let outcome = catch_unwind(AssertUnwindSafe(|| {
            self.execute(&mut |progress| reporter.report(progress), &mut kept)
        }))
        .unwrap_or_else(|_| Err("The job stopped unexpectedly".to_owned().into()));
        let (outcome, mut report) = match outcome {
            Ok((outcome, report)) => (self.explained(outcome), report),
            Err(LogRefusal::RetentionUnknown) if matches!(self.run, Run::Plain) => {
                let _ = self.sender.send(Message::Job(JobUpdate::RetentionUnknown {
                    id: self.id,
                    pending: Box::new(self.pending),
                }));
                (self.wake)();
                return;
            }
            Err(refusal) => (Err(refusal.message()), RenameReport::default()),
        };
        // A kept file stays listed even when the job's log then fails to finish.
        report.kept = kept;
        let _ = self.sender.send(Message::Job(JobUpdate::Done {
            id: self.id,
            ended: Ended {
                progress: reporter.into_last(),
                outcome,
                report,
            },
        }));
        (self.wake)();
    }

    fn execute(
        &self,
        progress: &mut dyn FnMut(&Progress),
        kept: &mut Vec<KeptFile>,
    ) -> Result<(JobOutcome, RenameReport), LogRefusal> {
        if let (Run::Plain, Some(stamps)) = (&self.run, &self.pending.replan.results) {
            let ops = self.ops.as_ref();
            super::from_results::recheck(ops, &self.pending, stamps, &self.cancel)?;
        }
        let mut log = match &self.run {
            Run::Undo { offer, log } => log(offer)?,
            Run::Plain | Run::Compress(_) | Run::Rename { .. } => {
                (self.factory)(&self.pending.plan)?
            }
        };
        if !self.check_log(log.as_mut(), progress)? {
            return Ok((JobOutcome::Cancelled, RenameReport::default()));
        }
        let custom = if matches!(self.run, Run::Plain) {
            log.execute(LoggedOperation {
                plan: &self.pending.plan,
                ops: self.ops.as_ref(),
                cancel: &self.cancel,
                progress,
                waiting: &mut |is_waiting| self.report_waiting(is_waiting),
                retain_deletes: self.pending.retain_deletes,
            })
        } else {
            None
        };
        let mut ctx = JobContext {
            ops: self.ops.as_ref(),
            log: log.as_mut(),
            cancel: &self.cancel,
            progress,
        };
        let (outcome, mut report, custom_error) = match &self.run {
            Run::Plain => (
                custom.unwrap_or_else(|| self.run_plain(&mut ctx)),
                RenameReport::default(),
                None,
            ),
            Run::Compress(request) => {
                let (outcome, error) = super::compress::run_compress(request, &mut ctx);
                (outcome, RenameReport::default(), error)
            }
            Run::Rename { .. } => {
                let (outcome, report) = run_batch(&self.pending.plan, &mut ctx);
                (outcome, report, None)
            }
            Run::Undo { offer, .. } => {
                let (outcome, report) = run_undo(&offer.plan, &offer.done, &mut ctx);
                (outcome, report, None)
            }
        };
        *kept = log.take_kept();
        let finished = log.finish(&outcome, self.ops.as_ref());
        self.write_rename_log(&outcome, &mut report);
        finished?;
        if let Some(message) = custom_error {
            return Err(LogRefusal::Failed(message));
        }
        Ok((outcome, report))
    }

    fn write_rename_log(&self, outcome: &JobOutcome, report: &mut RenameReport) {
        let Run::Rename { log: Some(write) } = &self.run else {
            return;
        };
        let done = &self.pending.plan;
        if *outcome == JobOutcome::Done {
            report.log_error = write(done, crate::browser::RenameLogStatus::Complete).err();
        } else if !report.applied.is_empty() {
            let mut plan = done.clone();
            plan.steps = report
                .applied
                .iter()
                .filter_map(|seq| usize::try_from(*seq).ok().and_then(|at| done.steps.get(at)))
                .cloned()
                .collect();
            report.log_error = write(&plan, crate::browser::RenameLogStatus::Incomplete).err();
        }
    }

    /// A failed paste says what its source reported, when that is clearer than the file error.
    fn explained(&self, outcome: JobOutcome) -> Result<JobOutcome, String> {
        let explain = self
            .pending
            .stream
            .as_ref()
            .and_then(|stream| stream.explain.as_ref());
        match (&outcome, explain) {
            (JobOutcome::Failed { .. }, Some(explain)) => explain().map_or(Ok(outcome), Err),
            _ => Ok(outcome),
        }
    }

    fn report_waiting(&self, is_waiting: bool) {
        let id = self.id;
        let _ = self
            .sender
            .send(Message::Job(JobUpdate::Waiting { id, is_waiting }));
        (self.wake)();
    }

    fn check_log(
        &self,
        log: &mut dyn OpLog,
        progress: &mut dyn FnMut(&Progress),
    ) -> Result<bool, String> {
        let checked = log.check(LoggedOperation {
            plan: &self.pending.plan,
            ops: self.ops.as_ref(),
            cancel: &self.cancel,
            progress,
            waiting: &mut |is_waiting| self.report_waiting(is_waiting),
            retain_deletes: self.pending.retain_deletes,
        });
        let Err(message) = checked else {
            return Ok(true);
        };
        let cancelled = self.cancel.is_cancelled();
        if !matches!(self.run, Run::Undo { .. }) {
            let outcome = if cancelled {
                JobOutcome::Cancelled
            } else {
                JobOutcome::Failed {
                    seq: 0,
                    error: navo_core::FsError::new(navo_core::FsErrorKind::AccessDenied),
                }
            };
            log.finish(&outcome, self.ops.as_ref())?;
        }
        if cancelled { Ok(false) } else { Err(message) }
    }
}

#[cfg(test)]
mod tests {
    use navo_core::{AppState, OpKind, Step};
    use navo_fs::FakeFs;

    use super::*;

    fn move_plan(source_serial: Option<u64>, target_serial: Option<u64>) -> OperationPlan {
        let fs = FakeFs::new();
        fs.add_file("home/a.txt", 3);
        fs.add_folder("dest");
        fs.set_volume_serial("home", source_serial);
        fs.set_volume_serial("dest", target_serial);
        fs.set_volume("home/a.txt", 2);
        let state = AppState::new(fs.location("home"));
        let request = OpRequest {
            id: 1,
            kind: OpKind::Move,
            sources: vec![fs.location("home/a.txt")],
            target: Some(fs.location("dest")),
            same_volume: true,
            protected: Vec::new(),
            source_tab: state.active_tab().id(),
            asks: true,
            structure: None,
            stream: None,
            policy: navo_core::ConflictPolicy::Ask,
            results: None,
        };
        plan_for(&fs, &request, &CancelToken::new()).unwrap()
    }

    #[test]
    fn differing_volume_serials_copy_then_remove() {
        let plan = move_plan(Some(1), Some(2));
        assert!(matches!(
            plan.steps.as_slice(),
            [Step::CopyFile { .. }, Step::RemoveFile { .. }]
        ));
    }

    #[test]
    fn equal_volume_serials_rename() {
        let plan = move_plan(Some(1), Some(1));
        assert!(matches!(plan.steps.as_slice(), [Step::Rename { .. }]));
    }

    #[test]
    fn unknown_source_volume_keeps_rename() {
        let plan = move_plan(None, Some(2));
        assert!(matches!(plan.steps.as_slice(), [Step::Rename { .. }]));
    }

    #[test]
    fn unknown_target_volume_keeps_rename() {
        let plan = move_plan(Some(2), None);
        assert!(matches!(plan.steps.as_slice(), [Step::Rename { .. }]));
    }

    #[cfg(target_os = "linux")]
    fn cross_device_dirs() -> Option<(tempfile::TempDir, tempfile::TempDir)> {
        use std::os::unix::fs::MetadataExt;

        if !std::path::Path::new("/dev/shm").is_dir() {
            return None;
        }
        let source = tempfile::tempdir_in("/dev/shm").unwrap();
        let target = tempfile::tempdir().unwrap();
        (std::fs::metadata(source.path()).unwrap().dev()
            != std::fs::metadata(target.path()).unwrap().dev())
        .then_some((source, target))
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn linux_tmpfs_move_across_devices_succeeds() {
        use std::fs;
        use std::os::unix::ffi::OsStrExt;
        use std::path::Path;
        use std::sync::mpsc;
        use std::time::{Duration, Instant};

        use navo_core::ProviderPath;
        use navo_fs::LocalFs;

        use crate::browser::{Browser, JobStatus};

        let Some((source_dir, target_dir)) = cross_device_dirs() else {
            return;
        };
        let source_path = source_dir.path().join("a.txt");
        fs::write(&source_path, b"cross-device move").unwrap();
        let location = |path: &Path| {
            Location::local(ProviderPath::from_bytes(path.as_os_str().as_bytes())).unwrap()
        };
        let (wake, awake) = mpsc::channel();
        let mut browser = Browser::new(
            AppState::new(location(target_dir.path())),
            Arc::new(LocalFs::new()),
            Arc::new(move || {
                let _ = wake.send(());
            }),
        );
        browser
            .paste(OpKind::Move, vec![location(&source_path)])
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            browser.poll();
            if browser
                .jobs()
                .first()
                .is_some_and(|job| job.status != JobStatus::Running)
            {
                break;
            }
            awake
                .recv_timeout(deadline.saturating_duration_since(Instant::now()))
                .unwrap();
        }
        assert_eq!(browser.jobs()[0].status, JobStatus::Done);
        assert_eq!(
            fs::read(target_dir.path().join("a.txt")).unwrap(),
            b"cross-device move"
        );
        assert!(!source_path.exists());
    }
}
