//! Off-UI-thread ZIP compression job wiring: queues `CompressRequest` into Navo's job queue
//! with progress, cancellation, journaled `PlacedFile` undo, and pane refresh on completion.

use navo_core::OpKind;
use navo_fs::archive::{
    CompressError, CompressRequest as FsCompressRequest, compress_plan, run_compress_job,
};
use navo_fs::{JobContext, JobOutcome};

use super::paste::PasteRefusal;
use super::{Browser, KeepOld, PendingOp, Replan, Run};
use crate::browser::archive::{CompressRequest, compress_error_text};

impl Browser {
    /// Queues an off-thread local ZIP compression job with progress, cancel, and journaled undo.
    pub fn compress_to_zip(&mut self, request: CompressRequest) -> Result<u64, PasteRefusal> {
        if request.sources.is_empty() {
            return Err(PasteRefusal::Nothing);
        }
        if crate::browser::archive::writes_archive(
            OpKind::Copy,
            &request.sources,
            Some(&request.target),
        ) || request
            .sources
            .iter()
            .any(|source| source.provider() == &navo_fs::archive::provider_id())
        {
            return Err(PasteRefusal::ReadOnlyArchive);
        }
        if crate::browser::find::is_results(&request.target) {
            return Err(PasteRefusal::IntoResults);
        }
        if !request.target.is_local() || !request.sources.iter().all(navo_core::Location::is_local)
        {
            return Err(PasteRefusal::Nothing);
        }
        let Ok(plan) = compress_plan(&request.sources, &request.target) else {
            return Err(PasteRefusal::Nothing);
        };
        self.pending = None;
        self.next_op += 1;
        let id = self.next_op;
        let first_new = request.target.name().map(|name| name.to_text());
        let pending = PendingOp {
            id,
            sources: request.sources.clone(),
            target: Some(request.target.clone()),
            plan,
            retain_deletes: None,
            cannot_retain: None,
            keep_old: KeepOld::AsSet,
            source_tab: self.state.active_tab().id(),
            undo: None,
            slow_volumes: None,
            structure: None,
            stream: None,
            replan: Replan::default(),
            clashes: Vec::new(),
            undoes_overwrites: false,
        };
        self.start_job(pending, Run::Compress(request), first_new);
        Ok(id)
    }
}

/// Runs a queued ZIP compression job on the worker thread and translates typed errors into
/// localized job-panel text while preserving the journaled `JobOutcome`.
pub(super) fn run_compress(
    request: &CompressRequest,
    ctx: &mut JobContext<'_>,
) -> (JobOutcome, Option<String>) {
    let fs_request = FsCompressRequest::new(request.sources.clone(), request.target.clone());
    match run_compress_job(&fs_request, ctx) {
        Ok(_) => (JobOutcome::Done, None),
        Err(CompressError::Cancelled) => (JobOutcome::Cancelled, None),
        Err(error) => {
            let fs_error = error.to_fs_error(&request.target);
            let message = compress_error_text(error);
            (
                JobOutcome::Failed {
                    seq: 0,
                    error: fs_error,
                },
                Some(message),
            )
        }
    }
}
