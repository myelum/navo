use std::fmt;
use std::sync::Arc;

use navo_core::{
    ConflictPolicy, FsErrorKind, Location, OpKind, OperationPlan, ScannedItem, Step, is_protected,
};
use navo_fs::{
    CancelToken, EntryKind, JobKind, JobSlot, Priority, Progress, ProviderOps, SourceOps, Sources,
    volume_of,
};

use super::paste::PasteRefusal;
use super::{Browser, JobUpdate, OpRequest, PlannedOp, RetentionChecks, SlowVolume, retain};
use crate::browser::Message;
use crate::browser::archive::{
    ExtractRequest, archive_explain, extract_empty_text, extract_error_text, extract_refused,
};

/// The source's own text for the failure a job ended with, if it has one.
pub type Explain = Arc<dyn Fn() -> Option<String> + Send + Sync>;

/// A pasted item whose name was refused; nothing is written for it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refused {
    pub name: String,
    pub reason: String,
}

/// Files another program offers without paths (virtual files). Always a copy: the source is
/// never changed.
#[derive(Clone)]
pub struct StreamPaste {
    /// Has the reader for the provider of `items`.
    pub sources: Sources,
    /// Pre-order, depth 0 for top items, on the source provider.
    pub items: Vec<ScannedItem>,
    pub refused: Vec<Refused>,
    /// Progress counts items only, because some sizes are unknown.
    pub items_only: bool,
    pub explain: Option<Explain>,
}

impl fmt::Debug for StreamPaste {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("StreamPaste")
            .field("items", &self.items)
            .field("refused", &self.refused)
            .field("items_only", &self.items_only)
            .finish_non_exhaustive()
    }
}

impl StreamPaste {
    pub(super) fn tops(&self) -> Vec<Location> {
        self.items
            .iter()
            .filter(|item| item.depth == 0)
            .map(|item| item.location.clone())
            .collect()
    }

    /// Hides byte counts while some sizes are unknown.
    pub(super) fn shown(&self, progress: &Progress) -> Progress {
        if !self.items_only {
            return progress.clone();
        }
        Progress {
            bytes_done: 0,
            bytes_total: 0,
            ..progress.clone()
        }
    }
}

/// Plans list the sources, except a streamed copy, which only lists its target.
pub(super) fn planned_on(request: &OpRequest) -> Option<&Location> {
    match &request.stream {
        Some(_) => request.target.as_ref(),
        None => request.sources.first(),
    }
}

/// Plans `request` on `provider`. With a `scanner`, it first lists the request's archive entries
/// into its empty stream, so the plan copies them. Rows from Find results pass their name checks
/// (`screen`) before any listing. Fails, with the text to show, when a source cannot be read or a
/// check refuses the plan.
pub(super) fn plan_scanned(
    request: &mut OpRequest,
    (provider, scanner): (&dyn ProviderOps, Option<&dyn ProviderOps>),
    cancel: &CancelToken,
) -> Result<OperationPlan, String> {
    let screened = request.target.clone().filter(|_| request.results.is_some());
    if let Some(target) = screened {
        super::from_results::screen(request, &target)?;
    }
    if let (Some(scanner), Some(stream)) = (scanner, request.stream.as_mut()) {
        stream.items = navo_fs::scan(scanner, &request.sources, cancel).map_err(|e| e.message())?;
    }
    let plan = match request.results.clone() {
        Some(stamps) => super::from_results::plan_rows(provider, request, &stamps, cancel)?,
        None => super::work::plan_for(provider, request, cancel).map_err(|e| e.message())?,
    };
    Ok(plan)
}

const MAX_NEW_TARGET_DEPTH: usize = 64;

/// Ensures a streamed destination folder is either an existing folder or has missing folder
/// ancestors prepended as `Step::MakeFolder` so extraction creates and undoes them cleanly.
fn ensure_target_folders(
    provider: &dyn ProviderOps,
    target: &Location,
    plan: &mut OperationPlan,
) -> Result<(), String> {
    let mut missing = Vec::new();
    let mut current = target.clone();
    for _ in 0..MAX_NEW_TARGET_DEPTH {
        match provider.metadata(&current) {
            Ok(entry) if entry.kind == EntryKind::Folder || entry.attributes.link_to_folder => {
                break;
            }
            Ok(_) => return Err(navo_l10n::tr("archive-extract-not-folder")),
            Err(error) if error.kind == FsErrorKind::NotFound => {
                missing.push(current.clone());
                let Some(parent) = current.parent() else {
                    return Err(error.message());
                };
                if parent.same_place(&current) {
                    return Err(error.message());
                }
                current = parent;
            }
            Err(error) => return Err(error.message()),
        }
    }
    if missing.is_empty() {
        return Ok(());
    }
    missing.reverse();
    let added = u64::try_from(missing.len()).unwrap_or(u64::MAX);
    let mut steps: Vec<Step> = missing
        .into_iter()
        .map(|folder| Step::MakeFolder { target: folder })
        .collect();
    steps.append(&mut plan.steps);
    plan.steps = steps;
    plan.totals.folders = plan.totals.folders.saturating_add(added);
    Ok(())
}

impl Browser {
    /// The provider that lists a streamed request's archive entries before planning; None when
    /// the request is not an unlisted copy out of an archive.
    pub(super) fn stream_scanner(&self, request: &OpRequest) -> Option<Arc<dyn ProviderOps>> {
        request.stream.as_ref().filter(|s| s.items.is_empty())?;
        let source = request
            .sources
            .first()
            .filter(|source| crate::browser::archive::is_inside(source))?;
        Some(self.provider_for(source))
    }

    /// Plans a copy of `paste` into `target`. Conflicts are asked before any byte is read.
    /// Refused into search results or into an archive, which is read-only.
    pub fn paste_stream(
        &mut self,
        paste: StreamPaste,
        target: Location,
    ) -> Result<u64, PasteRefusal> {
        if crate::browser::archive::writes_archive(OpKind::Copy, &[], Some(&target)) {
            return Err(PasteRefusal::ReadOnlyArchive);
        }
        if crate::browser::find::is_results(&target) {
            return Err(PasteRefusal::IntoResults);
        }
        if paste.items.is_empty() && paste.refused.is_empty() {
            return Err(PasteRefusal::Nothing);
        }
        self.next_op += 1;
        let request = OpRequest {
            id: self.next_op,
            kind: OpKind::Copy,
            sources: paste.tops(),
            asks: is_protected(&target, &self.operations.protected),
            target: Some(target),
            same_volume: false,
            protected: self.operations.protected.clone(),
            source_tab: self.state.active_tab().id(),
            structure: None,
            stream: Some(paste),
            policy: ConflictPolicy::Ask,
            results: None,
        };
        let id = request.id;
        if self.submit_plan(request) {
            Ok(id)
        } else {
            Err(PasteRefusal::Nothing)
        }
    }

    /// Plans a safe streamed extraction of `extract.archive_root` into `extract.target`.
    /// Always asks for confirmation before writes and surfaces unsafe/link skips and fatal errors.
    pub fn extract_archive(&mut self, extract: ExtractRequest) -> Result<u64, PasteRefusal> {
        if crate::browser::archive::writes_archive(OpKind::Copy, &[], Some(&extract.target)) {
            return Err(PasteRefusal::ReadOnlyArchive);
        }
        if crate::browser::find::is_results(&extract.target) {
            return Err(PasteRefusal::IntoResults);
        }
        if !extract.target.is_local() {
            return Err(PasteRefusal::Nothing);
        }
        self.pending = None;
        self.next_op += 1;
        let id = self.next_op;
        let mut request = OpRequest {
            id,
            kind: OpKind::Copy,
            sources: vec![extract.archive_root.clone()],
            target: Some(extract.target.clone()),
            same_volume: false,
            protected: self.operations.protected.clone(),
            source_tab: self.state.active_tab().id(),
            asks: true,
            structure: None,
            stream: None,
            policy: ConflictPolicy::Ask,
            results: None,
        };
        let slot = JobSlot {
            volume: volume_of(&extract.target),
            priority: Priority::Visible,
            owner: self.owner.id(),
        };
        let retention = self.operations.retention_checks();
        let slow = self.slow_volume();
        let class_of = self.copying.class_of;
        let (provider, archives, sender, wake) = (
            Arc::clone(&self.provider),
            Arc::clone(&self.archives),
            self.sender.clone(),
            Arc::clone(&self.wake),
        );
        self.in_flight += 1;
        self.plans.queue(id);
        self.pools.queue(JobKind::Listing).submit(
            slot,
            Box::new(move |cancel| {
                let result = plan_extract(
                    &mut request,
                    (&extract, archives, provider.as_ref()),
                    (&retention, &slow, class_of),
                    cancel,
                );
                let _ = sender.send(Message::Job(JobUpdate::Planned {
                    request: Box::new(request),
                    result,
                }));
                wake();
            }),
        );
        Ok(id)
    }
}

fn plan_extract(
    request: &mut OpRequest,
    (extract, archives, provider): (
        &ExtractRequest,
        Arc<navo_fs::archive::ArchiveFs>,
        &dyn ProviderOps,
    ),
    facts: (&RetentionChecks, &SlowVolume, super::ClassOf),
    cancel: &CancelToken,
) -> Result<PlannedOp, String> {
    let scan = archives
        .scan_extract(&extract.archive_root, extract.expected, cancel)
        .map_err(extract_error_text)?;
    let refused = extract_refused(scan.skipped);
    let explain = archive_explain(Arc::clone(&archives), extract.archive_root.clone());
    let reader: Arc<dyn SourceOps> = archives;
    let stream = StreamPaste {
        sources: Sources::new().with(reader),
        items: scan.items,
        refused,
        items_only: false,
        explain: Some(explain),
    };
    if stream.items.is_empty() {
        let message = extract_empty_text(&stream.refused);
        request.stream = Some(stream);
        return Err(message);
    }
    request.sources = stream.tops();
    request.stream = Some(stream);
    let mut plan = plan_scanned(request, (provider, None), cancel)?;
    ensure_target_folders(provider, &extract.target, &mut plan)?;
    Ok(retain::planned_op(provider, plan, request, facts))
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use navo_core::{ConflictPolicy, ItemKind, OpKind, ScannedItem, Step, TabId};
    use navo_fs::{CancelToken, FakeFs, Sources};

    use super::{StreamPaste, ensure_target_folders, plan_scanned};
    use crate::browser::operate::OpRequest;

    #[test]
    fn ordinary_stream_plan_does_not_create_missing_target_ancestors() {
        let fs = Arc::new(FakeFs::new());
        fs.add_file("src/a.txt", 4);
        let source = fs.location("src/a.txt");
        let missing_target = fs.location("missing/nested/dest");
        let item = ScannedItem {
            location: source.clone(),
            depth: 0,
            kind: ItemKind::File,
            size: 4,
            modified_ms: None,
        };
        let paste = StreamPaste {
            sources: Sources::new(),
            items: vec![item],
            refused: Vec::new(),
            items_only: false,
            explain: None,
        };
        let mut request = OpRequest {
            id: 1,
            kind: OpKind::Copy,
            sources: vec![source],
            target: Some(missing_target.clone()),
            same_volume: false,
            protected: Vec::new(),
            source_tab: TabId::new(1),
            asks: true,
            structure: None,
            stream: Some(paste),
            policy: ConflictPolicy::Ask,
            results: None,
        };
        let cancel = CancelToken::new();
        let mut plan = plan_scanned(&mut request, (fs.as_ref(), None), &cancel).expect("plan ok");
        assert!(
            !plan.steps.iter().any(
                |step| matches!(step, Step::MakeFolder { target } if target == &missing_target)
            ),
            "ordinary streamed paste/copy must not synthesize missing target folders: {:?}",
            plan.steps
        );

        // Extract explicitly calls ensure_target_folders and prepends missing ancestors.
        ensure_target_folders(fs.as_ref(), &missing_target, &mut plan).expect("ensure ok");
        assert!(
            plan.steps.iter().any(
                |step| matches!(step, Step::MakeFolder { target } if target == &missing_target)
            ),
            "extract target folder creation must prepend MakeFolder steps: {:?}",
            plan.steps
        );
    }
}
